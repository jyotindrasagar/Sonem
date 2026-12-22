//! Library loading pipeline. Each stage is its own module:
//!
//!   scan     find files, label them from their names          (seconds)
//!   analyze  decode and measure one file
//!   pool     run `analyze` in isolated, time-limited workers  (minutes)
//!   store    write results in small transactions
//!
//! Everything is resumable: results are saved continuously, so after a pause,
//! a crash or a power cut the next run continues with the files still missing.

pub mod analyze;
pub mod pool;
pub mod scan;
pub mod store;

pub use scan::{scan, ScanReport};

use crate::db::Db;
use crate::ANALYSIS_VERSION;
use analyze::{Job, Outcome};
use anyhow::{bail, Result};
use rusqlite::params;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Progress {
    pub stage: Mutex<String>,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub failed: AtomicU64,
    pub stop: AtomicBool,
    pub running: AtomicBool,
    pub current: Mutex<String>,
}

impl Progress {
    pub fn set_stage(&self, s: &str, total: u64) {
        set(&self.stage, s);
        self.total.store(total, Relaxed);
        self.done.store(0, Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn stage(&self) -> String {
        self.stage.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn current(&self) -> String {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

fn set(m: &Mutex<String>, s: &str) {
    *m.lock().unwrap_or_else(|e| e.into_inner()) = s.to_string();
}

/// Clears `running` however the run ends, so the UI can never stay stuck.
struct Running<'a>(&'a Progress);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.store(false, Relaxed);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AnalysisReport {
    pub ok: u64,
    pub unreadable: u64,
    /// A drive went away while its files were being read; they stay pending.
    pub offline: bool,
}

/// Leave two cores for the app and everything else.
fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1)
}

/// Analyse every pending sound.
pub fn analyze_pending(db: &mut Db, db_path: &Path, threads: usize, prog: &Progress) -> Result<AnalysisReport> {
    let total: i64 = db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE analyzed < ?1", [ANALYSIS_VERSION], |r| r.get(0))?;
    prog.set_stage("Analysing audio", total as u64);
    prog.failed.store(0, Relaxed);
    let mut rep = AnalysisReport::default();
    if total == 0 {
        return Ok(rep);
    }
    let threads = if threads == 0 { default_threads() } else { threads }.min(total as usize).max(1);
    let end = &AtomicBool::new(false); // set on a fatal error or an offline drive
    let quit = || prog.stopped() || end.load(Relaxed);
    let reader = Db::open(db_path)?;

    std::thread::scope(|s| -> Result<()> {
        let (jtx, jrx) = crossbeam_channel::bounded::<Job>(threads * 2);
        let (otx, orx) = crossbeam_channel::bounded::<Outcome>(256);
        let quit = &quit;
        s.spawn(move || feed(&reader, jtx, quit));
        for _ in 0..threads {
            let (jrx, otx) = (jrx.clone(), otx.clone());
            s.spawn(move || {
                let mut w = pool::Worker::default();
                for job in jrx {
                    if quit() {
                        break;
                    }
                    set(&prog.current, &job.name);
                    let Some(o) = w.run(&job, quit) else { break };
                    // A read error on a drive that is gone says nothing about the file.
                    if matches!(o, Outcome::Err { .. }) && !Path::new(&job.root).is_dir() {
                        end.store(true, Relaxed);
                        break;
                    }
                    if otx.send(o).is_err() {
                        break;
                    }
                }
            });
        }
        drop((jrx, otx));

        // This thread is the only writer: save every 64 results or 1.5 s.
        let mut batch: Vec<Outcome> = vec![];
        let mut last = Instant::now();
        loop {
            let got = orx.recv_timeout(Duration::from_millis(250));
            let finished = matches!(got, Err(crossbeam_channel::RecvTimeoutError::Disconnected));
            batch.extend(got.ok());
            if !batch.is_empty() && (finished || batch.len() >= 64 || last.elapsed() > Duration::from_millis(1500)) {
                match store::save(&mut db.conn, &batch) {
                    Ok(_) => {}
                    Err(e) => {
                        end.store(true, Relaxed);
                        return Err(e);
                    }
                }
                for o in batch.drain(..) {
                    match o {
                        Outcome::Ok { .. } => rep.ok += 1,
                        Outcome::Err { .. } => {
                            rep.unreadable += 1;
                            prog.failed.fetch_add(1, Relaxed);
                        }
                    }
                    prog.done.fetch_add(1, Relaxed);
                }
                last = Instant::now();
            }
            if finished {
                return Ok(());
            }
        }
    })?;
    rep.offline = end.load(Relaxed);
    Ok(rep)
}

/// Pages through the pending files so huge libraries never sit in memory.
fn feed(db: &Db, out: crossbeam_channel::Sender<Job>, quit: &(dyn Fn() -> bool + Sync)) {
    let mut last_id = 0i64;
    while !quit() {
        let page = (|| -> rusqlite::Result<Vec<Job>> {
            let mut st = db.conn.prepare_cached(
                "SELECT s.id, s.path, l.path, l.name, s.folder, s.name FROM sounds s JOIN libraries l ON l.id=s.lib_id
                 WHERE s.analyzed < ?1 AND s.id > ?2 ORDER BY s.id LIMIT 512",
            )?;
            let rows = st.query_map(params![ANALYSIS_VERSION, last_id], |r| {
                Ok(Job { id: r.get(0)?, path: r.get(1)?, root: r.get(2)?, lib: r.get(3)?, folder: r.get(4)?, name: r.get(5)? })
            })?;
            rows.collect()
        })();
        let Ok(page) = page else { return };
        let Some(end) = page.last() else { return };
        last_id = end.id;
        for job in page {
            if out.send(job).is_err() {
                return;
            }
        }
    }
}

/// Sounds still waiting for analysis.
pub fn pending(db: &Db) -> i64 {
    db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE analyzed < ?1", [ANALYSIS_VERSION], |r| r.get(0)).unwrap_or(0)
}

/// Put files that failed earlier back in the queue. Returns how many.
pub fn retry_failed(db: &Db) -> Result<usize> {
    Ok(db.conn.execute("UPDATE sounds SET analyzed=0, failed='' WHERE failed<>''", [])?)
}

/// Full pipeline used by both the CLI and the app.
pub fn run(db_path: &Path, threads: usize, analyze_audio: bool, prog: Arc<Progress>, log: impl Fn(String)) -> Result<()> {
    prog.running.store(true, Relaxed);
    let _running = Running(&prog);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pipeline(db_path, threads, analyze_audio, &prog, &log)))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("internal error; details are in crash.log. Press Index to continue")));
    let stage = match &res {
        Err(_) => "Stopped",
        Ok(()) if prog.stopped() => "Paused",
        Ok(()) => "Up to date",
    };
    set(&prog.stage, stage);
    res
}

