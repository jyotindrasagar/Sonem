//! Stage 2b: isolated analysis workers.
//!
//! Each worker is a child process of this same program (`--analysis-worker`)
//! that reads one JSON job per line and answers with one JSON result per
//! line. A file that hangs is killed at its time limit, a file that crashes
//! the decoder only takes its own worker down; either way that one file is
//! marked unreadable and the rest of the library carries on.

use super::analyze::{analyze_one, Job, Outcome};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WORKER_ARG: &str = "--analysis-worker";
const READY: &str = "sonem-worker-ready";

/// Longest one file may take before it is given up (`SONEM_FILE_TIMEOUT` seconds).
pub fn time_limit() -> Duration {
    let s = std::env::var("SONEM_FILE_TIMEOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(90u64);
    Duration::from_secs(s.max(1))
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
}

impl Proc {
    fn spawn() -> Option<Proc> {
        let exe = std::env::var_os("SONEM_WORKER_EXE").map(Into::into).or_else(|| std::env::current_exe().ok())?;
        let mut cmd = Command::new(exe);
        cmd.arg(WORKER_ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window, below-normal priority: indexing must never
            // make the rest of the computer (or the app itself) sluggish.
            cmd.creation_flags(0x0800_0000 | 0x0000_4000);
        }
        let mut child = cmd.spawn().ok()?;
        let stdin = child.stdin.take()?;
        let out = child.stdout.take()?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let p = Proc { child, stdin, rx };
        match p.rx.recv_timeout(Duration::from_secs(20)) {
            Ok(l) if l == READY => Some(p),
            _ => None, // dropped, which kills it
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One slot of the pool: owns a worker process and replaces it when it dies.
#[derive(Default)]
pub struct Worker {
    proc: Option<Proc>,
    /// Worker processes cannot be started here; analyse in this process.
    inline: bool,
}

impl Worker {
    /// Analyse one file. `None` when `stopped` turned true while waiting.
    pub fn run(&mut self, job: &Job, stopped: &dyn Fn() -> bool) -> Option<Outcome> {
        let limit = time_limit();
        // Second attempt covers a worker that died between two files.
        for _ in 0..2 {
            if self.proc.is_none() && !self.inline {
                self.proc = Proc::spawn().or_else(Proc::spawn);
                self.inline = self.proc.is_none();
            }
            let Some(p) = self.proc.as_mut() else {
                return Some(analyze_one(job));
            };
            let mut line = serde_json::to_string(job).ok()?;
            line.push('\n');
            if p.stdin.write_all(line.as_bytes()).and_then(|_| p.stdin.flush()).is_err() {
                self.proc = None;
                continue;
            }
            let start = Instant::now();
            loop {
                match p.rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(l) => {
                        return Some(serde_json::from_str(&l).unwrap_or_else(|e| Outcome::Err { id: job.id, msg: format!("bad worker answer: {e}") }));
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        self.proc = None;
                        return Some(Outcome::Err { id: job.id, msg: "the decoder crashed on this file".into() });
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if stopped() {
                            self.proc = None;
                            return None;
                        }
                        if start.elapsed() > limit {
                            self.proc = None;
                            return Some(Outcome::Err { id: job.id, msg: format!("timed out after {} s", limit.as_secs()) });
                        }
                    }
                }
            }
        }
        Some(Outcome::Err { id: job.id, msg: "analysis worker could not be started".into() })
    }
}

/// Call first in `main`. Returns true when this process was a worker and is done.
pub fn worker_main() -> bool {
    if std::env::args().nth(1).as_deref() != Some(WORKER_ARG) {
        return false;
    }
    #[cfg(unix)]
    unsafe {
        extern "C" {
            fn nice(inc: i32) -> i32;
        }
        nice(10); // below-normal priority, as on Windows
    }
    #[cfg(windows)]
    unsafe {
        extern "system" {
            fn SetErrorMode(mode: u32) -> u32;
        }
        SetErrorMode(0x0001 | 0x0002 | 0x8000); // no crash dialogs from a bad file
    }
    // If the parent disappears while a file hangs, nobody is left to kill us.
    let busy: Arc<Mutex<Option<Instant>>> = Default::default();
    let b = busy.clone();
    let limit = time_limit() + Duration::from_secs(10);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if b.lock().is_ok_and(|b| b.is_some_and(|t| t.elapsed() > limit)) {
            std::process::exit(3);
        }
    });
    let mut out = std::io::stdout();
    if writeln!(out, "{READY}").and_then(|_| out.flush()).is_err() {
        return true;
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(job) = serde_json::from_str::<Job>(&line) else { continue };
        *busy.lock().unwrap() = Some(Instant::now());
        let o = analyze_one(&job);
        *busy.lock().unwrap() = None;
        let Ok(s) = serde_json::to_string(&o) else { break };
        if writeln!(out, "{s}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    true
}
