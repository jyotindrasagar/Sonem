//! The AI's view of the catalog: a graph of sounds linked to hub nodes
//! (domain, category, instrument, tag, key/note, library, folder, variation
//! group) and to acoustically similar sounds. Output is compact plain text
//! so an agent can walk it with a few cheap CLI calls instead of an MCP
//! round-trip per item.

use crate::db::{Db, Sound};
use crate::query::{self, Filter, Sort};
use crate::similar::{Aspects, Index};
use anyhow::{bail, Result};
use rusqlite::{params, OptionalExtension};
use std::fmt::Write;

fn fmt_dur(d: Option<f64>) -> String {
    match d {
        Some(d) if d >= 60.0 => format!("{}m{:02}s", (d / 60.0) as u32, (d % 60.0) as u32),
        Some(d) => format!("{d:.1}s"),
        None => "?".into(),
    }
}

/// One line per sound. Fields stay in a fixed order so the agent learns them once:
/// #id name.ext | domain/CATEGORY/instrument kind | duration | key | note | bpm | tags | lib:folder
pub fn row(s: &Sound) -> String {
    let mut out = format!("#{} {}.{} | {}", s.id, s.name, s.ext, if s.domain.is_empty() { "?" } else { &s.domain });
    if !s.category.is_empty() {
        let _ = write!(out, "/{}", s.category);
    }
    if !s.instrument.is_empty() {
        let _ = write!(out, "/{}", s.instrument);
    }
    if !s.kind.is_empty() {
        let _ = write!(out, " {}", s.kind);
    }
    let _ = write!(out, " | {}", fmt_dur(s.duration));
    if !s.musical_key.is_empty() {
        let _ = write!(out, " | key {}{}", s.musical_key, if s.key_guess { "?" } else { "" });
    }
    if !s.note.is_empty() {
        let _ = write!(out, " | note {}", s.note);
    }
    if let Some(b) = s.bpm {
        let _ = write!(out, " | {b:.0}bpm");
    }
    let tags: Vec<&str> = s
        .tags
        .split(", ")
        .filter(|t| !t.is_empty() && !t.starts_with("note "))
        .take(10)
        .collect();
    if !tags.is_empty() {
        let _ = write!(out, " | {}", tags.join(","));
    }
    let _ = write!(out, " | {}:{}", s.lib, s.folder);
    out
}

pub fn rows(list: &[Sound]) -> String {
    list.iter().map(row).collect::<Vec<_>>().join("\n")
}

