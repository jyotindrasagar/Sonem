//! One-time enrichment with a local LLM (Ollama). The model sees names,
//! folders and the measured audio facts, and writes a short description,
//! tags and a category. Results are stored in the catalog; nothing here is
//! needed afterwards for search, so the model only runs during indexing.

use crate::db::Db;
use crate::taxonomy::canon_tag;
use anyhow::{Context, Result};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use crate::index::Progress;

pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";
const BATCH: usize = 12;

const CATEGORIES: &str = "AMBIENCE, ANIMALS, BIRDS, CREATURES, CROWDS, DESIGNED, DESTRUCTION, DOORS, ELECTRICITY, EXPLOSIONS, FIGHT, FIRE, FOLEY, CLOTH, FOOTSTEPS, GLASS, GUNS, IMPACTS, MACHINES, MAGIC, METAL, MOVEMENT, PAPER, RAIN, ROCKS, SCIFI, SWOOSHES, USER INTERFACE, VEHICLES, VOICES, WATER, WEATHER, WOOD, DRUMS, PERCUSSION, BASS, SYNTH, KEYS, GUITAR, STRINGS, BRASS, WOODWIND, VOCALS, BELLS, MUSIC";

pub fn models(url: &str) -> Result<Vec<String>> {
    let v: Value = ureq::get(&format!("{url}/api/tags")).timeout(Duration::from_secs(5)).call()?.into_json()?;
    Ok(v["models"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str().map(String::from)).collect()).unwrap_or_default())
}

struct Item {
    id: i64,
    line: String,
}

fn pending(db: &Db, limit: usize) -> Result<Vec<Item>> {
    let mut st = db.conn.prepare(
        "SELECT s.id, s.name, s.folder, l.name, s.duration, s.domain, s.category, s.instrument, s.kind,
                s.bpm, s.musical_key, s.note, s.tonal, s.brightness, s.onset_rate, s.tags_text, s.description
         FROM sounds s JOIN libraries l ON l.id=s.lib_id
         WHERE s.enriched=0 AND s.analyzed>0 AND s.failed='' ORDER BY s.lib_id, s.folder, s.name LIMIT ?1",
    )?;
    let rows = st.query_map([limit as i64], |r| {
        let f = |i: usize| r.get::<_, Option<f64>>(i).map(|v| v.map(|x| format!("{x:.1}")).unwrap_or_default());
        let line = format!(
            "id={} file=\"{}\" folder=\"{}/{}\" dur={}s guess={}/{}/{} kind={} bpm={} key={} note={} tonal={} brightness_hz={} onsets_per_s={} tags=[{}] meta=\"{}\"",
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(2)?,
            f(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            f(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, String>(11)?,
            f(12)?,
            f(13)?,
            f(14)?,
            r.get::<_, String>(15)?,
            r.get::<_, String>(16)?.chars().take(160).collect::<String>(),
        );
        Ok(Item { id: r.get(0)?, line })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn prompt(items: &[Item]) -> String {
    format!(
        "You label sound-effect and music library files for a film sound editor.\n\
         For each file below, using its name, folder path and measured audio facts, return JSON:\n\
         {{\"items\":[{{\"id\":<id>,\"description\":\"<max 18 words: what it sounds like, source, action, perspective>\",\
         \"category\":\"<one of: {CATEGORIES}>\",\"tags\":[\"<3-8 lowercase single or two-word tags: source, material, action, mood, use>\"]}}]}}\n\
         Do not invent facts the name, folder and measurements do not support. Keep the given ids.\n\nFiles:\n{}",
        items.iter().map(|i| i.line.as_str()).collect::<Vec<_>>().join("\n")
    )
}

fn call(url: &str, model: &str, p: &str) -> Result<Value> {
    let body = json!({
        "model": model,
        "prompt": p,
        "format": "json",
        "stream": false,
        "think": false,
        "options": {"temperature": 0.2, "num_ctx": 8192}
    });
    let v: Value = ureq::post(&format!("{url}/api/generate"))
        .timeout(Duration::from_secs(600))
        .send_json(body)
        .context("Ollama request failed; is Ollama running?")?
        .into_json()?;
    let text = v["response"].as_str().unwrap_or("{}");
    let parsed: Value = serde_json::from_str(text).or_else(|_| {
        // Some models wrap JSON in prose; take the outermost object.
        let a = text.find('{').unwrap_or(0);
        let b = text.rfind('}').map(|b| b + 1).unwrap_or(text.len());
        serde_json::from_str(&text[a..b])
    })?;
    Ok(parsed)
}

/// Describe every analysed, not yet described sound. Resumable.
pub fn run(db: &Db, url: &str, model: &str, max: usize, prog: &Progress, log: impl Fn(String)) -> Result<usize> {
    let total: i64 = db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE enriched=0 AND analyzed>0 AND failed=''", [], |r| r.get(0))?;
    prog.set_stage(&format!("Describing with {model}"), (total as u64).min(max as u64));
    let mut done = 0usize;
    while done < max && !prog.stopped() {
        let items = pending(db, BATCH.min(max - done))?;
        if items.is_empty() {
            break;
        }
        let result = call(url, model, &prompt(&items));
        let parsed = match result {
            Ok(v) => v,
            Err(e) => {
                log(format!("batch failed: {e:#}"));
                // Ollama itself is gone: leave the rest for a later run.
                if models(url).is_err() {
                    anyhow::bail!("Ollama stopped answering; run it again to continue");
                }
                // Mark as attempted so a bad batch cannot stall the queue.
                for it in &items {
                    db.conn.execute("UPDATE sounds SET enriched=2 WHERE id=?1", [it.id])?;
                }
                done += items.len();
                continue;
            }
        };
        let arr = parsed["items"].as_array().cloned().or_else(|| parsed.as_array().cloned()).unwrap_or_default();
        let tx = db.conn.unchecked_transaction()?;
        for it in &items {
            let found = arr.iter().find(|o| o["id"].as_i64() == Some(it.id));
            if let Some(o) = found {
                let desc = o["description"].as_str().unwrap_or("").trim().to_string();
                tx.execute("UPDATE sounds SET ai_desc=?2, enriched=1 WHERE id=?1", params![it.id, desc])?;
                if let Some(c) = o["category"].as_str() {
                    let c = c.trim().to_uppercase();
                    // The model fills the category only where names gave none.
                    if CATEGORIES.split(", ").any(|x| x == c) {
                        tx.execute("UPDATE sounds SET category=?2 WHERE id=?1 AND category=''", params![it.id, c])?;
                    }
                }
                for t in o["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).take(10) {
                    let t = canon_tag(t);
                    if t.len() >= 2 && t.len() <= 32 {
                        tx.execute(
                            "INSERT OR IGNORE INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,'ai',0.6)",
                            params![it.id, t],
                        )?;
                    }
                }
                tx.execute(
                    "UPDATE sounds SET tags_text=(SELECT COALESCE(group_concat(tag,', '),'') FROM
                       (SELECT tag FROM tags WHERE sound_id=?1 ORDER BY conf DESC, tag)) WHERE id=?1",
                    [it.id],
                )?;
            } else {
                tx.execute("UPDATE sounds SET enriched=2 WHERE id=?1", [it.id])?;
            }
            prog.done.fetch_add(1, Relaxed);
        }
        tx.commit()?;
        done += items.len();
    }
    Ok(done)
}
