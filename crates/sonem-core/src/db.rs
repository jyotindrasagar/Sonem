use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

pub const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -65536;

CREATE TABLE IF NOT EXISTS libraries (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE COLLATE NOCASE,
  name TEXT NOT NULL,
  added INTEGER NOT NULL,
  last_scan INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS sounds (
  id INTEGER PRIMARY KEY,
  lib_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
  path TEXT NOT NULL UNIQUE COLLATE NOCASE,
  folder TEXT NOT NULL,          -- path relative to the library root, '/' separated
  name TEXT NOT NULL,            -- file stem
  ext TEXT NOT NULL,
  grp TEXT NOT NULL DEFAULT '',  -- variation group: folder + name without take numbers
  size INTEGER NOT NULL,
  mtime INTEGER NOT NULL,
  analyzed INTEGER NOT NULL DEFAULT 0,   -- analysis version, 0 = pending
  failed TEXT NOT NULL DEFAULT '',
  enriched INTEGER NOT NULL DEFAULT 0,   -- 1 once the local LLM has described it
  duration REAL, sr INTEGER, channels INTEGER, bits INTEGER,
  domain TEXT NOT NULL DEFAULT '',       -- music | sfx | tonal_sfx | ambience | voice
  category TEXT NOT NULL DEFAULT '',     -- UCS-style category, e.g. FOOTSTEPS
  subcategory TEXT NOT NULL DEFAULT '',
  instrument TEXT NOT NULL DEFAULT '',   -- kick, hi-hat, pad, ...
  kind TEXT NOT NULL DEFAULT '',         -- loop | oneshot | full | stem | ambience
  bpm REAL, bpm_conf REAL,
  musical_key TEXT NOT NULL DEFAULT '',  -- e.g. 'F# minor'
  key_conf REAL,
  note TEXT NOT NULL DEFAULT '',         -- dominant pitch, e.g. 'F#3'
  pitch_hz REAL, pitch_conf REAL,
  tonal REAL, loopable REAL,
  peak_db REAL, rms_db REAL, crest_db REAL,
  brightness REAL, noisiness REAL, onset_rate REAL, attack_ms REAL,
  low_ratio REAL, high_ratio REAL,
  description TEXT NOT NULL DEFAULT '',  -- embedded metadata / sidecar text
  ai_desc TEXT NOT NULL DEFAULT '',
  tags_text TEXT NOT NULL DEFAULT '',    -- denormalised tag list for full-text search
  features BLOB,
  peaks BLOB,
  favorite INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS sounds_lib ON sounds(lib_id);
CREATE INDEX IF NOT EXISTS sounds_pending ON sounds(analyzed);
CREATE INDEX IF NOT EXISTS sounds_domain ON sounds(domain, category);
CREATE INDEX IF NOT EXISTS sounds_key ON sounds(musical_key);
CREATE INDEX IF NOT EXISTS sounds_note ON sounds(note);
CREATE INDEX IF NOT EXISTS sounds_bpm ON sounds(bpm);
CREATE INDEX IF NOT EXISTS sounds_grp ON sounds(grp);

CREATE TABLE IF NOT EXISTS tags (
  sound_id INTEGER NOT NULL REFERENCES sounds(id) ON DELETE CASCADE,
  tag TEXT NOT NULL,
  source TEXT NOT NULL,  -- path | name | meta | audio | ai | user
  conf REAL NOT NULL DEFAULT 1,
  PRIMARY KEY (sound_id, tag)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS tags_tag ON tags(tag);

CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(
  name, folder, tags_text, category, description, ai_desc,
  content='sounds', content_rowid='id',
  tokenize='unicode61 remove_diacritics 2', prefix='2 3'
);
CREATE TRIGGER IF NOT EXISTS fts_ai AFTER INSERT ON sounds BEGIN
  INSERT INTO fts(rowid,name,folder,tags_text,category,description,ai_desc)
  VALUES(new.id,new.name,new.folder,new.tags_text,new.category,new.description,new.ai_desc);
END;
CREATE TRIGGER IF NOT EXISTS fts_ad AFTER DELETE ON sounds BEGIN
  INSERT INTO fts(fts,rowid,name,folder,tags_text,category,description,ai_desc)
  VALUES('delete',old.id,old.name,old.folder,old.tags_text,old.category,old.description,old.ai_desc);
END;
CREATE TRIGGER IF NOT EXISTS fts_au AFTER UPDATE OF name,folder,tags_text,category,description,ai_desc ON sounds BEGIN
  INSERT INTO fts(fts,rowid,name,folder,tags_text,category,description,ai_desc)
  VALUES('delete',old.id,old.name,old.folder,old.tags_text,old.category,old.description,old.ai_desc);
  INSERT INTO fts(rowid,name,folder,tags_text,category,description,ai_desc)
  VALUES(new.id,new.name,new.folder,new.tags_text,new.category,new.description,new.ai_desc);
END;
"#;

pub struct Db {
    pub conn: Connection,
}

#[derive(Debug, Clone, Serialize)]
pub struct Library {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub sounds: i64,
    pub analyzed: i64,
    pub enriched: i64,
}

/// One row as the UI and the CLI see it.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Sound {
    pub id: i64,
    pub lib: String,
    pub path: String,
    pub folder: String,
    pub name: String,
    pub ext: String,
    pub duration: Option<f64>,
    pub sr: Option<i64>,
    pub channels: Option<i64>,
    pub domain: String,
    pub category: String,
    pub instrument: String,
    pub kind: String,
    pub bpm: Option<f64>,
    pub musical_key: String,
    pub note: String,
    pub tonal: Option<f64>,
    pub loudness: Option<f64>,
    pub tags: String,
    pub desc: String,
    pub favorite: bool,
    /// The key is only a guess.
    pub key_guess: bool,
}

pub const SOUND_COLS: &str = "s.id, l.name, s.path, s.folder, s.name, s.ext, s.duration, s.sr, s.channels, \
    s.domain, s.category, s.instrument, s.kind, s.bpm, s.musical_key, s.note, s.tonal, s.rms_db, s.tags_text, \
    CASE WHEN s.ai_desc<>'' THEN s.ai_desc ELSE s.description END, s.favorite, COALESCE(s.key_conf,1)<0.3 AND s.musical_key<>''";

/// The likely key of a stored feature vector.
pub fn guess_from(features: &[u8]) -> Option<String> {
    use crate::analyze::{F_CHROMA, F_LEN};
    if features.len() != F_LEN * 4 {
        return None;
    }
    let mut c = [0f64; 12];
    for (i, b) in features[F_CHROMA * 4..(F_CHROMA + 12) * 4].chunks_exact(4).enumerate() {
        c[i] = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64;
    }
    crate::music::guess_key(&c)
}

pub fn sound_from_row(r: &rusqlite::Row) -> rusqlite::Result<Sound> {
    Ok(Sound {
        id: r.get(0)?,
        lib: r.get(1)?,
        path: r.get(2)?,
        folder: r.get(3)?,
        name: r.get(4)?,
        ext: r.get(5)?,
        duration: r.get(6)?,
        sr: r.get(7)?,
        channels: r.get(8)?,
        domain: r.get(9)?,
        category: r.get(10)?,
        instrument: r.get(11)?,
        kind: r.get(12)?,
        bpm: r.get(13)?,
        musical_key: r.get(14)?,
        note: r.get(15)?,
        tonal: r.get(16)?,
        loudness: r.get(17)?,
        tags: r.get(18)?,
        desc: r.get(19)?,
        favorite: r.get::<_, i64>(20)? != 0,
        key_guess: r.get::<_, i64>(21)? != 0,
    })
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        conn.execute_batch(SCHEMA).with_context(|| format!("the catalog {} cannot be read", path.display()))?;
        let db = Self { conn };
        // A catalog opened for the first time by this version; worth trying again if it fails.
        let _ = db.fill_in_keys();
        Ok(db)
    }

    /// Give music without a trusted key its likely one, from the stored notes. Runs once.
    fn fill_in_keys(&self) -> Result<()> {
        let v: i64 = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v >= 1 {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        let found: Vec<(i64, String)> = {
            let mut st = tx.prepare("SELECT id, features FROM sounds WHERE musical_key='' AND domain IN ('music','tonal_sfx') AND duration>4 AND features IS NOT NULL")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
            rows.flatten().filter_map(|(id, b)| Some((id, guess_from(&b)?))).collect()
        };
        for (id, k) in found {
            tx.execute("UPDATE sounds SET musical_key=?2, key_conf=?3 WHERE id=?1", params![id, k, crate::music::GUESS])?;
        }
        tx.execute_batch("PRAGMA user_version=1")?;
        tx.commit()?;
        Ok(())
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&crate::default_db_path())
    }

    pub fn add_library(&self, path: &Path) -> Result<i64> {
        let path = std::fs::canonicalize(path)
            .with_context(|| format!("folder not found: {}", path.display()))?;
        anyhow::ensure!(path.is_dir(), "not a folder: {}", path.display());
        let p = clean_path(&path);
        let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
        // Library names are used as filters, so two "SFX" folders need to differ.
        let taken = |n: &str| -> Result<bool> {
            Ok(self.conn.query_row("SELECT COUNT(*) FROM libraries WHERE name=?1 COLLATE NOCASE AND path<>?2", params![n, p], |r| r.get::<_, i64>(0))? > 0)
        };
        let mut name = base.clone();
        if taken(&name)? {
            if let Some(up) = path.parent().and_then(|x| x.file_name()) {
                name = format!("{base} ({})", up.to_string_lossy());
            }
        }
        let mut n = 2;
        while taken(&name)? {
            name = format!("{base} {n}");
            n += 1;
        }
        self.conn.execute(
            "INSERT INTO libraries(path,name,added) VALUES(?1,?2,strftime('%s','now'))
             ON CONFLICT(path) DO NOTHING",
            params![p, name],
        )?;
        Ok(self
            .conn
            .query_row("SELECT id FROM libraries WHERE path=?1", [p], |r| r.get(0))?)
    }

    pub fn remove_library(&self, id_or_name: &str) -> Result<usize> {
        let n = self.conn.execute(
            "DELETE FROM libraries WHERE CAST(id AS TEXT)=?1 OR name=?1 COLLATE NOCASE OR path=?1",
            [id_or_name],
        )?;
        Ok(n)
    }

    pub fn libraries(&self) -> Result<Vec<Library>> {
        let mut st = self.conn.prepare(
            "SELECT l.id, l.path, l.name, COUNT(s.id),
                    COALESCE(SUM(s.analyzed>0),0), COALESCE(SUM(s.enriched>0),0)
             FROM libraries l LEFT JOIN sounds s ON s.lib_id=l.id GROUP BY l.id ORDER BY l.name",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(Library {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    name: r.get(2)?,
                    sounds: r.get(3)?,
                    analyzed: r.get(4)?,
                    enriched: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn sound(&self, id: i64) -> Result<Option<Sound>> {
        let sql = format!(
            "SELECT {SOUND_COLS} FROM sounds s JOIN libraries l ON l.id=s.lib_id WHERE s.id=?1"
        );
        Ok(self.conn.query_row(&sql, [id], sound_from_row).optional()?)
    }

    pub fn peaks(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT peaks FROM sounds WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .flatten())
    }

    pub fn set_favorite(&self, id: i64, fav: bool) -> Result<()> {
        self.conn
            .execute("UPDATE sounds SET favorite=?2 WHERE id=?1", params![id, fav as i64])?;
        Ok(())
    }

    /// Add or remove user tags. User tags survive re-analysis.
    pub fn edit_tags(&self, id: i64, add: &[String], remove: &[String]) -> Result<()> {
        for t in add {
            let t = crate::taxonomy::canon_tag(t);
            self.conn.execute(
                "INSERT INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,'user',1)
                 ON CONFLICT(sound_id,tag) DO UPDATE SET source='user', conf=1",
                params![id, t],
            )?;
        }
        for t in remove {
            self.conn.execute(
                "DELETE FROM tags WHERE sound_id=?1 AND tag=?2",
                params![id, crate::taxonomy::canon_tag(t)],
            )?;
        }
        self.refresh_tags_text(id)
    }

    pub fn refresh_tags_text(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE sounds SET tags_text=(SELECT COALESCE(group_concat(tag,', '),'') FROM
               (SELECT tag FROM tags WHERE sound_id=?1 ORDER BY conf DESC, tag)) WHERE id=?1",
            [id],
        )?;
        Ok(())
    }

    pub fn tags_of(&self, id: i64) -> Result<Vec<(String, String, f64)>> {
        let mut st = self
            .conn
            .prepare("SELECT tag, source, conf FROM tags WHERE sound_id=?1 ORDER BY conf DESC, tag")?;
        let v = st
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Files that could not be analysed: (id, reason, path).
    pub fn unreadable(&self) -> Result<Vec<(i64, String, String)>> {
        let mut st = self.conn.prepare("SELECT id, failed, path FROM sounds WHERE failed<>'' ORDER BY failed, path")?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    /// Health report: catalog integrity, offline libraries, unfinished work.
    pub fn doctor(&self) -> Result<String> {
        use std::fmt::Write;
        let mut o = String::new();
        let ok: String = self.conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        let _ = writeln!(o, "catalog: {ok}");
        let fts = self.conn.execute("INSERT INTO fts(fts, rank) VALUES('integrity-check', 1)", []);
        let _ = writeln!(o, "search index: {}", fts.map(|_| "ok".to_string()).unwrap_or_else(|e| format!("damaged ({e}); fix: sonem doctor --repair")));
        for l in self.libraries()? {
            let state = if Path::new(&l.path).is_dir() { "online" } else { "OFFLINE" };
            let _ = writeln!(o, "library {}: {state}, {} sounds, {} analysed, {}", l.name, l.sounds, l.analyzed, l.path);
        }
        let pending: i64 = self.conn.query_row("SELECT COUNT(*) FROM sounds WHERE analyzed<?1", [crate::ANALYSIS_VERSION], |r| r.get(0))?;
        let _ = writeln!(o, "waiting for analysis: {pending}{}", if pending > 0 { "  (run: sonem index)" } else { "" });
        let mut st = self.conn.prepare("SELECT failed, COUNT(*) FROM sounds WHERE failed<>'' GROUP BY failed ORDER BY 2 DESC LIMIT 20")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for r in rows {
            let (why, n) = r?;
            let _ = writeln!(o, "unreadable: {n} x {why}");
        }
        let crash = crate::data_dir().join("crash.log");
        if crash.exists() {
            let _ = writeln!(o, "crash log: {}", crash.display());
        }
        Ok(o)
    }

    /// Rebuild the full-text index from the catalog rows.
    pub fn repair(&self) -> Result<()> {
        self.conn.execute_batch("INSERT INTO fts(fts) VALUES('rebuild'); REINDEX; PRAGMA optimize;")?;
        Ok(())
    }

    pub fn counts(&self) -> Result<(i64, i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(analyzed>0),0), COALESCE(SUM(enriched>0),0) FROM sounds",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }
}

pub fn clean_path(p: &Path) -> String {
    let s = p.to_string_lossy().into_owned();
    // Strip the verbatim prefix canonicalize adds on Windows.
    s.strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .or_else(|| s.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or(s)
}
