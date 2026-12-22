//! Similarity search over feature vectors, with Sononym-style aspect
//! weights. Brute force over standardised vectors: ~30 ms per 500k sounds.

use crate::analyze::*;
use crate::db::Db;
use anyhow::{anyhow, Result};

#[derive(Debug, Clone, Copy)]
pub struct Aspects {
    pub spectrum: f32,
    pub timbre: f32,
    pub pitch: f32,
    pub amplitude: f32,
    pub tempo: f32,
    pub length: f32,
    pub loudness: f32,
}

impl Default for Aspects {
    /// A bit of everything, mostly how it sounds.
    fn default() -> Self {
        Self { spectrum: 1.0, timbre: 1.0, pitch: 0.6, amplitude: 0.8, tempo: 0.3, length: 0.6, loudness: 0.2 }
    }
}

impl Aspects {
    /// Only the named aspects count, e.g. `tone,tempo`. Empty or unknown: everything.
    pub fn parse(s: &str) -> Self {
        // A trace of tone puts equally good matches in a sensible order.
        let mut a = Self { spectrum: 0.02, timbre: 0.02, pitch: 0.0, amplitude: 0.0, tempo: 0.0, length: 0.0, loudness: 0.0 };
        for part in s.split(',') {
            match part.trim().to_lowercase().as_str() {
                "tone" => (a.spectrum, a.timbre) = (1.0, 1.0),
                "spectrum" | "spectral" => a.spectrum = 1.0,
                "timbre" => a.timbre = 1.0,
                "tune" | "pitch" | "key" | "note" => a.pitch = 1.0,
                "amplitude" | "envelope" | "dynamics" | "rhythm" => a.amplitude = 1.0,
                "tempo" | "bpm" => a.tempo = 1.0,
                "length" | "duration" => a.length = 1.0,
                "loudness" | "volume" => a.loudness = 1.0,
                _ => return Self::default(),
            }
        }
        a
    }
    fn weights(&self) -> Vec<f32> {
        let mut w = vec![0f32; F_LEN];
        for i in 0..F_LEN {
            w[i] = if i < F_TIMBRE {
                self.spectrum / 48.0
            } else if i < F_CHROMA {
                self.timbre / 5.0
            } else if i < F_AMP {
                self.pitch / 16.0
            } else {
                self.amplitude / 8.0
            };
        }
        w
    }
}

/// Measured facts compared as they are, not as part of the vector.
#[derive(Clone, Copy, Default)]
struct Facts {
    bpm: Option<f32>,
    dur: Option<f32>,
    db: Option<f32>,
    /// Root note 0..12 and whether it is minor.
    key: Option<(i32, bool)>,
}

/// Distances are on the scale of the vector's: 0 the same, about 2 for two random sounds.
const UNKNOWN: f32 = 4.0;

fn tempo_dist(a: f32, b: f32) -> f32 {
    // Half and double time still fit together, a little less well.
    let r = (a / b).log2();
    [(0.0, 0.0), (1.0, 0.3), (-1.0, 0.3)].iter().map(|(o, p)| ((r - o) / 0.08).powi(2) * 0.5 + p).fold(f32::MAX, f32::min).min(UNKNOWN)
}

fn length_dist(a: f32, b: f32) -> f32 {
    (((a.max(0.02) / b.max(0.02)).log2() / 0.7).powi(2)).min(UNKNOWN * 2.0)
}

/// Steps around the circle of fifths, relative minor and major counting as the same.
fn key_dist(a: (i32, bool), b: (i32, bool)) -> f32 {
    let major = |k: (i32, bool)| if k.1 { k.0 + 3 } else { k.0 };
    let d = ((major(a) - major(b)) * 7).rem_euclid(12);
    d.min(12 - d) as f32 * 0.6 + if a.1 != b.1 { 0.3 } else { 0.0 }
}

fn pair(a: Option<f32>, b: Option<f32>, f: fn(f32, f32) -> f32) -> f32 {
    match (a, b) {
        (Some(a), Some(b)) => f(a, b),
        (None, _) => 0.0,
        _ => UNKNOWN,
    }
}

pub struct Index {
    facts: Vec<Facts>,
    pub ids: Vec<i64>,
    pub domains: Vec<String>,
    pub vecs: Vec<f32>, // standardised, row-major
    pub mean: Vec<f32>,
    pub std: Vec<f32>,
}

