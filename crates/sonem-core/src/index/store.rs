//! Stage 3: writes analysis results to the catalog in small transactions.

use super::analyze::Outcome;
use crate::ANALYSIS_VERSION;
use anyhow::Result;
use rusqlite::{params, Connection};

/// Save a batch. If the batch as a whole fails, each row is retried alone, so
/// one bad row never costs its neighbours. Returns how many rows were lost.
pub fn save(conn: &mut Connection, batch: &[Outcome]) -> Result<usize> {
    let whole = (|| -> Result<()> {
        let tx = conn.transaction()?;
        for o in batch {
            write_one(&tx, o)?;
        }
        tx.commit()?;
        Ok(())
    })();
    if whole.is_ok() {
        return Ok(0);
    }
    let mut lost = 0;
    let mut last = None;
    for o in batch {
        let r = (|| -> Result<()> {
            let tx = conn.transaction()?;
            write_one(&tx, o)?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(e) = r {
            lost += 1;
            last = Some(e);
        }
    }
    // Nothing could be written: disk full or a damaged catalog, not a bad row.
    match last {
        Some(e) if lost == batch.len() && lost > 1 => Err(e.context("cannot write to the catalog")),
        _ => Ok(lost),
    }
}

fn write_one(conn: &Connection, o: &Outcome) -> Result<()> {
    match o {
        Outcome::Err { id, msg } => {
            conn.execute(
                "UPDATE sounds SET analyzed=?2, failed=?3 WHERE id=?1",
                params![id, ANALYSIS_VERSION, msg],
            )?;
        }
        Outcome::Ok { id, dec, a, l } => {
            let feats: Vec<u8> = a.features.iter().flat_map(|f| f.to_le_bytes()).collect();
            let guess = if l.key.is_empty() && ["music", "tonal_sfx"].contains(&l.domain.as_str()) && dec.duration > 4.0 { crate::db::guess_from(&feats) } else { None };
            let (key, key_conf) = guess.map_or((l.key.clone(), l.key_conf), |k| (k, crate::music::GUESS));
            let hit = conn.prepare_cached(
                "UPDATE sounds SET analyzed=?2, failed='', duration=?3, sr=?4, channels=?5, bits=?6,
                   domain=?7, category=?8, subcategory=?9, instrument=?10, kind=?11, bpm=?12, bpm_conf=?13,
                   musical_key=?14, key_conf=?15, note=?16, pitch_hz=?17, pitch_conf=?18, tonal=?19, loopable=?20,
                   peak_db=?21, rms_db=?22, crest_db=?23, brightness=?24, noisiness=?25, onset_rate=?26,
                   attack_ms=?27, low_ratio=?28, high_ratio=?29, description=?30, features=?31, peaks=?32
                 WHERE id=?1",
            )?
            .execute(
                params![
                    id,
                    ANALYSIS_VERSION,
                    dec.duration,
                    dec.sr,
                    dec.channels,
                    dec.bits,
                    l.domain,
                    l.category,
                    l.subcategory,
                    l.instrument,
                    l.kind,
                    l.bpm,
                    l.bpm_conf,
                    key,
                    key_conf,
                    // A note only means something for pitched material.
                    if a.pitch_conf > 0.35 && a.tonal > 0.4 { a.note.as_str() } else { "" },
                    a.pitch_hz,
                    a.pitch_conf,
                    a.tonal,
                    a.loopable,
                    a.peak_db,
                    a.rms_db,
                    a.crest_db,
                    a.brightness,
                    a.noisiness,
                    a.onset_rate,
                    a.attack_ms,
                    a.low_ratio,
                    a.high_ratio,
                    dec.meta,
                    feats,
                    dec.peaks
                ],
            )?;
            if hit == 0 {
                return Ok(()); // the library was removed while this file was analysed
            }
            conn.execute("DELETE FROM tags WHERE sound_id=?1 AND source NOT IN ('user','ai')", [id])?;
            let mut st = conn.prepare_cached("INSERT OR IGNORE INTO tags(sound_id,tag,source,conf) VALUES(?1,?2,?3,?4)")?;
            for (t, s, c) in &l.tags {
                st.execute(params![id, t, s, c])?;
            }
            if a.pitch_conf > 0.35 && a.tonal > 0.4 && !a.note.is_empty() {
                // "note:F#" style tag lets the graph link all sounds on a pitch class.
                let pc: String = a.note.chars().take_while(|c| !c.is_ascii_digit() && *c != '-').collect();
                st.execute(params![id, format!("note {pc}"), "audio", a.pitch_conf])?;
            }
            drop(st);
            conn.execute(
                "UPDATE sounds SET tags_text=(SELECT COALESCE(group_concat(tag,', '),'') FROM
                   (SELECT tag FROM tags WHERE sound_id=?1 ORDER BY conf DESC, tag)) WHERE id=?1",
                [id],
            )?;
        }
    }
    Ok(())
}