fn pipeline(db_path: &Path, threads: usize, analyze_audio: bool, prog: &Progress, log: &dyn Fn(String)) -> Result<()> {
    let mut db = Db::open(db_path)?;
    // One indexer at a time across the app and every terminal. The OS drops
    // the lock if the holder dies.
    let lock = std::fs::File::create(db_path.with_extension("index.lock"))?;
    // A short wait covers a restart, where the old window is just closing.
    let mut tries = 0;
    while let Err(std::fs::TryLockError::WouldBlock) = lock.try_lock() {
        if tries == 12 || prog.stopped() {
            bail!("another Sonem window or terminal is already indexing");
        }
        tries += 1;
        std::thread::sleep(Duration::from_millis(250));
    }
    let r = scan(&mut db, None, prog)?;
    log(format!("scan: {} new, {} changed, {} removed", r.added, r.changed, r.removed));
    r.notes.into_iter().for_each(log);
    if analyze_audio && !prog.stopped() {
        let a = analyze_pending(&mut db, db_path, threads, prog)?;
        let tail = if a.unreadable > 0 { " (list them: sonem unreadable)" } else { "" };
        log(format!("analysis: {} analysed, {} unreadable{tail}", a.ok, a.unreadable));
        if a.offline {
            bail!("a library drive went offline; reconnect it and press Index to continue");
        }
    }
    if !prog.stopped() {
        db.conn.execute_batch("INSERT INTO fts(fts) VALUES('optimize'); PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);").ok();
    }
    Ok(())
}