impl Index {
    pub fn load(db: &Db) -> Result<Self> {
        let mut st = db.conn.prepare("SELECT id, domain, features, bpm, duration, rms_db, musical_key FROM sounds WHERE features IS NOT NULL")?;
        let mut ids = vec![];
        let mut domains = vec![];
        let mut vecs: Vec<f32> = vec![];
        let mut facts = vec![];
        let rows = st.query_map([], |r| {
            let num = |i: usize| r.get::<_, Option<f64>>(i).map(|v| v.map(|v| v as f32).filter(|v| v.is_finite()));
            let key: String = r.get(6)?;
            let root = key.split(' ').next().and_then(|k| crate::music::NOTES.iter().position(|n| *n == k));
            let f = Facts { bpm: num(3)?.filter(|b| *b > 0.0), dur: num(4)?, db: num(5)?, key: root.map(|k| (k as i32, key.ends_with("minor"))) };
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?, f))
        })?;
        for row in rows {
            let (id, d, b, f) = row?;
            if b.len() != F_LEN * 4 {
                continue;
            }
            ids.push(id);
            domains.push(d);
            facts.push(f);
            vecs.extend(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        }
        let n = ids.len().max(1) as f32;
        let mut mean = vec![0f32; F_LEN];
        let mut std = vec![0f32; F_LEN];
        for row in vecs.chunks_exact(F_LEN) {
            for i in 0..F_LEN {
                mean[i] += row[i] / n;
            }
        }
        for row in vecs.chunks_exact(F_LEN) {
            for i in 0..F_LEN {
                std[i] += (row[i] - mean[i]).powi(2) / n;
            }
        }
        for s in std.iter_mut() {
            *s = s.sqrt().max(1e-3);
        }
        for row in vecs.chunks_exact_mut(F_LEN) {
            for i in 0..F_LEN {
                row[i] = ((row[i] - mean[i]) / std[i]).clamp(-6.0, 6.0);
            }
        }
        Ok(Self { facts, ids, domains, vecs, mean, std })
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Nearest neighbours of a sound: (id, similarity 0..1).
    pub fn similar(&self, id: i64, k: usize, aspects: Aspects, same_domain: bool) -> Result<Vec<(i64, f32)>> {
        let pos = self.ids.iter().position(|x| *x == id).ok_or_else(|| anyhow!("sound {id} has not been analysed yet"))?;
        let q = &self.vecs[pos * F_LEN..(pos + 1) * F_LEN];
        let w = aspects.weights();
        let dom = &self.domains[pos];
        let me = self.facts[pos];
        // With a known key, half of "tune" is how well the keys fit.
        let tune = if me.key.is_some() { aspects.pitch } else { 0.0 };
        let sum: f32 = aspects.spectrum + aspects.timbre + aspects.pitch + aspects.amplitude + tune
            + aspects.length + aspects.loudness + if me.bpm.is_some() { aspects.tempo } else { 0.0 };
        let mut best: Vec<(f32, usize)> = Vec::with_capacity(k + 1);
        for (j, row) in self.vecs.chunks_exact(F_LEN).enumerate() {
            if j == pos || (same_domain && &self.domains[j] != dom) {
                continue;
            }
            let mut d = 0f32;
            for i in 0..F_LEN {
                let x = q[i] - row[i];
                d += w[i] * x * x;
            }
            let f = &self.facts[j];
            d += aspects.tempo * pair(me.bpm, f.bpm, tempo_dist)
                + aspects.length * pair(me.dur, f.dur, length_dist)
                + aspects.loudness * pair(me.db, f.db, |a, b| ((a - b) / 5.0).powi(2).min(UNKNOWN * 2.0));
            if let (true, Some(a)) = (tune > 0.0, me.key) {
                d += tune * f.key.map_or(UNKNOWN, |b| key_dist(a, b));
            }
            if best.len() < k || d < best[best.len() - 1].0 {
                let at = best.partition_point(|b| b.0 < d);
                best.insert(at, (d, j));
                best.truncate(k);
            }
        }
        Ok(best.into_iter().map(|(d, j)| (self.ids[j], (-0.5 * d / sum.max(0.01)).exp())).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_compare_sensibly() {
        assert!(tempo_dist(120.0, 121.0) < tempo_dist(120.0, 60.0) && tempo_dist(120.0, 60.0) < tempo_dist(120.0, 100.0));
        assert!(length_dist(1.0, 1.1) < 0.1 && length_dist(0.4, 4.0) > 4.0);
        let (c, am, g, fs) = ((0, false), (9, true), (7, false), (6, false));
        assert!(key_dist(c, c) == 0.0 && key_dist(c, am) < key_dist(c, g) && key_dist(c, g) < key_dist(c, fs));
    }

    /// Four made-up sounds: each choice of aspect must put a different one first.
    #[test]
    fn aspects_pick_different_sounds() {
        let f = |bpm: f32, dur: f32, db: f32| Facts { bpm: Some(bpm), dur: Some(dur), db: Some(db), key: None };
        let mut vecs = vec![0f32; F_LEN * 4];
        for (i, v) in [(1usize, 2.0f32), (2, 2.0), (3, 0.1)] {
            vecs[i * F_LEN..(i + 1) * F_LEN].fill(v);
        }
        let ix = Index {
            facts: vec![f(120.0, 2.0, -20.0), f(120.0, 60.0, -5.0), f(90.0, 2.0, -5.0), f(97.0, 30.0, -20.0)],
            ids: vec![1, 2, 3, 4], domains: vec![String::new(); 4], vecs, mean: vec![], std: vec![],
        };
        let top = |a: &str| ix.similar(1, 3, Aspects::parse(a), false).unwrap()[0].0;
        assert_eq!((top("tempo"), top("length"), top("tone"), top("loudness")), (2, 3, 4, 4));
        let all = ix.similar(1, 3, Aspects::default(), false).unwrap();
        assert!(all.iter().all(|x| x.1 > 0.0 && x.1 <= 1.0) && all.windows(2).all(|w| w[0].1 >= w[1].1));
    }
}
