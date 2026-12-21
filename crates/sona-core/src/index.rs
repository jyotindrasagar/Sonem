//! Library pipeline: scan (fast, names only) -> analyse (audio, parallel).
//! Every stage is resumable: stop at any time and the next run continues.

use crate::analyze::{self, Analysis};
use crate::classify::{classify, group_key, Labels};
use crate::db::{clean_path, Db};
use crate::decode::{decode_mono, overview};
use crate::{ANALYSIS_VERSION, AUDIO_EXTS};
use anyhow::Result;
use rayon::prelude::*;
use rusqlite::{params, Connection};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

/// Seconds of audio decoded per file for analysis.
pub const WINDOW_SECS: f64 = 45.0;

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
        *self.stage.lock().unwrap() = s.to_string();
        self.total.store(total, Relaxed);
        self.done.store(0, Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
}

fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn skip_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("__MACOSX") || name.eq_ignore_ascii_case(".AppleDouble") || name.starts_with('.')
}

/// Scan every library (or one) for new, changed and removed files.
/// New files are labelled from their names at once so they are searchable
/// before audio analysis reaches them.
pub fn scan(db: &mut Db, only_lib: Option<i64>, prog: &Progress) -> Result<(usize, usize, usize)> {
    let libs = db.libraries()?;
    let (mut added, mut changed, mut removed) = (0, 0, 0);
    for lib in libs.iter().filter(|l| only_lib.map_or(true, |id| id == l.id)) {
        if prog.stopped() {
            break;
        }
        prog.set_stage(&format!("Scanning {}", lib.name), 0);
        let root = PathBuf::from(&lib.path);
        if !root.is_dir() {
            // Offline drive: keep the records.
            continue;
        }
        let mut known: HashMap<String, (i64, i64, i64)> = HashMap::new();
        {
            let mut st = db.conn.prepare("SELECT path, id, size, mtime FROM sounds WHERE lib_id=?1")?;
            let rows = st.query_map([lib.id], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
            for r in rows {
                let (p, v) = r?;
                known.insert(p.to_lowercase(), v);
            }
        }
        let tx = db.conn.transaction()?;
        {
            let mut ins = tx.prepare(
                "INSERT INTO sounds(lib_id,path,folder,name,ext,grp,size,mtime,domain,category,instrument,kind,bpm,musical_key,tags_text)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            )?;
            let mut upd = tx.prepare("UPDATE sounds SET size=?2, mtime=?3, analyzed=0, failed='' WHERE id=?1")?;
            let mut tag_ins = tx.prepare("INSERT OR IGNORE INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,?3,?4)")?;
            let walker = WalkDir::new(&root).follow_links(false).into_iter().filter_entry(|e| {
                !(e.file_type().is_dir() && e.depth() > 0 && skip_dir(&e.file_name().to_string_lossy()))
            });
            for entry in walker.flatten() {
                if prog.stopped() {
                    break;
                }
                if !entry.file_type().is_file() || !is_audio(entry.path()) {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy();
                if fname.starts_with("._") {
                    continue; // AppleDouble resource fork
                }
                let Ok(meta) = entry.metadata() else { continue };
                let size = meta.len() as i64;
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let path = clean_path(entry.path());
                prog.done.fetch_add(1, Relaxed);
                if let Some((id, s, m)) = known.remove(&path.to_lowercase()) {
                    if s != size || m != mtime {
                        upd.execute(params![id, size, mtime])?;
                        changed += 1;
                    }
                    continue;
                }
                let rel = entry
                    .path()
                    .parent()
                    .and_then(|p| p.strip_prefix(&root).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let stem = entry.path().file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let ext = entry.path().extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                let l = classify(&lib.name, &rel, &stem, "", 0.0, None);
                let tags_text = l.tags.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(", ");
                ins.execute(params![
                    lib.id,
                    path,
                    rel,
                    stem,
                    ext,
                    group_key(&rel, &stem),
                    size,
                    mtime,
                    l.domain,
                    l.category,
                    l.instrument,
                    l.kind,
                    l.bpm,
                    l.key,
                    tags_text
                ])?;
                let id = tx.last_insert_rowid();
                for (t, src, c) in &l.tags {
                    tag_ins.execute(params![id, t, src, c])?;
                }
                added += 1;
            }
        }
        if !prog.stopped() {
            // Whatever was not seen is gone from disk.
            let mut del = tx.prepare("DELETE FROM sounds WHERE id=?1")?;
            for (_, (id, _, _)) in known.drain() {
                del.execute([id])?;
                removed += 1;
            }
            drop(del);
            tx.execute("UPDATE libraries SET last_scan=strftime('%s','now') WHERE id=?1", [lib.id])?;
        }
        tx.commit()?;
    }
    Ok((added, changed, removed))
}

struct Job {
    id: i64,
    path: String,
    lib: String,
    folder: String,
    name: String,
}

enum Outcome {
    Ok { id: i64, dec: DecodedInfo, a: Analysis, l: Labels },
    Err { id: i64, msg: String },
}

struct DecodedInfo {
    duration: f64,
    sr: u32,
    channels: u32,
    bits: u32,
    meta: String,
    peaks: Vec<u8>,
}

fn analyze_one(j: &Job) -> Outcome {
    let r = std::panic::catch_unwind(|| -> Result<Outcome> {
        let d = decode_mono(Path::new(&j.path), analyze::RATE, WINDOW_SECS)?;
        let a = analyze::analyze(&d.samples, d.rate, d.duration);
        let l = classify(&j.lib, &j.folder, &j.name, &d.meta, d.duration, Some(&a));
        Ok(Outcome::Ok {
            id: j.id,
            dec: DecodedInfo {
                duration: d.duration,
                sr: d.source_rate,
                channels: d.channels,
                bits: d.bits,
                meta: d.meta,
                peaks: overview(&d.samples, 256),
            },
            a,
            l,
        })
    });
    match r {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => Outcome::Err { id: j.id, msg: e.to_string() },
        Err(_) => Outcome::Err { id: j.id, msg: "decoder panic".into() },
    }
}

fn write(conn: &Connection, o: &Outcome) -> Result<()> {
    match o {
        Outcome::Err { id, msg } => {
            conn.execute(
                "UPDATE sounds SET analyzed=?2, failed=?3 WHERE id=?1",
                params![id, ANALYSIS_VERSION, msg],
            )?;
        }
        Outcome::Ok { id, dec, a, l } => {
            let feats: Vec<u8> = a.features.iter().flat_map(|f| f.to_le_bytes()).collect();
            conn.execute(
                "UPDATE sounds SET analyzed=?2, failed='', duration=?3, sr=?4, channels=?5, bits=?6,
                   domain=?7, category=?8, subcategory=?9, instrument=?10, kind=?11, bpm=?12, bpm_conf=?13,
                   musical_key=?14, key_conf=?15, note=?16, pitch_hz=?17, pitch_conf=?18, tonal=?19, loopable=?20,
                   peak_db=?21, rms_db=?22, crest_db=?23, brightness=?24, noisiness=?25, onset_rate=?26,
                   attack_ms=?27, low_ratio=?28, high_ratio=?29, description=?30, features=?31, peaks=?32
                 WHERE id=?1",
                params![
                    id,
                    ANALYSIS_VERSION,
                    dec.duration,
                    dec.sr,
                    dec.channels,
                    dec.bits,
                    l.domain,
                    l.category,
                    l.subcategory,
                    l.instrument,
                    l.kind,
                    l.bpm,
                    l.bpm_conf,
                    l.key,
                    l.key_conf,
                    // A note only means something for pitched material.
                    if a.pitch_conf > 0.35 && a.tonal > 0.4 { a.note.as_str() } else { "" },
                    a.pitch_hz,
                    a.pitch_conf,
                    a.tonal,
                    a.loopable,
                    a.peak_db,
                    a.rms_db,
                    a.crest_db,
                    a.brightness,
                    a.noisiness,
                    a.onset_rate,
                    a.attack_ms,
                    a.low_ratio,
                    a.high_ratio,
                    dec.meta,
                    feats,
                    dec.peaks
                ],
            )?;
            conn.execute("DELETE FROM tags WHERE sound_id=?1 AND source NOT IN ('user','ai')", [id])?;
            let mut st = conn.prepare_cached("INSERT OR IGNORE INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,?3,?4)")?;
            for (t, s, c) in &l.tags {
                st.execute(params![id, t, s, c])?;
            }
            if a.pitch_conf > 0.35 && a.tonal > 0.4 && !a.note.is_empty() {
                // "note:F#" style tag lets the graph link all sounds on a pitch class.
                let pc: String = a.note.chars().take_while(|c| !c.is_ascii_digit() && *c != '-').collect();
                st.execute(params![id, format!("note {pc}"), "audio", a.pitch_conf])?;
            }
            drop(st);
            conn.execute(
                "UPDATE sounds SET tags_text=(SELECT COALESCE(group_concat(tag,', '),'') FROM
                   (SELECT tag FROM tags WHERE sound_id=?1 ORDER BY conf DESC, tag)) WHERE id=?1",
                [id],
            )?;
        }
    }
    Ok(())
}

/// Analyse every pending sound with all cores. Writes in batches.
pub fn analyze_pending(db: &mut Db, threads: usize, prog: &Progress) -> Result<(u64, u64)> {
    let total: i64 = db.conn.query_row(
        "SELECT COUNT(*) FROM sounds WHERE analyzed < ?1",
        [ANALYSIS_VERSION],
        |r| r.get(0),
    )?;
    prog.set_stage("Analysing audio", total as u64);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(if threads == 0 { 0 } else { threads })
        .build()?;
    let (mut ok, mut bad) = (0u64, 0u64);
    let mut last_id = 0i64;
    loop {
        if prog.stopped() {
            break;
        }
        let jobs: Vec<Job> = {
            let mut st = db.conn.prepare(
                "SELECT s.id, s.path, l.name, s.folder, s.name FROM sounds s JOIN libraries l ON l.id=s.lib_id
                 WHERE s.analyzed < ?1 AND s.id > ?2 ORDER BY s.id LIMIT 256",
            )?;
            let rows = st.query_map(params![ANALYSIS_VERSION, last_id], |r| {
                Ok(Job { id: r.get(0)?, path: r.get(1)?, lib: r.get(2)?, folder: r.get(3)?, name: r.get(4)? })
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if jobs.is_empty() {
            break;
        }
        last_id = jobs.last().unwrap().id;
        let outcomes: Vec<Outcome> = pool.install(|| {
            jobs.par_iter()
                .map(|j| {
                    if prog.stopped() {
                        return None;
                    }
                    let o = analyze_one(j);
                    prog.done.fetch_add(1, Relaxed);
                    *prog.current.lock().unwrap() = j.name.clone();
                    Some(o)
                })
                .flatten()
                .collect()
        });
        let tx = db.conn.transaction()?;
        for o in &outcomes {
            write(&tx, o)?;
            match o {
                Outcome::Ok { .. } => ok += 1,
                Outcome::Err { .. } => {
                    bad += 1;
                    prog.failed.fetch_add(1, Relaxed);
                }
            }
        }
        tx.commit()?;
    }
    Ok((ok, bad))
}

/// Full pipeline used by both the CLI and the app.
pub fn run(db_path: &Path, threads: usize, analyze_audio: bool, prog: Arc<Progress>, log: impl Fn(String)) -> Result<()> {
    prog.running.store(true, Relaxed);
    let res = (|| -> Result<()> {
        let mut db = Db::open(db_path)?;
        let (a, c, r) = scan(&mut db, None, &prog)?;
        log(format!("scan: {a} new, {c} changed, {r} removed"));
        if analyze_audio && !prog.stopped() {
            let (ok, bad) = analyze_pending(&mut db, threads, &prog)?;
            log(format!("analysis: {ok} analysed, {bad} unreadable"));
        }
        if !prog.stopped() {
            db.conn.execute_batch("INSERT INTO fts(fts) VALUES('optimize'); PRAGMA optimize;")?;
        }
        Ok(())
    })();
    prog.running.store(false, Relaxed);
    *prog.stage.lock().unwrap() = if prog.stopped() { "Paused".into() } else { "Up to date".into() };
    res
}
