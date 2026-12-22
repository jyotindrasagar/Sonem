//! Pitch names, key detection and parsing of musical hints in file names.

pub const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn hz_to_midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// "F#3" style name for a frequency, plus the deviation in cents.
pub fn note_name(hz: f64) -> (String, i32) {
    let m = hz_to_midi(hz);
    let r = m.round();
    let pc = (r as i64).rem_euclid(12) as usize;
    let oct = (r as i64).div_euclid(12) - 1;
    (format!("{}{}", NOTES[pc], oct), ((m - r) * 100.0).round() as i32)
}

/// Parse a pitch class (C, C#, Db, f#, ...) into 0..11.
pub fn pitch_class(s: &str) -> Option<usize> {
    let s = s.trim();
    let mut ch = s.chars();
    let base = match ch.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = ch.collect();
    let acc = if rest.starts_with('#') || rest.starts_with('♯') || rest.to_lowercase().starts_with("sharp") {
        1
    } else if rest.starts_with('b') || rest.starts_with('♭') || rest.to_lowercase().starts_with("flat") {
        -1
    } else {
        0
    };
    Some(((base + acc) as i64).rem_euclid(12) as usize)
}

/// Normalise a key expression: "F#m", "Gbmin", "f# minor", "C" -> ("F#", Some(minor)).
/// Returns (pitch class, Some(true)=minor / Some(false)=major / None=unspecified).
pub fn parse_key(s: &str) -> Option<(usize, Option<bool>)> {
    let t = s.trim().replace(' ', "").replace('_', "");
    let pc = pitch_class(&t)?;
    let mut i = 1;
    if let Some(c) = t[1..].chars().next() {
        if matches!(c, '#' | 'b' | '♯' | '♭') {
            i = 1 + c.len_utf8();
        }
    }
    let rest = t[i..].to_lowercase();
    let mode = if rest.is_empty() {
        None
    } else if rest == "m" || rest.starts_with("min") || rest == "-" {
        Some(true)
    } else if rest == "maj" || rest.starts_with("major") || rest == "M" {
        Some(false)
    } else if rest.starts_with("sharp") || rest.starts_with("flat") {
        None
    } else {
        return None;
    };
    Some((pc, mode))
}

pub fn key_label(pc: usize, minor: bool) -> String {
    format!("{} {}", NOTES[pc % 12], if minor { "minor" } else { "major" })
}

// Krumhansl-Kessler key profiles.
const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

fn corr(a: &[f64; 12], b: &[f64; 12], rot: usize) -> f64 {
    let ma = a.iter().sum::<f64>() / 12.0;
    let mb = b.iter().sum::<f64>() / 12.0;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let x = a[(i + rot) % 12] - ma;
        let y = b[i] - mb;
        num += x * y;
        da += x * x;
        db += y * y;
    }
    if da <= 0.0 || db <= 0.0 {
        0.0
    } else {
        num / (da.sqrt() * db.sqrt())
    }
}

/// Best key for a chroma vector: (pitch class, minor, confidence 0..1).
pub fn detect_key(chroma: &[f64; 12]) -> Option<(usize, bool, f64)> {
    if chroma.iter().sum::<f64>() <= 1e-9 {
        return None;
    }
    let mut scores: Vec<(f64, usize, bool)> = Vec::with_capacity(24);
    for pc in 0..12 {
        scores.push((corr(chroma, &MAJOR, pc), pc, false));
        scores.push((corr(chroma, &MINOR, pc), pc, true));
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, pc, minor) = scores[0];
    let second = scores[1].0;
    // Confidence blends absolute fit with the margin over the runner-up.
    let conf = (best.max(0.0) * 0.6 + ((best - second) * 4.0).clamp(0.0, 1.0) * 0.4).clamp(0.0, 1.0);
    Some((pc, minor, conf))
}

/// A key worth showing as a guess when `detect_key` was not trusted: the notes
/// fit one key well and clearly better than the next. About half are exact.
pub fn guess_key(chroma: &[f64; 12]) -> Option<String> {
    if chroma.iter().any(|c| !c.is_finite()) {
        return None;
    }
    let mut s: Vec<(f64, usize, bool)> = (0..12).flat_map(|pc| [(corr(chroma, &MAJOR, pc), pc, false), (corr(chroma, &MINOR, pc), pc, true)]).collect();
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    (s[0].0 >= 0.7 && s[0].0 - s[1].0 >= 0.06).then(|| key_label(s[0].1, s[0].2))
}

/// `key_conf` of a guessed key. Measured ones are above 0.35, named ones 1.
pub const GUESS: f64 = 0.2;

/// Musical hints found in a file name or folder: BPM and key.
#[derive(Debug, Default, Clone)]
pub struct NameHints {
    pub bpm: Option<f64>,
    pub key: Option<(usize, Option<bool>)>,
}

