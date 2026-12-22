//! Turns path words, embedded metadata and audio analysis into tags,
//! domain, category, instrument, kind, tempo and key.

use crate::analyze::{fold_bpm, snap_bpm_to_length, Analysis};
use crate::music::{self, key_label};
use crate::taxonomy::{lookup, tokenize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Labels {
    pub domain: String,
    pub category: String,
    pub subcategory: String,
    pub instrument: String,
    pub kind: String,
    pub bpm: Option<f64>,
    pub bpm_conf: f64,
    pub key: String,
    pub key_conf: f64,
    pub tags: Vec<(String, String, f64)>,
}

struct Votes {
    tags: HashMap<String, (&'static str, f64)>,
    cats: HashMap<String, f64>,
    domains: HashMap<String, f64>,
    inst: HashMap<String, f64>,
    flags: HashMap<String, f64>,
}

impl Votes {
    fn tag(&mut self, t: &str, src: &'static str, conf: f64) {
        let e = self.tags.entry(t.to_string()).or_insert((src, 0.0));
        if conf > e.1 {
            *e = (src, conf);
        }
    }
}

/// `folder` is relative to the library root. Words nearer the file weigh more.
pub fn classify(lib_name: &str, folder: &str, name: &str, meta: &str, duration: f64, a: Option<&Analysis>) -> Labels {
    let mut v = Votes {
        tags: HashMap::new(),
        cats: HashMap::new(),
        domains: HashMap::new(),
        inst: HashMap::new(),
        flags: HashMap::new(),
    };
    // (text, weight, source)
    let mut sources: Vec<(String, f64, &'static str)> = vec![(name.to_string(), 1.0, "name")];
    let segs: Vec<&str> = folder.split('/').filter(|s| !s.is_empty()).collect();
    for (i, seg) in segs.iter().rev().enumerate() {
        sources.push((seg.to_string(), (0.8 - 0.12 * i as f64).max(0.35), "path"));
    }
    // A library called "Music & Sfx" says nothing about any one file in it.
    let doms: std::collections::HashSet<_> = tokenize(lib_name).iter().filter_map(|t| lookup(t)).filter_map(|e| e.domain.as_deref()).collect();
    if doms.len() < 2 {
        sources.push((lib_name.to_string(), 0.3, "path"));
    }
    if !meta.is_empty() {
        sources.push((meta.to_string(), 0.7, "meta"));
    }
    for (text, w, src) in &sources {
        for tok in tokenize(text) {
            if let Some(e) = lookup(&tok) {
                v.tag(&e.tag, src, *w);
                if let Some(c) = &e.category {
                    *v.cats.entry(c.clone()).or_default() += w;
                }
                if let Some(d) = &e.domain {
                    *v.domains.entry(d.clone()).or_default() += w;
                }
                for f in &e.flags {
                    if f == "inst" {
                        *v.inst.entry(e.tag.clone()).or_default() += w;
                    } else {
                        *v.flags.entry(f.clone()).or_default() += w;
                    }
                }
            }
        }
    }

    // ---- musical hints in names beat detection --------------------------------
    let mut l = Labels::default();
    let mut hint_bpm = None;
    let mut hint_key = None;
    for (text, _, _) in &sources {
        let h = music::name_hints(text);
        hint_bpm = hint_bpm.or(h.bpm);
        hint_key = hint_key.or(h.key);
    }

    // ---- audio evidence ---------------------------------------------------------------
    if let Some(a) = a {
        let tonal = a.tonal;
        if a.silent {
            v.tag("silent", "audio", 1.0);
        }
        if tonal > 0.6 {
            v.tag("tonal", "audio", tonal);
        } else if tonal < 0.25 {
            v.tag("noisy", "audio", 1.0 - tonal);
        }
        if a.brightness > 4500.0 {
            v.tag("bright", "audio", 0.6);
        } else if a.brightness > 0.0 && a.brightness < 700.0 {
            v.tag("dark", "audio", 0.6);
        }
        if a.low_ratio > 0.45 {
            v.tag("low-end", "audio", a.low_ratio.min(1.0));
        }
        if a.high_ratio > 0.35 {
            v.tag("airy", "audio", 0.5);
        }
        if a.attack_ms < 15.0 && a.crest_db > 12.0 {
            v.tag("punchy", "audio", 0.6);
        } else if a.attack_ms > 300.0 {
            v.tag("slow attack", "audio", 0.6);
        }
        if duration < 1.5 {
            v.tag("short", "audio", 0.5);
        } else if duration > 30.0 {
            v.tag("long", "audio", 0.5);
        }
        if a.fades.1 && a.tail_ratio < 0.05 && duration > 1.0 {
            v.tag("decays", "audio", 0.4);
        } else if a.tail_ratio > 0.5 && duration > 3.0 {
            v.tag("sustained", "audio", 0.5);
        }
        if a.bpm_conf > 0.3 && a.onset_rate > 1.0 {
            v.tag("rhythmic", "audio", a.bpm_conf);
        }
        if a.rms_db < -35.0 && !a.silent {
            v.tag("quiet", "audio", 0.5);
        } else if a.rms_db > -12.0 {
            v.tag("loud", "audio", 0.5);
        }
        if a.loopable > 0.65 {
            *v.flags.entry("loop".into()).or_default() += 0.6 * a.loopable;
            v.tag("loopable", "audio", a.loopable);
        }
        // Drum guesses for short unlabelled hits.
        if v.inst.is_empty() && duration < 2.5 && a.attack_ms < 30.0 {
            let guess = if a.low_ratio > 0.5 && a.brightness < 900.0 {
                Some("kick")
            } else if a.brightness > 6000.0 && a.noisiness > 0.25 {
                Some(if duration < 0.6 { "hi-hat" } else { "cymbal" })
            } else if (1200.0..5000.0).contains(&a.brightness) && a.noisiness > 0.15 && duration < 1.0 {
                Some("snare")
            } else {
                None
            };
            if let Some(g) = guess {
                v.tag(g, "audio", 0.35);
                *v.inst.entry(g.into()).or_default() += 0.3;
            }
        }
    }

    // ---- instrument & category --------------------------------------------------------------
    let best = |m: &HashMap<String, f64>| {
        m.iter()
            .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(k, s)| (k.clone(), *s))
    };
    if let Some((i, _)) = best(&v.inst) {
        l.instrument = i;
    }
    if let Some((c, _)) = best(&v.cats) {
        l.category = c;
    }
    // Second-best category becomes a subcategory hint.
    let mut cats: Vec<_> = v.cats.iter().collect();
    cats.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
    if cats.len() > 1 {
        l.subcategory = cats[1].0.clone();
    }

    // ---- kind -----------------------------------------------------------------------------------
    let flag = |k: &str| v.flags.get(k).copied().unwrap_or(0.0);
    l.kind = if flag("amb") > 0.3 {
        "ambience"
    } else if flag("stem") > 0.3 {
        "stem"
    } else if flag("loop") >= 0.5 {
        "loop"
    } else if flag("oneshot") > 0.3 || (duration < 3.0 && !l.instrument.is_empty()) {
        "oneshot"
    } else if flag("full") > 0.3 || duration > 60.0 {
        "full"
    } else if duration < 4.0 {
        "oneshot"
    } else {
        ""
    }
    .to_string();

    // ---- domain ---------------------------------------------------------------------------------
    let mut dom = v.domains.clone();
    if let Some(a) = a {
        // Audio evidence nudges the domain when names are silent.
        if duration > 45.0 && a.tonal > 0.45 && a.bpm_conf > 0.25 {
            *dom.entry("music".into()).or_default() += 0.6;
        }
        if duration > 20.0 && a.tonal < 0.3 && a.onset_rate < 1.5 {
            *dom.entry("ambience".into()).or_default() += 0.4;
        }
        if dom.is_empty() {
            *dom.entry("sfx".into()).or_default() += 0.2;
        }
    }
    if l.kind == "ambience" {
        *dom.entry("ambience".into()).or_default() += 1.0;
    }
    if !l.instrument.is_empty() {
        *dom.entry("music".into()).or_default() += 0.3;
    }
    let mut domain = best(&dom).map(|d| d.0).unwrap_or_default();
    // Tonal sound effects: SFX (or unlabelled) material with a stable pitch.
    let pitched = a.is_some_and(|a| a.pitch_conf > 0.45 && a.tonal > 0.55);
    if (domain == "sfx" || domain.is_empty()) && (pitched || flag("tonal") > 0.3) {
        domain = "tonal_sfx".into();
    }
    if domain == "tonal_sfx" {
        v.tag("tonal", if pitched { "audio" } else { "name" }, 0.8);
    }
    l.domain = domain;
    if !l.kind.is_empty() && l.kind != "full" {
        v.tag(&l.kind.replace("oneshot", "one-shot"), "audio", 0.5);
    }

    // ---- tempo & key ---------------------------------------------------------------------------
    let musical = matches!(l.domain.as_str(), "music") || l.kind == "loop";
    if let Some(b) = hint_bpm {
        l.bpm = Some(b);
        l.bpm_conf = 1.0;
    } else if let Some(a) = a {
        if let Some(raw) = a.bpm {
            if musical || a.bpm_conf > 0.45 {
                let folded = fold_bpm(raw);
                if l.kind == "loop" {
                    if let Some(s) = snap_bpm_to_length(folded, duration) {
                        l.bpm = Some(s);
                        l.bpm_conf = (a.bpm_conf + 0.4).min(1.0);
                    }
                }
                if l.bpm.is_none() && folded > 0.0 && a.bpm_conf > 0.2 {
                    l.bpm = Some(folded);
                    l.bpm_conf = a.bpm_conf;
                }
            }
        }
    }
    if let Some((pc, minor)) = hint_key {
        l.key = match minor {
            Some(m) => key_label(pc, m),
            None => music::NOTES[pc].to_string(),
        };
        l.key_conf = 1.0;
    } else if let Some(a) = a {
        if let Some((pc, minor)) = a.key {
            // Keys only mean something for tonal, longer material.
            // Keys only mean something for tonal music; drums and SFX use `note`.
            let percussive = matches!(l.category.as_str(), "DRUMS" | "PERCUSSION");
            if a.tonal > 0.45 && duration > 1.5 && a.key_conf > 0.35 && musical && !percussive {
                l.key = key_label(pc, minor);
                l.key_conf = a.key_conf;
            }
        }
    }

    let mut tags: Vec<_> = v.tags.into_iter().map(|(t, (s, c))| (t, s.to_string(), (c * 100.0).round() / 100.0)).collect();
    tags.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    l.tags = tags;
    l
}

/// Variation group: same folder, name without trailing take numbers/letters,
/// so "Footsteps_Gravel_01..12" are one family.
pub fn group_key(folder: &str, name: &str) -> String {
    let lower = name.to_lowercase();
    let trimmed = lower
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '_' || c == '-' || c == ' ' || c == '.' || c == '(' || c == ')')
        .trim_end_matches(|c: char| c == '_' || c == '-' || c == ' ');
    let base = trimmed
        .strip_suffix(" take")
        .or_else(|| trimmed.strip_suffix("_take"))
        .or_else(|| trimmed.strip_suffix("_v"))
        .or_else(|| trimmed.strip_suffix("_var"))
        .unwrap_or(trimmed);
    format!("{}/{}", folder.to_lowercase(), base)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels() {
        let l = classify("Drums Pack", "Loops/Hats", "Trap_Hat_Loop_140bpm", "", 6.857, None);
        assert_eq!(l.instrument, "hi-hat");
        assert_eq!(l.kind, "loop");
        assert_eq!(l.domain, "music");
        assert_eq!(l.bpm, Some(140.0));
        let l = classify("Foley", "Footsteps/Gravel", "Footsteps_Gravel_Walk_03", "", 4.0, None);
        assert_eq!(l.category, "FOOTSTEPS");
        let l = classify("Music & Sfx", "Bundle/Key of F#_Gb/2. Textures", "13 Before The Storm - MIN F#_Gb", "", 60.0, None);
        assert_eq!((l.instrument.as_str(), l.key.as_str()), ("", "F# minor"));
        assert!(l.tags.iter().all(|t| t.0 != "music" && t.0 != "sfx"));
        let l = classify("Foley", "Footsteps/Gravel", "Footsteps_Gravel_Walk_03", "", 4.0, None);
        assert_eq!(l.domain, "sfx");
        assert_eq!(group_key("a", "Footsteps_Gravel_Walk_03"), "a/footsteps_gravel_walk");
    }
}
