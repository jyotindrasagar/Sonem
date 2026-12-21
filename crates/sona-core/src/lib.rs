//! Sona 2.0 core: library indexing, audio analysis, tagging, query language,
//! similarity and the AI-facing graph view of the catalog.

pub mod analyze;
pub mod classify;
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
pub const ANALYSIS_VERSION: i64 = 1;

pub const AUDIO_EXTS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "aifc", "flac", "mp3", "ogg", "oga", "m4a", "aac", "caf", "w64",
    "bwf", "opus", "wv",
];

/// Where the catalog lives. `SONA_DATA` overrides; otherwise a `Data` folder
/// beside the executable keeps the app portable and lets the CLI and the GUI
/// share one database when they sit in the same folder.
pub fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("SONA_DATA") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("Data")))
        .unwrap_or_else(|| PathBuf::from("Data"))
}

pub fn default_db_path() -> PathBuf {
    data_dir().join("sona.db")
}