pub fn name_hints(text: &str) -> NameHints {
    let mut h = NameHints::default();
    let lower = text.to_lowercase();
    let toks: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric() || c == '#' || c == '♯' || c == '♭' || c == '.'))
        .filter(|t| !t.is_empty())
        .collect();
    for (i, t) in toks.iter().enumerate() {
        // "120bpm", "bpm120", "120 bpm", "120_bpm"
        let num = |s: &str| s.trim_matches('.').parse::<f64>().ok().filter(|v| (40.0..=300.0).contains(v));
        if let Some(n) = t.strip_suffix("bpm").and_then(num) {
            h.bpm = Some(n);
        } else if let Some(n) = t.strip_prefix("bpm").and_then(num) {
            h.bpm = Some(n);
        } else if *t == "bpm" {
            if let Some(n) = i.checked_sub(1).and_then(|j| num(toks[j])).or_else(|| toks.get(i + 1).and_then(|s| num(s))) {
                h.bpm = Some(n);
            }
        }
    }
    // Keys need the original case to tell "Am" from "am" in words; use
    // separated tokens from the original text.
    let orig: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '#' || c == '♯' || c == '♭'))
        .filter(|t| !t.is_empty())
        .collect();
    for (i, t) in orig.iter().enumerate() {
        let tl = t.to_lowercase();
        // "key" marker: "Key_F#m", "F#m"
        let looks_key = t.len() <= 6
            && t.chars().next().is_some_and(|c| c.is_ascii_uppercase() && ('A'..='G').contains(&c))
            && (t.len() == 1
                || t.contains('#')
                || t.ends_with('m')
                || tl.ends_with("min")
                || tl.ends_with("maj")
                || tl.ends_with("minor")
                || tl.ends_with("major")
                || (t.len() == 2 && t.ends_with('b')));
        // "Key_F#m", "Key of F"
        let word = |back: usize, w: &str| i.checked_sub(back).is_some_and(|j| orig[j].eq_ignore_ascii_case(w));
        let after_key_word = word(1, "key") || (word(2, "key") && word(1, "of"));
        if looks_key || after_key_word {
            // Single capital letters are ambiguous ("A" as an article, "B" side);
            // accept them only next to a musical context word.
            if t.len() == 1 && !after_key_word {
                let ctx = |j: Option<&&str>| {
                    j.map(|s| {
                        let s = s.to_lowercase();
                        s == "major" || s == "minor" || s == "maj" || s == "min" || s.ends_with("bpm") || s.parse::<u32>().is_ok_and(|n| (60..=200).contains(&n))
                    })
                    .unwrap_or(false)
                };
                if !(ctx(i.checked_sub(1).and_then(|j| orig.get(j))) || ctx(orig.get(i + 1))) {
                    continue;
                }
            }
            if let Some(mut k) = parse_key(t) {
                if k.1.is_none() {
                    if let Some(n) = orig.get(i + 1) {
                        let n = n.to_lowercase();
                        if n == "minor" || n == "min" {
                            k.1 = Some(true);
                        } else if n == "major" || n == "maj" {
                            k.1 = Some(false);
                        }
                    }
                }
                // "MIN F#", "MAJ A" put the mode first; "MAJ_MIN G" says both, so neither.
                if k.1.is_none() {
                    let (min, maj) = (word(1, "min") || word(1, "minor"), word(1, "maj") || word(1, "major"));
                    let both = (min && word(2, "maj")) || (maj && word(2, "min"));
                    if (min || maj) && !both {
                        k.1 = Some(min);
                    }
                }
                // "F#_Gb" names one pitch twice: keep the mode found with the first.
                if k.1.is_none() && h.key.is_some_and(|p| p.0 == k.0) {
                    continue;
                }
                h.key = Some(k);
            }
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(note_name(440.0).0, "A4");
        assert_eq!(note_name(185.0).0, "F#3");
        let h = name_hints("Trap_Loop_140bpm_F#m_01");
        assert_eq!(h.bpm, Some(140.0));
        assert_eq!(h.key, Some((6, Some(true))));
        let h = name_hints("Pad Gb minor 90 BPM");
        assert_eq!(h.bpm, Some(90.0));
        assert_eq!(h.key, Some((6, Some(true))));
        assert_eq!(name_hints("12 Second Guess - MIN F").key, Some((5, Some(true))));
        assert_eq!(name_hints("06 Warm Frequency - MAJ A").key, Some((9, Some(false))));
        assert_eq!(name_hints("04 Frequency - MAJ_MIN G").key, Some((7, None)));
        assert_eq!(name_hints("Key of A#_Bb").key, Some((10, None)));
        assert!(name_hints("A door slam").key.is_none());
        assert_eq!(parse_key("Ebmaj"), Some((3, Some(false))));
    }
}
