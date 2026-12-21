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
}

impl Default for Aspects {
    fn default() -> Self {
        Self { spectrum: 1.0, timbre: 1.0, pitch: 0.6, amplitude: 0.8 }
    }
}

impl Aspects {
    pub fn parse(s: &str) -> Self {
        let mut a = Self { spectrum: 0.2, timbre: 0.2, pitch: 0.2, amplitude: 0.2 };
        for part in s.split(',') {
            match part.trim() {
                "spectrum" | "spectral" => a.spectrum = 1.5,
                "timbre" | "tone" => a.timbre = 1.5,
                "pitch" | "key" | "note" => a.pitch = 1.5,
                "amplitude" | "envelope" | "dynamics" | "rhythm" => a.amplitude = 1.5,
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

pub struct Index {
    pub ids: Vec<i64>,
    pub domains: Vec<String>,
    pub vecs: Vec<f32>, // standardised, row-major
    pub mean: Vec<f32>,
    pub std: Vec<f32>,
}

impl Index {
    pub fn load(db: &Db) -> Result<Self> {
        let mut st = db.conn.prepare("SELECT id, domain, features FROM sounds WHERE features IS NOT NULL")?;
        let mut ids = vec![];
        let mut domains = vec![];
        let mut vecs: Vec<f32> = vec![];
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
        for row in rows {
            let (id, d, b) = row?;
            if b.len() != F_LEN * 4 {
                continue;
            }
            ids.push(id);
            domains.push(d);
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
        Ok(Self { ids, domains, vecs, mean, std })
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
            if best.len() < k || d < best[best.len() - 1].0 {
                let at = best.partition_point(|b| b.0 < d);
                best.insert(at, (d, j));
                best.truncate(k);
            }
        }
        Ok(best.into_iter().map(|(d, j)| (self.ids[j], 1.0 / (1.0 + d.sqrt()))).collect())
    }
}
