//! Stage 2a: analyse one file. Pure function of the file; no catalog access,
//! so it can run in this process or in an isolated worker process.

use crate::analyze::{self, Analysis};
use crate::classify::{classify, Labels};
use crate::decode::{decode_mono, overview};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Seconds of audio decoded per file for analysis.
pub const WINDOW_SECS: f64 = 45.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: i64,
    pub path: String,
    pub root: String,
    pub lib: String,
    pub folder: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Outcome {
    Ok { id: i64, dec: DecodedInfo, a: Analysis, l: Labels },
    Err { id: i64, msg: String },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DecodedInfo {
    pub duration: f64,
    pub sr: u32,
    pub channels: u32,
    pub bits: u32,
    pub meta: String,
    pub peaks: Vec<u8>,
}

/// Never panics: a decoder or analysis panic becomes a failed file.
pub fn analyze_one(j: &Job) -> Outcome {
    test_faults(j);
    let r = std::panic::catch_unwind(|| -> Result<Outcome> {
        let d = decode_mono(Path::new(&j.path), analyze::RATE, WINDOW_SECS)?;
        let mut a = analyze::analyze(&d.samples, d.rate, d.duration);
        a.make_finite();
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
        Ok(Err(e)) => Outcome::Err { id: j.id, msg: format!("{e:#}") },
        Err(_) => Outcome::Err { id: j.id, msg: "decoder panicked".into() },
    }
}

/// Lets the robustness tests stage a hang or a hard crash on one file.
fn test_faults(j: &Job) {
    if std::env::var_os("SONEM_TEST_FAULTS").is_none() {
        return;
    }
    if j.name.contains("fault_hang") {
        loop {
            std::hint::spin_loop();
        }
    }
    if j.name.contains("fault_abort") {
        std::process::abort();
    }
    if j.name.contains("fault_panic") {
        // Outside catch_unwind: takes the whole worker down.
        panic!("test fault");
    }
}
