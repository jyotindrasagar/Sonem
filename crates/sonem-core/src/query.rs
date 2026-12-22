//! Query language shared by the app search box and the AI CLI.
//!
//!   rustle gravel -indoor type:sfx cat:footsteps key:F# note:F#
//!   bpm:120  bpm:118..126  dur:<2  dur:1..5  is:loop  is:oneshot  is:tonal
//!   inst:hi-hat  tag:dark  lib:"Boom Library"  folder:Foley/Cloth  is:fav
//!
//! Free words are matched (with synonyms) against name, folder, tags,
//! category and descriptions, ranked by BM25. Filters combine with AND.

use crate::db::{sound_from_row, Db, Sound, SOUND_COLS};
use crate::music::{parse_key, NOTES};
use crate::taxonomy::{canon_tag, domain_alias, expand};
use anyhow::Result;
use rusqlite::types::Value;
use serde::Serialize;

#[derive(Debug, Default, Clone, Serialize)]
pub struct Filter {
    pub words: Vec<String>,
    pub exclude: Vec<String>,
    pub domains: Vec<String>,
    pub categories: Vec<String>,
    pub instruments: Vec<String>,
    pub tags: Vec<String>,
    pub key: Option<String>,
    pub note: Option<String>,
    pub bpm: Option<(f64, f64)>,
    pub dur: Option<(f64, f64)>,
    /// Spectral centre in Hz: low is dark, high is bright.
    pub bright: Option<(f64, f64)>,
    /// Average level in dB.
    pub loud: Option<(f64, f64)>,
    pub kinds: Vec<String>,
    pub tonal: Option<bool>,
    pub fav: bool,
    pub libs: Vec<String>,
    pub folder: Option<String>,
    pub ids: Vec<i64>,
}

fn range(v: &str, tol: f64) -> Option<(f64, f64)> {
    let v = v.trim();
    if let Some((a, b)) = v.split_once("..") {
        let a = a.parse().unwrap_or(0.0);
        let b = b.parse().unwrap_or(f64::MAX);
        return Some((a, b));
    }
    if let Some(r) = v.strip_prefix("<=").or_else(|| v.strip_prefix('<')) {
        return r.parse().ok().map(|x| (0.0, x));
    }
    if let Some(r) = v.strip_prefix(">=").or_else(|| v.strip_prefix('>')) {
        return r.parse().ok().map(|x| (x, f64::MAX));
    }
    v.parse::<f64>().ok().map(|x| (x - tol, x + tol))
}

