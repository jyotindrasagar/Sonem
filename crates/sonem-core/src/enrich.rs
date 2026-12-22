//! One-time enrichment with a local AI app. The model sees names,
//! folders and the measured audio facts, and writes a short description,
//! tags and a category. Results are stored in the catalog; nothing here is
//! needed afterwards for search, so the model only runs during indexing.

use crate::db::Db;
use crate::taxonomy::canon_tag;
use crate::ai::{Link, BATCH};
use anyhow::Result;
use rusqlite::params;
use std::sync::atomic::Ordering::Relaxed;

use crate::index::Progress;

const CATEGORIES: &str = "AMBIENCE, ANIMALS, BIRDS, CREATURES, CROWDS, DESIGNED, DESTRUCTION, DOORS, ELECTRICITY, EXPLOSIONS, FIGHT, FIRE, FOLEY, CLOTH, FOOTSTEPS, GLASS, GUNS, IMPACTS, MACHINES, MAGIC, METAL, MOVEMENT, PAPER, RAIN, ROCKS, SCIFI, SWOOSHES, USER INTERFACE, VEHICLES, VOICES, WATER, WEATHER, WOOD, DRUMS, PERCUSSION, BASS, SYNTH, KEYS, GUITAR, STRINGS, BRASS, WOODWIND, VOCALS, BELLS, MUSIC";

struct Item {
    id: i64,
    line: String,
}

fn pending(db: &Db, limit: usize) -> Result<Vec<Item>> {
    let mut st = db.conn.prepare(
        "SELECT s.id, s.name, s.folder, l.name, s.duration, s.domain, s.category, s.instrument, s.kind,
                s.bpm, s.musical_key, s.note, s.tonal, s.brightness, s.onset_rate, s.tags_text, s.description,
                s.rms_db, s.attack_ms, s.low_ratio, s.high_ratio, s.peaks
         FROM sounds s JOIN libraries l ON l.id=s.lib_id
         WHERE s.enriched=0 AND s.analyzed>0 AND s.failed='' ORDER BY s.lib_id, s.folder, s.name LIMIT ?1",
    )?;
    let rows = st.query_map([limit as i64], |r| {
        let f = |i: usize| r.get::<_, Option<f64>>(i).map(|v| v.map(|x| format!("{x:.1}")).unwrap_or_default());
        let line = format!(
            "id={} file=\"{}\" folder=\"{}/{}\" dur={}s guess={}/{}/{} kind={} bpm={} key={} note={} tonal={} brightness_hz={} onsets_per_s={} loudness_db={} attack_ms={} low={} high={} shape={} tags=[{}] meta=\"{}\"",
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
            f(17)?,
            f(18)?,
            f(19)?,
            f(20)?,
            shape(&r.get::<_, Option<Vec<u8>>>(21)?.unwrap_or_default()),
            r.get::<_, String>(15)?,
            r.get::<_, String>(16)?.chars().take(160).collect::<String>(),
        );
        Ok(Item { id: r.get(0)?, line })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// How the level moves from start to end: ten digits, 9 the loudest moment.
fn shape(peaks: &[u8]) -> String {
    let max = peaks.iter().copied().max().unwrap_or(0) as usize;
    if max == 0 || peaks.len() < 10 {
        return String::new();
    }
    (0..10).map(|i| {
        let part = &peaks[i * peaks.len() / 10..(i + 1) * peaks.len() / 10];
        let top = part.iter().copied().max().unwrap_or(0) as usize;
        char::from(b'0' + ((top * 9 + max / 2) / max) as u8)
    }).collect()
}

fn prompt(items: &[Item]) -> String {
    format!(
        "You label sound-effect and music library files for a film sound editor.\n\
         For each file below, using its name, folder path and measured audio facts, return JSON:\n\
         {{\"items\":[{{\"id\":<id>,\"description\":\"<20 to 35 words: what it is and what makes it; its character (bright or dark, soft or hard, clean or noisy); how it moves from start to end; what scene or edit it suits>\",\
         \"category\":\"<one of: {CATEGORIES}>\",\"tags\":[\"<3-8 lowercase single or two-word tags: source, material, action, mood, use>\"]}}]}}\n\
         \"shape\" is the level from start to end, 0 silent to 9 loudest: 9310000000 is a hit that dies away, 0123456789 a riser. \
         low and high are the shares of bass and treble. Say these things in plain words, never as numbers or field names.\n\
         Do not invent facts the name, folder and measurements do not support. Keep the given ids.\n\nFiles:\n{}",
        items.iter().map(|i| i.line.as_str()).collect::<Vec<_>>().join("\n")
    )
}

/// Describe every analysed, not yet described sound. Resumable. `gentle` rests
/// as long as it worked after each batch, which halves the load on the PC.
pub fn run(db: &Db, ai: &Link, model: &str, max: usize, gentle: bool, prog: &Progress, log: impl Fn(String)) -> Result<usize> {
    let total: i64 = db.conn.query_row("SELECT COUNT(*) FROM sounds WHERE enriched=0 AND analyzed>0 AND failed=''", [], |r| r.get(0))?;
    prog.set_stage(&format!("Describing with {model}"), (total as u64).min(max as u64));
    let mut done = 0usize;
    let (mut failed, mut misses) = (Vec::<i64>::new(), 0);
    while done < max && !prog.stopped() {
        let items = pending(db, BATCH.min(max - done))?;
        if items.is_empty() {
            break;
        }
        let began = std::time::Instant::now();
        let answer = ai.ask(model, &prompt(&items)).and_then(|v| {
            let arr = v["items"].as_array().or_else(|| v.as_array()).cloned().unwrap_or_default();
            // Some models write the ids as text.
            let arr: Vec<(i64, serde_json::Value)> = arr.into_iter().filter_map(|o| Some((o["id"].as_i64().or_else(|| o["id"].as_str()?.trim().parse().ok())?, o))).collect();
            if items.iter().any(|i| arr.iter().any(|a| a.0 == i.id)) { Ok(arr) } else { Err(anyhow::anyhow!("the model did not describe the sounds it was given")) }
        });
        let arr = match answer {
            Ok(a) => {
                failed.clear();
                a
            }
            Err(e) => {
                log(format!("AI: {e:#}"));
                // Set these aside so that one bad batch cannot stall the rest, but when
                // it keeps failing the app or model is the problem: put them back and stop.
                failed.extend(items.iter().map(|i| i.id));
                let gone = !matches!(ai.state(), crate::ai::State::Running(_));
                misses = if failed.len() == items.len() { 1 } else { misses + 1 };
                let mark = if gone || misses >= 3 { 0 } else { 2 };
                for id in &failed {
                    db.conn.execute("UPDATE sounds SET enriched=?2 WHERE id=?1", [*id, mark])?;
                }
                if gone {
                    anyhow::bail!("the AI app stopped answering. Start it again to continue");
                }
                if mark == 0 {
                    anyhow::bail!("{model} does not work for this: {e:#}. Try another model");
                }
                done += items.len();
                continue;
            }
        };
        let tx = db.conn.unchecked_transaction()?;
        for it in &items {
            let found = arr.iter().find(|o| o.0 == it.id).map(|o| &o.1);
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
        let rest = began + began.elapsed() * 2;
        while gentle && done < max && !prog.stopped() && std::time::Instant::now() < rest {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    ai.unload(model);
    Ok(done)
}
