//! Stage 1: find new, changed and removed files. Names only, no decoding, so
//! every sound is searchable within seconds of adding a library.

use super::Progress;
use crate::classify::{classify, group_key};
use crate::db::{clean_path, Db, Library};
use crate::AUDIO_EXTS;
use anyhow::Result;
use rusqlite::params;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

const CHUNK: usize = 500;

#[derive(Debug, Default, Clone)]
pub struct ScanReport {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    /// Things the user should know: offline drives, unreadable folders.
    pub notes: Vec<String>,
}

pub fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn skip_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("__MACOSX") || name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.starts_with('.')
}

/// Scan every library, or one. A problem in one library is noted and the
/// others are still scanned.
pub fn scan(db: &mut Db, only_lib: Option<i64>, prog: &Progress) -> Result<ScanReport> {
    let mut rep = ScanReport::default();
    for lib in db.libraries()?.iter().filter(|l| only_lib.map_or(true, |id| id == l.id)) {
        if prog.stopped() {
            break;
        }
        prog.set_stage(&format!("Scanning {}", lib.name), 0);
        if !Path::new(&lib.path).is_dir() {
            rep.notes.push(format!("{} is offline ({}), its records are kept", lib.name, lib.path));
            continue;
        }
        if let Err(e) = scan_lib(db, lib, prog, &mut rep) {
            rep.notes.push(format!("{}: scan failed: {e:#}", lib.name));
        }
    }
    Ok(rep)
}

struct Found {
    path: PathBuf,
    size: i64,
    mtime: i64,
}

type Known = HashMap<String, (i64, i64, i64)>;

fn scan_lib(db: &mut Db, lib: &Library, prog: &Progress, rep: &mut ScanReport) -> Result<()> {
    let root = PathBuf::from(&lib.path);
    let mut known: Known = HashMap::new();
    {
        let mut st = db.conn.prepare("SELECT path, id, size, mtime FROM sounds WHERE lib_id=?1")?;
        let rows = st.query_map([lib.id], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
        for r in rows {
            let (p, v) = r?;
            known.insert(p.to_lowercase(), v);
        }
    }
    let mut unreadable = 0usize;
    let mut seen = 0usize;
    let mut chunk: Vec<Found> = Vec::with_capacity(CHUNK);
    let walker = WalkDir::new(&root).follow_links(false).into_iter().filter_entry(|e| {
        !(e.file_type().is_dir() && e.depth() > 0 && skip_dir(&e.file_name().to_string_lossy()))
    });
    for entry in walker {
        if prog.stopped() {
            break;
        }
        let Ok(entry) = entry else {
            unreadable += 1;
            continue;
        };
        // "._x.wav" are macOS resource forks, not audio.
        if !entry.file_type().is_file() || !is_audio(entry.path()) || entry.file_name().to_string_lossy().starts_with("._") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            unreadable += 1;
            continue;
        };
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        seen += 1;
        prog.done.fetch_add(1, Relaxed);
        chunk.push(Found { path: entry.into_path(), size: meta.len() as i64, mtime });
        if chunk.len() >= CHUNK {
            store(db, lib, &root, &chunk, &mut known, rep)?;
            chunk.clear();
        }
    }
    store(db, lib, &root, &chunk, &mut known, rep)?;
    if prog.stopped() {
        return Ok(());
    }
    // Whatever was not seen is gone from disk. But when part of the tree could
    // not be read, or nothing at all was found, "not seen" proves nothing and
    // deleting would lose favourites and tags.
    if unreadable > 0 {
        rep.notes.push(format!("{}: {unreadable} files or folders could not be read; no records removed", lib.name));
    } else if seen == 0 && !known.is_empty() {
        rep.notes.push(format!("{}: folder looks empty; its records are kept", lib.name));
    } else {
        let tx = db.conn.transaction()?;
        for (id, _, _) in known.values() {
            rep.removed += tx.prepare_cached("DELETE FROM sounds WHERE id=?1")?.execute([id])?;
        }
        tx.commit()?;
    }
    db.conn.execute("UPDATE libraries SET last_scan=strftime('%s','now') WHERE id=?1", [lib.id])?;
    Ok(())
}

/// Write one chunk. Short transactions keep the app and the CLI usable meanwhile.
fn store(db: &mut Db, lib: &Library, root: &Path, chunk: &[Found], known: &mut Known, rep: &mut ScanReport) -> Result<()> {
    let tx = db.conn.transaction()?;
    for f in chunk {
        let path = clean_path(&f.path);
        if let Some((id, s, m)) = known.remove(&path.to_lowercase()) {
            if s != f.size || m != f.mtime {
                tx.prepare_cached("UPDATE sounds SET size=?2, mtime=?3, analyzed=0, failed='' WHERE id=?1")?.execute(params![id, f.size, f.mtime])?;
                rep.changed += 1;
            }
            continue;
        }
        let rel = f
            .path
            .parent()
            .and_then(|p| p.strip_prefix(root).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let stem = f.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = f.path.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let l = std::panic::catch_unwind(|| classify(&lib.name, &rel, &stem, "", 0.0, None)).unwrap_or_default();
        let tags_text = l.tags.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(", ");
        // OR IGNORE: with nested libraries the file already belongs to the other one.
        let n = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO sounds(lib_id,path,folder,name,ext,grp,size,mtime,domain,category,instrument,kind,bpm,musical_key,tags_text)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            )?
            .execute(params![
                lib.id,
                path,
                rel,
                stem,
                ext,
                group_key(&rel, &stem),
                f.size,
                f.mtime,
                l.domain,
                l.category,
                l.instrument,
                l.kind,
                l.bpm,
                l.key,
                tags_text
            ])?;
        if n == 0 {
            continue;
        }
        let id = tx.last_insert_rowid();
        for (t, src, c) in &l.tags {
            tx.prepare_cached("INSERT OR IGNORE INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,?3,?4)")?.execute(params![id, t, src, c])?;
        }
        rep.added += 1;
    }
    tx.commit()?;
    Ok(())
}