/// Split respecting double quotes.
fn split(q: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in q.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Filter {
    pub fn parse(q: &str) -> Filter {
        let mut f = Filter::default();
        for tok in split(q) {
            let Some((k, v)) = tok.split_once(':').filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphabetic())) else {
                if let Some(x) = tok.strip_prefix('-').filter(|x| !x.is_empty()) {
                    f.exclude.push(x.to_lowercase());
                } else {
                    f.words.push(tok.to_lowercase());
                }
                continue;
            };
            let v = v.to_string();
            match k.to_lowercase().as_str() {
                "type" | "domain" | "t" => f.domains.extend(v.split(',').filter_map(domain_alias).map(String::from)),
                "cat" | "category" | "c" => f.categories.extend(v.split(',').map(|s| s.to_uppercase().replace('_', " "))),
                "inst" | "instrument" | "i" => f.instruments.extend(v.split(',').map(canon_tag)),
                "tag" => f.tags.extend(v.split(',').map(canon_tag)),
                "key" | "k" => f.key = Some(v),
                "note" | "pitch" | "n" => f.note = Some(v),
                "bpm" | "tempo" => f.bpm = range(&v, 2.0),
                "dur" | "duration" | "len" => f.dur = range(&v, 0.5),
                "bright" | "brightness" | "tone" => f.bright = match v.to_lowercase().as_str() {
                    "dark" => Some((0.0, 330.0)),
                    "bright" => Some((725.0, f64::MAX)),
                    v => range(v, 50.0),
                },
                "loud" | "loudness" | "level" => f.loud = match v.to_lowercase().as_str() {
                    "quiet" => Some((-1000.0, -25.0)),
                    "loud" => Some((-18.0, 1000.0)),
                    v => range(v, 1.5).map(|(a, b)| (if a == 0.0 { -1000.0 } else { a }, b)),
                },
                "lib" | "library" => f.libs.push(v),
                "folder" | "in" | "path" => f.folder = Some(v.replace('\\', "/")),
                "id" => f.ids.extend(v.split(',').filter_map(|s| s.parse::<i64>().ok())),
                "is" | "kind" => match v.to_lowercase().as_str() {
                    "loop" | "loops" => f.kinds.push("loop".into()),
                    "oneshot" | "one-shot" | "shot" | "hit" => f.kinds.push("oneshot".into()),
                    "full" | "track" | "song" => f.kinds.push("full".into()),
                    "stem" => f.kinds.push("stem".into()),
                    "amb" | "ambience" => f.kinds.push("ambience".into()),
                    "tonal" | "pitched" => f.tonal = Some(true),
                    "noisy" | "atonal" | "noise" => f.tonal = Some(false),
                    "fav" | "favorite" | "favourite" | "starred" => f.fav = true,
                    other => f.tags.push(canon_tag(other)),
                },
                _ => f.words.push(tok.to_lowercase()),
            }
        }
        f
    }

    /// FTS5 MATCH expression with synonym expansion, or None.
    fn fts(&self) -> Option<String> {
        let quote = |s: &str| format!("\"{}\"", s.replace('"', ""));
        let terms: Vec<String> = self
            .words
            .iter()
            .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
            .map(|w| {
                let alts: Vec<String> = expand(w)
                    .into_iter()
                    .map(|s| {
                        let parts: Vec<String> = s
                            .split(|c: char| !c.is_alphanumeric())
                            .filter(|p| !p.is_empty())
                            .map(String::from)
                            .collect();
                        if parts.len() > 1 {
                            quote(&parts.join(" "))
                        } else if s.chars().count() >= 3 {
                            format!("{}*", quote(&s))
                        } else {
                            quote(&s)
                        }
                    })
                    .collect();
                format!("({})", alts.join(" OR "))
            })
            .collect();
        if terms.is_empty() {
            return None;
        }
        let mut expr = terms.join(" AND ");
        for x in &self.exclude {
            expr = format!("{expr} NOT {}", quote(x));
        }
        Some(expr)
    }

    /// WHERE clause and parameters. `skip` leaves one facet out, so facet
    /// counts show what selecting another value of that facet would give.
    pub fn sql(&self, skip: &str) -> (String, Vec<Value>, bool) {
        let mut w: Vec<String> = vec!["1=1".into()];
        let mut p: Vec<Value> = vec![];
        let mut ph = |p: &mut Vec<Value>, v: Value| {
            p.push(v);
            format!("?{}", p.len())
        };
        let fts = self.fts();
        if let Some(m) = &fts {
            let x = ph(&mut p, Value::Text(m.clone()));
            w.push(format!("s.id IN (SELECT rowid FROM fts WHERE fts MATCH {x})"));
        } else if !self.exclude.is_empty() {
            for x in &self.exclude {
                let x = ph(&mut p, Value::Text(format!("\"{}\"", x.replace('"', ""))));
                w.push(format!("s.id NOT IN (SELECT rowid FROM fts WHERE fts MATCH {x})"));
            }
        }
        let list = |p: &mut Vec<Value>, col: &str, vals: &[String], ph: &mut dyn FnMut(&mut Vec<Value>, Value) -> String| {
            let xs: Vec<String> = vals.iter().map(|v| ph(p, Value::Text(v.clone()))).collect();
            format!("{col} IN ({}) COLLATE NOCASE", xs.join(","))
        };
        if !self.domains.is_empty() && skip != "domain" {
            w.push(list(&mut p, "s.domain", &self.domains, &mut ph));
        }
        if !self.categories.is_empty() && skip != "category" {
            w.push(list(&mut p, "s.category", &self.categories, &mut ph));
        }
        if !self.instruments.is_empty() && skip != "instrument" {
            let xs: Vec<String> = self.instruments.iter().map(|v| ph(&mut p, Value::Text(v.clone()))).collect();
            w.push(format!(
                "(s.instrument IN ({0}) OR s.id IN (SELECT sound_id FROM tags WHERE tag IN ({0})))",
                xs.join(",")
            ));
        }
        for t in &self.tags {
            let x = ph(&mut p, Value::Text(t.clone()));
            w.push(format!("s.id IN (SELECT sound_id FROM tags WHERE tag={x})"));
        }
        if !self.kinds.is_empty() && skip != "kind" {
            w.push(list(&mut p, "s.kind", &self.kinds, &mut ph));
        }
        if let Some(k) = &self.key {
            if skip != "key" {
                // Several keys ("Am,C") mean any of them; "minor" alone means any root.
                let mut any: Vec<String> = vec![];
                for k in k.split(',').map(str::trim).filter(|k| !k.is_empty()) {
                    if ["minor", "major"].contains(&k.to_lowercase().as_str()) {
                        let a = ph(&mut p, Value::Text(format!("% {}", k.to_lowercase())));
                        any.push(format!("s.musical_key LIKE {a}"));
                        continue;
                    }
                    let Some((pc, mode)) = parse_key(k) else { continue };
                    // Enharmonics are normalised to sharps at index time.
                    let root = NOTES[pc];
                    if let Some(minor) = mode {
                        let a = ph(&mut p, Value::Text(format!("{root} {}", if minor { "minor" } else { "major" })));
                        any.push(format!("s.musical_key={a}"));
                    } else {
                        // A bare root also matches tonal SFX whose pitch is that note.
                        let a = ph(&mut p, Value::Text(format!("{root} %")));
                        let b = ph(&mut p, Value::Text(root.to_string()));
                        let c = ph(&mut p, Value::Text(format!("note {root}")));
                        any.push(format!("s.musical_key LIKE {a} OR s.musical_key={b} OR s.id IN (SELECT sound_id FROM tags WHERE tag={c})"));
                    }
                }
                if !any.is_empty() {
                    w.push(format!("({})", any.join(" OR ")));
                }
            }
        }
        if let Some(n) = &self.note {
            if let Some((pc, _)) = parse_key(n.trim_end_matches(|c: char| c.is_ascii_digit())) {
                let octave: String = n.chars().filter(|c| c.is_ascii_digit()).collect();
                if octave.is_empty() {
                    let x = ph(&mut p, Value::Text(format!("note {}", NOTES[pc])));
                    w.push(format!("s.id IN (SELECT sound_id FROM tags WHERE tag={x})"));
                } else {
                    let x = ph(&mut p, Value::Text(format!("{}{}", NOTES[pc], octave)));
                    w.push(format!("s.note={x}"));
                }
            }
        }
        if let Some((a, b)) = self.bpm {
            if skip != "bpm" {
                let x = ph(&mut p, Value::Real(a));
                let y = ph(&mut p, Value::Real(b));
                w.push(format!("s.bpm BETWEEN {x} AND {y}"));
            }
        }
        if let Some((a, b)) = self.dur {
            if skip != "dur" {
                let x = ph(&mut p, Value::Real(a));
                let y = ph(&mut p, Value::Real(b));
                w.push(format!("s.duration BETWEEN {x} AND {y}"));
            }
        }
        for (col, v) in [("s.brightness", self.bright), ("s.rms_db", self.loud)] {
            if let Some((a, b)) = v {
                let x = ph(&mut p, Value::Real(a));
                let y = ph(&mut p, Value::Real(b));
                w.push(format!("{col} BETWEEN {x} AND {y}"));
            }
        }
        if let Some(t) = self.tonal {
            w.push(if t { "s.tonal >= 0.55".into() } else { "s.tonal < 0.3".into() });
        }
        if self.fav {
            w.push("s.favorite=1".into());
        }
        if !self.libs.is_empty() && skip != "lib" {
            let xs: Vec<String> = self
                .libs
                .iter()
                .map(|l| {
                    let x = ph(&mut p, Value::Text(l.clone()));
                    format!("(l.name={x} COLLATE NOCASE OR CAST(l.id AS TEXT)={x})")
                })
                .collect();
            w.push(format!("({})", xs.join(" OR ")));
        }
        if let Some(fo) = &self.folder {
            if skip != "folder" {
                let x = ph(&mut p, Value::Text(fo.trim_matches('/').to_string()));
                let y = ph(&mut p, Value::Text(format!("{}/%", fo.trim_matches('/'))));
                w.push(format!("(s.folder={x} COLLATE NOCASE OR s.folder LIKE {y})"));
            }
        }
        if !self.ids.is_empty() {
            w.push(format!(
                "s.id IN ({})",
                self.ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")
            ));
        }
        (w.join(" AND "), p, fts.is_some())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Sort {
    Relevance,
    Name,
    Duration,
    Bpm,
    Key,
    Recent,
}

pub fn search(db: &Db, f: &Filter, sort: Sort, limit: usize, offset: usize) -> Result<Vec<Sound>> {
    let (w, mut p, has_fts) = f.sql("");
    let order = match sort {
        Sort::Relevance if has_fts => "r.rank, s.name",
        Sort::Relevance => "s.folder, s.name",
        Sort::Name => "s.name COLLATE NOCASE",
        Sort::Duration => "s.duration",
        Sort::Bpm => "s.bpm IS NULL, s.bpm",
        Sort::Key => "s.musical_key='' , s.musical_key, s.note",
        Sort::Recent => "s.id DESC",
    };
    // One tempo was asked for (`bpm:110`, the knob): the closest come first.
    let order = match f.bpm {
        Some((a, b)) if sort == Sort::Relevance && b - a <= 8.1 => format!("ABS(ROUND(s.bpm) - {:.1}), {order}", ((a + b) / 2.0).round()),
        _ => order.to_string(),
    };
    // Sounds whose key is only guessed come after the sure ones.
    let order = if f.key.is_some() && sort == Sort::Relevance { format!("COALESCE(s.key_conf,1)<0.3, {order}") } else { order };
    let join = if has_fts && sort == Sort::Relevance {
        // Re-run MATCH to rank: name and tags weigh most.
        p.push(p[0].clone());
        format!(
            "JOIN (SELECT rowid AS id, bm25(fts, 8.0, 3.0, 6.0, 4.0, 1.5, 2.0) AS rank FROM fts WHERE fts MATCH ?{}) r ON r.id=s.id",
            p.len()
        )
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT {SOUND_COLS} FROM sounds s JOIN libraries l ON l.id=s.lib_id {join} WHERE {w} ORDER BY {order} LIMIT {limit} OFFSET {offset}"
    );
    let mut st = db.conn.prepare_cached(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(p.iter()), sound_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn count(db: &Db, f: &Filter) -> Result<i64> {
    let (w, p, _) = f.sql("");
    let sql = format!("SELECT COUNT(*) FROM sounds s JOIN libraries l ON l.id=s.lib_id WHERE {w}");
    Ok(db.conn.query_row(&sql, rusqlite::params_from_iter(p.iter()), |r| r.get(0))?)
}

/// Counts per value of one facet under the current filter (that facet left out).
pub fn facet(db: &Db, f: &Filter, facet: &str, limit: usize) -> Result<Vec<(String, i64)>> {
    let (col, skip) = match facet {
        "domain" => ("s.domain", "domain"),
        "category" => ("s.category", "category"),
        "instrument" => ("s.instrument", "instrument"),
        "kind" => ("s.kind", "kind"),
        "key" => ("s.musical_key", "key"),
        "lib" => ("l.name", "lib"),
        "folder" => ("s.folder", "folder"),
        "bpm" => ("CAST(ROUND(s.bpm/5.0)*5 AS INTEGER)", "bpm"),
        "tag" => {
            let (w, p, _) = f.sql("");
            let sql = format!(
                "SELECT t.tag, COUNT(*) c FROM tags t JOIN sounds s ON s.id=t.sound_id JOIN libraries l ON l.id=s.lib_id
                 WHERE {w} AND t.tag NOT LIKE 'note %' GROUP BY t.tag ORDER BY c DESC LIMIT {limit}"
            );
            let mut st = db.conn.prepare_cached(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(p.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?;
            return Ok(rows.collect::<rusqlite::Result<_>>()?);
        }
        _ => anyhow::bail!("unknown facet {facet}"),
    };
    let (w, p, _) = f.sql(skip);
    let sql = format!(
        "SELECT CAST({col} AS TEXT) v, COUNT(*) c FROM sounds s JOIN libraries l ON l.id=s.lib_id
         WHERE {w} AND {col} IS NOT NULL AND {col}<>'' GROUP BY v ORDER BY c DESC LIMIT {limit}"
    );
    let mut st = db.conn.prepare_cached(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(p.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Sounds per root note (C, C#, … B) under the current filter without its key,
/// counted as the key filter itself would match them. With a mode, only
/// sounds in a key of that mode count.
pub fn roots(db: &Db, f: &Filter, minor: Option<bool>) -> Result<[i64; 12]> {
    let (w, p, _) = f.sql("key");
    let from = "FROM sounds s JOIN libraries l ON l.id=s.lib_id";
    let root = "CASE WHEN substr(s.musical_key,2,1)='#' THEN substr(s.musical_key,1,2) ELSE substr(s.musical_key,1,1) END";
    let sql = match minor {
        Some(m) => format!("SELECT {root} k, COUNT(*) {from} WHERE {w} AND s.musical_key LIKE '% {}' GROUP BY k", if m { "minor" } else { "major" }),
        None => format!(
            "SELECT k, COUNT(*) FROM (SELECT s.id i, {root} k {from} WHERE {w} AND s.musical_key<>''
             UNION SELECT s.id, substr(t.tag,6) FROM tags t JOIN sounds s ON s.id=t.sound_id JOIN libraries l ON l.id=s.lib_id
             WHERE t.tag LIKE 'note %' AND {w}) GROUP BY k"
        ),
    };
    let mut out = [0; 12];
    let mut st = db.conn.prepare_cached(&sql)?;
    let mut rows = st.query(rusqlite::params_from_iter(p.iter()))?;
    while let Some(r) = rows.next()? {
        let k: String = r.get(0)?;
        if let Some(i) = NOTES.iter().position(|n| *n == k) {
            out[i] = r.get(1)?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The number on a piano key must be what a click on it finds.
    #[test]
    fn closest_tempo_first() {
        let dir = std::env::temp_dir().join(format!("sonem-bpm-{}", std::process::id()));
        let db = Db::open(&dir.join("t.db")).unwrap();
        db.conn.execute_batch("INSERT INTO libraries(id,path,name,added) VALUES(1,'x','x',0)").unwrap();
        for (i, b) in [107.7, 108.0, 111.2, 110.1, 109.0, 113.9].iter().enumerate() {
            db.conn.execute("INSERT INTO sounds(lib_id,path,name,folder,ext,size,mtime,bpm) VALUES(1,?1,?1,'','wav',1,1,?2)", rusqlite::params![format!("p{i}"), b]).unwrap();
        }
        let got: Vec<f64> = search(&db, &Filter { bpm: Some((106.0, 114.0)), ..Default::default() }, Sort::Relevance, 10, 0).unwrap().iter().filter_map(|s| s.bpm).collect();
        assert_eq!(got, [110.1, 111.2, 109.0, 107.7, 108.0, 113.9]);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn root_counts_match_the_filter() {
        let dir = std::env::temp_dir().join(format!("sonem-roots-{}", std::process::id()));
        let db = Db::open(&dir.join("t.db")).unwrap();
        db.conn.execute_batch("INSERT INTO libraries(id,path,name,added) VALUES(1,'x','x',0)").unwrap();
        for (i, (key, tag)) in [("A minor", "note A"), ("A major", ""), ("A#", ""), ("", "note A#"), ("C# minor", "note A"), ("", "")].iter().enumerate() {
            db.conn.execute("INSERT INTO sounds(id,lib_id,path,name,folder,ext,size,mtime,musical_key,brightness,rms_db) VALUES(?1,1,?1,?1,'','wav',1,1,?2,?3,-20)", rusqlite::params![i as i64 + 1, key, i as f64 * 300.0]).unwrap();
            if !tag.is_empty() {
                db.conn.execute("INSERT INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,'audio',1)", rusqlite::params![i as i64 + 1, tag]).unwrap();
            }
        }
        for (mode, suffix) in [(None, ""), (Some(true), " minor"), (Some(false), " major")] {
            let got = roots(&db, &Filter::default(), mode).unwrap();
            for (i, n) in NOTES.iter().enumerate() {
                let f = Filter { key: Some(format!("{n}{suffix}")), ..Default::default() };
                assert_eq!(got[i], count(&db, &f).unwrap(), "{n}{suffix}");
            }
        }
        let n = |q: &str| count(&db, &Filter::parse(q)).unwrap();
        assert_eq!((n("key:A,A#"), n("key:minor"), n("key:Am,C#m"), n("bright:dark"), n("loud:-25..-15"), n("loud:loud"), n("loud:<-10")), (5, 2, 2, 2, 6, 0, 6));
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn parse() {
        let f = Filter::parse(r#"rustle -indoor type:tonal key:Gbm bpm:118..126 dur:<2 is:loop lib:"Boom Lib""#);
        assert_eq!(f.words, ["rustle"]);
        assert_eq!(f.exclude, ["indoor"]);
        assert_eq!(f.domains, ["tonal_sfx"]);
        assert_eq!(f.bpm, Some((118.0, 126.0)));
        assert_eq!(f.dur, Some((0.0, 2.0)));
        assert_eq!(f.kinds, ["loop"]);
        assert_eq!(f.libs, ["Boom Lib"]);
        assert!(f.fts().unwrap().contains("rustl"));
    }
}

/// One folder in a library's tree. `sounds` counts the whole subtree,
/// `files` only this folder; `children` are its direct subfolders.
#[derive(Debug, Clone, Serialize, Default)]
pub struct FolderNode {
    pub lib: String,
    pub name: String,
    pub path: String,
    pub sounds: i64,
    pub files: i64,
    pub children: Vec<FolderNode>,
}

impl FolderNode {
    pub fn find(&self, path: &str) -> Option<&FolderNode> {
        if self.path.eq_ignore_ascii_case(path) {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(path))
    }
}

/// Folder tree per library for the sounds matching `f` (the folder filter
/// itself is ignored so the whole tree stays navigable).
pub fn folder_tree(db: &Db, f: &Filter) -> Result<Vec<FolderNode>> {
    // Keep every library and folder visible so the tree stays navigable.
    let mut g = f.clone();
    g.libs.clear();
    g.folder = None;
    let (w, p, _) = g.sql("");
    let sql = format!(
        "SELECT l.name, s.folder, COUNT(*) FROM sounds s JOIN libraries l ON l.id=s.lib_id
         WHERE {w} GROUP BY l.id, s.folder ORDER BY l.name, s.folder"
    );
    let mut st = db.conn.prepare_cached(&sql)?;
    let rows: Vec<(String, String, i64)> = st
        .query_map(rusqlite::params_from_iter(p.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut libs: Vec<FolderNode> = vec![];
    for (lib, folder, n) in rows {
        if libs.last().map_or(true, |l| l.lib != lib) {
            libs.push(FolderNode { lib: lib.clone(), name: lib.clone(), ..Default::default() });
        }
        let root = libs.last_mut().unwrap();
        root.sounds += n;
        let mut node = root;
        let mut path = String::new();
        for seg in folder.split('/').filter(|s| !s.is_empty()) {
            path = if path.is_empty() { seg.to_string() } else { format!("{path}/{seg}") };
            let i = match node.children.iter().position(|c| c.name == seg) {
                Some(i) => i,
                None => {
                    node.children.push(FolderNode { lib: lib.clone(), name: seg.to_string(), path: path.clone(), ..Default::default() });
                    node.children.len() - 1
                }
            };
            node = &mut node.children[i];
            node.sounds += n;
        }
        node.files += n;
    }
    fn sort(n: &mut FolderNode) {
        n.children.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        n.children.iter_mut().for_each(sort);
    }
    libs.iter_mut().for_each(sort);
    Ok(libs)
}