fn pairs(db: &Db, sql: &str, p: impl rusqlite::Params) -> Result<Vec<(String, i64)>> {
    let mut st = db.conn.prepare_cached(sql)?;
    let v = st.query_map(p, |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(v.collect::<rusqlite::Result<_>>()?)
}

fn join_pairs(v: &[(String, i64)]) -> String {
    v.iter().map(|(k, c)| format!("{k}({c})")).collect::<Vec<_>>().join(" ")
}

/// Top-level map: what exists and how to reach it.
pub fn map(db: &Db) -> Result<String> {
    let mut o = String::new();
    let (n, a, e) = db.counts()?;
    let _ = writeln!(o, "SONEM MAP  sounds={n} analysed={a} ai_described={e}");
    let _ = writeln!(o, "\n[libraries] lib:<name>");
    for l in db.libraries()? {
        let _ = writeln!(o, "  {} id={} sounds={} analysed={} path={}", l.name, l.id, l.sounds, l.analyzed, l.path);
    }
    let _ = writeln!(o, "\n[domains] type:<domain>");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT domain, COUNT(*) c FROM sounds WHERE domain<>'' GROUP BY domain ORDER BY c DESC", [])?));
    let _ = writeln!(o, "\n[categories by domain] cat:<CATEGORY>");
    let doms = pairs(db, "SELECT domain, COUNT(*) c FROM sounds WHERE domain<>'' GROUP BY domain ORDER BY c DESC", [])?;
    for (d, _) in doms {
        let cats = pairs(
            db,
            "SELECT category, COUNT(*) c FROM sounds WHERE domain=?1 AND category<>'' GROUP BY category ORDER BY c DESC LIMIT 40",
            [&d],
        )?;
        if !cats.is_empty() {
            let _ = writeln!(o, "  {d}: {}", join_pairs(&cats));
        }
    }
    let _ = writeln!(o, "\n[instruments] inst:<name>");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT instrument, COUNT(*) c FROM sounds WHERE instrument<>'' GROUP BY instrument ORDER BY c DESC LIMIT 40", [])?));
    let _ = writeln!(o, "\n[kinds] is:<kind>");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT kind, COUNT(*) c FROM sounds WHERE kind<>'' GROUP BY kind ORDER BY c DESC", [])?));
    let _ = writeln!(o, "\n[keys] key:<root>[m]");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT musical_key, COUNT(*) c FROM sounds WHERE musical_key<>'' GROUP BY musical_key ORDER BY c DESC LIMIT 24", [])?));
    let _ = writeln!(o, "\n[pitched notes] note:<pc>  (tonal sfx and one-shots)");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT substr(tag,6), COUNT(*) c FROM tags WHERE tag LIKE 'note %' GROUP BY tag ORDER BY c DESC", [])?));
    let _ = writeln!(o, "\n[tempo] bpm:<a>..<b>");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT CAST(CAST(bpm/10 AS INTEGER)*10 AS TEXT)||'s', COUNT(*) c FROM sounds WHERE bpm IS NOT NULL GROUP BY 1 ORDER BY 1", [])?));
    let _ = writeln!(o, "\n[top tags] tag:<tag>");
    let _ = writeln!(o, "  {}", join_pairs(&pairs(db, "SELECT tag, COUNT(*) c FROM tags WHERE tag NOT LIKE 'note %' GROUP BY tag ORDER BY c DESC LIMIT 120", [])?));
    Ok(o)
}

/// A node: a sound (`123`) or a hub (`tag:rustle`, `cat:FOOTSTEPS`,
/// `inst:hi-hat`, `key:F#`, `note:F#`, `type:tonal_sfx`, `lib:Name`, `folder:Foley/Cloth`).
pub fn node(db: &Db, spec: &str, similar_k: usize) -> Result<String> {
    if let Ok(id) = spec.trim_start_matches('#').parse::<i64>() {
        return sound_node(db, id, similar_k);
    }
    let Some((kind, _)) = spec.split_once(':') else { bail!("node spec must be an id or kind:value (tag:, cat:, inst:, key:, note:, type:, lib:, folder:)") };
    let f = Filter::parse(spec);
    let total = query::count(db, &f)?;
    let mut o = format!("HUB {spec}  sounds={total}\n");
    for (facet, label) in [("domain", "type"), ("category", "cat"), ("instrument", "inst"), ("kind", "is"), ("key", "key"), ("lib", "lib")] {
        if facet == kind {
            continue;
        }
        let v = query::facet(db, &f, facet, 12)?;
        if !v.is_empty() {
            let _ = writeln!(o, "  {label}: {}", join_pairs(&v));
        }
    }
    let tags = query::facet(db, &f, "tag", 30)?;
    let _ = writeln!(o, "  related tags: {}", join_pairs(&tags));
    let folders = query::facet(db, &f, "folder", 12)?;
    let _ = writeln!(o, "  folders: {}", join_pairs(&folders));
    let _ = writeln!(o, "  sample:");
    for s in query::search(db, &f, Sort::Relevance, 15, 0)? {
        let _ = writeln!(o, "    {}", row(&s));
    }
    Ok(o)
}

fn sound_node(db: &Db, id: i64, similar_k: usize) -> Result<String> {
    let Some(s) = db.sound(id)? else { bail!("no sound #{id}") };
    let mut o = format!("SOUND {}\n  path: {}\n", row(&s), s.path);
    let detail: Option<(Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<i64>, String, Option<f64>, Option<f64>)> = db
        .conn
        .query_row(
            "SELECT pitch_hz, pitch_conf, key_conf, bpm_conf, rms_db, peak_db, brightness, onset_rate, bits, failed, loopable, attack_ms FROM sounds WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?, r.get(11)?)),
        )
        .optional()?;
    if let Some((hz, pc, kc, bc, rms, peak, bright, onsets, bits, failed, looping, attack)) = detail {
        let f = |v: Option<f64>, d: usize| v.map(|x| format!("{x:.d$}")).unwrap_or_else(|| "-".into());
        let _ = writeln!(
            o,
            "  audio: {}Hz {}ch {}bit | pitch {}Hz conf {} | key conf {} | bpm conf {} | rms {}dB peak {}dB | brightness {}Hz | onsets/s {} | attack {}ms | loopable {} | tonal {}",
            s.sr.unwrap_or(0), s.channels.unwrap_or(0), bits.unwrap_or(0), f(hz, 1), f(pc, 2), f(kc, 2), f(bc, 2), f(rms, 1), f(peak, 1), f(bright, 0), f(onsets, 2), f(attack, 0), f(looping, 2), f(s.tonal, 2)
        );
        if !failed.is_empty() {
            let _ = writeln!(o, "  unreadable: {failed}");
        }
    }
    if !s.desc.is_empty() {
        let _ = writeln!(o, "  description: {}", s.desc);
    }
    let tags = db.tags_of(id)?;
    let _ = writeln!(
        o,
        "  tags: {}",
        tags.iter().map(|(t, src, c)| format!("{t}[{src} {c:.1}]")).collect::<Vec<_>>().join(" ")
    );
    let _ = writeln!(
        o,
        "  links: type:{} cat:{} inst:{} key:{} lib:\"{}\" folder:\"{}\"",
        s.domain, s.category.replace(' ', "_"), s.instrument, s.musical_key.split(' ').next().unwrap_or(""), s.lib, s.folder
    );
    let grp: String = db.conn.query_row("SELECT grp FROM sounds WHERE id=?1", [id], |r| r.get(0))?;
    let mut st = db.conn.prepare_cached("SELECT id, name FROM sounds WHERE grp=?1 AND id<>?2 ORDER BY name LIMIT 24")?;
    let vars: Vec<(i64, String)> = st.query_map(params![grp, id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    if !vars.is_empty() {
        let _ = writeln!(o, "  variations({}): {}", vars.len(), vars.iter().map(|(i, n)| format!("#{i} {n}")).collect::<Vec<_>>().join(", "));
    }
    let siblings: i64 = db.conn.query_row(
        "SELECT COUNT(*) FROM sounds WHERE folder=(SELECT folder FROM sounds WHERE id=?1) AND lib_id=(SELECT lib_id FROM sounds WHERE id=?1)",
        [id],
        |r| r.get(0),
    )?;
    let _ = writeln!(o, "  same folder: {siblings} sounds");
    if similar_k > 0 {
        let sims = cached_similar(db, id, similar_k)?;
        if !sims.is_empty() {
            let _ = writeln!(o, "  similar:");
            for (sid, score) in sims {
                if let Some(x) = db.sound(sid)? {
                    let _ = writeln!(o, "    {:.2} {}", score, row(&x));
                }
            }
        }
    }
    Ok(o)
}

/// Similar-sound edges are computed on first request and cached.
pub fn cached_similar(db: &Db, id: i64, k: usize) -> Result<Vec<(i64, f32)>> {
    db.conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS neighbors(sound_id INTEGER, other_id INTEGER, score REAL, PRIMARY KEY(sound_id, other_id)) WITHOUT ROWID",
    )?;
    let mut st = db.conn.prepare_cached("SELECT other_id, score FROM neighbors WHERE sound_id=?1 ORDER BY score DESC LIMIT ?2")?;
    let cached: Vec<(i64, f32)> = st.query_map(params![id, k as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    if cached.len() >= k {
        return Ok(cached);
    }
    let idx = Index::load(db)?;
    let res = match idx.similar(id, k.max(12), Aspects::default(), false) {
        Ok(r) => r,
        Err(_) => return Ok(vec![]),
    };
    let mut ins = db.conn.prepare_cached("INSERT OR REPLACE INTO neighbors VALUES(?1,?2,?3)")?;
    for (o, s) in &res {
        ins.execute(params![id, o, s])?;
    }
    Ok(res.into_iter().take(k).collect())
}

/// Write plain index files any AI can read without Sonem running:
///   MAP.md          overview with counts (same as `sonem map`)
///   sounds.tsv      one line per sound, all fields, greppable
///   hubs/*.md       one note per category / instrument / key / note / tag,
///                   listing its sounds and [[linking]] related hubs
pub fn export(db: &Db, dir: &std::path::Path, hub_rows: usize) -> Result<usize> {
    use std::io::Write as _;
    let hubs = dir.join("hubs");
    std::fs::create_dir_all(&hubs)?;
    let mut map_text = map(db)?;
    map_text.push_str(&format!("\nFiles: sounds.tsv (all sounds, tab-separated), hubs/<kind>-<value>.md (linked notes).\n{}\n", crate::graph::GUIDE_SHORT));
    std::fs::write(dir.join("MAP.md"), map_text)?;

    let mut tsv = std::io::BufWriter::new(std::fs::File::create(dir.join("sounds.tsv"))?);
    writeln!(tsv, "id\tpath\tname\tlibrary\tfolder\tdomain\tcategory\tinstrument\tkind\tduration_s\tkey\tnote\tbpm\ttonal\ttags\tdescription")?;
    let mut st = db.conn.prepare(&format!("SELECT {} FROM sounds s JOIN libraries l ON l.id=s.lib_id ORDER BY s.id", crate::db::SOUND_COLS))?;
    let mut n = 0;
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    for s in st.query_map([], crate::db::sound_from_row)? {
        let s = s?;
        writeln!(
            tsv,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            s.id, clean(&s.path), clean(&s.name), clean(&s.lib), clean(&s.folder), s.domain, s.category, s.instrument, s.kind,
            s.duration.map(|d| format!("{d:.2}")).unwrap_or_default(), s.musical_key, s.note,
            s.bpm.map(|b| format!("{b:.1}")).unwrap_or_default(), s.tonal.map(|t| format!("{t:.2}")).unwrap_or_default(),
            clean(&s.tags), clean(&s.desc)
        )?;
        n += 1;
    }
    tsv.flush()?;

    // Hub notes.
    let slug = |s: &str| s.to_lowercase().replace(|c: char| !c.is_alphanumeric() && c != '#', "-");
    let mut specs: Vec<(String, String)> = vec![]; // (file stem, query)
    for (v, _) in pairs(db, "SELECT category, COUNT(*) FROM sounds WHERE category<>'' GROUP BY 1", [])? {
        specs.push((format!("cat-{}", slug(&v)), format!("cat:\"{v}\"")));
    }
    for (v, _) in pairs(db, "SELECT instrument, COUNT(*) FROM sounds WHERE instrument<>'' GROUP BY 1", [])? {
        specs.push((format!("inst-{}", slug(&v)), format!("inst:\"{v}\"")));
    }
    for (v, _) in pairs(db, "SELECT domain, COUNT(*) FROM sounds WHERE domain<>'' GROUP BY 1", [])? {
        specs.push((format!("type-{}", slug(&v)), format!("type:{v}")));
    }
    for (v, _) in pairs(db, "SELECT musical_key, COUNT(*) FROM sounds WHERE musical_key<>'' GROUP BY 1", [])? {
        let k = v.replace(" minor", "m").replace(" major", "");
        specs.push((format!("key-{}", slug(&v)), format!("key:{k}")));
    }
    for (v, _) in pairs(db, "SELECT substr(tag,6), COUNT(*) FROM tags WHERE tag LIKE 'note %' GROUP BY 1", [])? {
        specs.push((format!("note-{}", slug(&v)), format!("note:{v}")));
    }
    for (v, _) in pairs(db, "SELECT tag, COUNT(*) c FROM tags WHERE tag NOT LIKE 'note %' GROUP BY 1 HAVING c>=3 ORDER BY c DESC LIMIT 400", [])? {
        specs.push((format!("tag-{}", slug(&v)), format!("tag:\"{v}\"")));
    }
    let link = |facet: &str, v: &str| -> String {
        let stem = match facet {
            "domain" => format!("type-{}", slug(v)),
            "category" => format!("cat-{}", slug(v)),
            "instrument" => format!("inst-{}", slug(v)),
            "key" => format!("key-{}", slug(v)),
            _ => format!("tag-{}", slug(v)),
        };
        format!("[[{stem}]]")
    };
    for (stem, q) in &specs {
        let f = Filter::parse(q);
        let total = query::count(db, &f)?;
        let mut o = format!("# {q}\nsounds: {total}\n\n## related\n");
        let own = match stem.split('-').next().unwrap_or("") {
            "cat" => "category",
            "inst" => "instrument",
            "type" => "domain",
            "key" => "key",
            _ => "",
        };
        for facet in ["domain", "category", "instrument", "key", "tag"] {
            if facet == own {
                continue;
            }
            let v = query::facet(db, &f, facet, if facet == "tag" { 20 } else { 10 })?;
            let links: Vec<String> = v.iter().map(|(k, c)| format!("{} ({c})", link(facet, k))).collect();
            if !links.is_empty() {
                let _ = writeln!(o, "- {facet}: {}", links.join(", "));
            }
        }
        let _ = writeln!(o, "\n## sounds (first {hub_rows}; full list: grep sounds.tsv or `sonem find {q}`)");
        for s in query::search(db, &f, Sort::Name, hub_rows, 0)? {
            let _ = writeln!(o, "- {}", row(&s));
        }
        std::fs::write(hubs.join(format!("{stem}.md")), o)?;
    }
    Ok(n)
}

pub const GUIDE_SHORT: &str = "Query syntax: words (synonym-aware) + filters type: cat: inst: tag: key: note: bpm:a..b dur:<n is:loop|oneshot|tonal|noisy|fav lib: folder: -exclude";
