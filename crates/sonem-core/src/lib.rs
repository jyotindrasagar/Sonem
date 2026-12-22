//! Sonem core: library indexing, audio analysis, tagging, query language,
//! similarity and the AI-facing graph view of the catalog.

pub mod ai;
pub mod analyze;
pub mod classify;
pub mod clip;
pub mod db;
pub mod decode;
pub mod enrich;
pub mod graph;
pub mod index;
pub mod music;
pub mod query;
pub mod similar;
pub mod taxonomy;
pub mod update;

pub use db::Db;

use std::path::PathBuf;

/// Bump when analysis output changes so stale rows are re-analysed.
pub const ANALYSIS_VERSION: i64 = 3;

pub const AUDIO_EXTS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "aifc", "flac", "mp3", "ogg", "oga", "m4a", "aac", "caf", "w64",
    "bwf", "opus", "wv",
];

/// Where the catalog lives. `SONEM_DATA` overrides. On Windows it is a `Data`
/// folder beside the program, which keeps the app portable; elsewhere programs
/// cannot write there, so it is the user's own data folder.
pub fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("SONEM_DATA") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/Sonem");
    }
    if cfg!(unix) {
        return std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or(home.join(".local/share")).join("sonem");
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("Data")))
        .unwrap_or_else(|| PathBuf::from("Data"))
}

pub fn default_db_path() -> PathBuf {
    data_dir().join("sonem.db")
}

/// Append every panic to `Data/crash.log`, so a crash leaves something to read.
pub fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("crash.log")) {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let _ = writeln!(f, "[{secs}] Sonem {} thread {:?}: {info}\n{}", update::CURRENT, std::thread::current().name(), std::backtrace::Backtrace::force_capture());
        }
        default(info);
    }));
}
