//! Content analysis: loudness, envelope, spectrum, pitch (YIN), key
//! (chroma + Krumhansl), tempo (onset autocorrelation), loopability and a
//! feature vector for similarity search.

use crate::music;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::{Deserialize, Serialize};

pub const RATE: u32 = 22050;
pub const N_FFT: usize = 2048;
pub const HOP: usize = 512;
pub const N_BANDS: usize = 24;

/// Feature vector layout (aspects are used to weight similarity, like
/// Sononym's spectrum / timbre / pitch / amplitude sliders).
pub const F_BANDS_MEAN: usize = 0; // 24 log band energies (spectrum)
pub const F_BANDS_STD: usize = 24; // 24 band variability (spectrum)
pub const F_TIMBRE: usize = 48; // centroid, rolloff, flatness, zcr, flux (5)
pub const F_CHROMA: usize = 53; // 12 chroma (pitch)
pub const F_PITCH: usize = 65; // pitch sin/cos of pitch class, octave, tonal (4)
pub const F_AMP: usize = 69; // log dur, crest, attack, onset rate, tail, rms, low, high (8)
pub const F_LEN: usize = 77;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Analysis {
    pub peak_db: f64,
    pub rms_db: f64,
    pub crest_db: f64,
    pub brightness: f64, // spectral centroid, Hz
    pub rolloff: f64,
    pub noisiness: f64, // spectral flatness 0..1
    pub zcr: f64,
    pub low_ratio: f64,  // energy share below 200 Hz
    pub high_ratio: f64, // energy share above 5 kHz
    pub onset_rate: f64, // onsets per second
    pub onsets: usize,
    pub attack_ms: f64,
    pub tail_ratio: f64, // energy of last quarter vs first quarter
    pub pitch_hz: Option<f64>,
    pub pitch_conf: f64,
    pub note: String,
    pub cents: i32,
    pub key: Option<(usize, bool)>,
    pub key_conf: f64,
    pub bpm: Option<f64>,
    pub bpm_conf: f64,
    pub tonal: f64,    // 0 = noise, 1 = clearly pitched/harmonic
    pub loopable: f64, // 0..1 likelihood the file loops seamlessly
    pub fades: (bool, bool),
    pub silent: bool,
    pub features: Vec<f32>,
}

impl Analysis {
    /// Replace NaN/inf (corrupt float audio) so results can always be stored.
    pub fn make_finite(&mut self) {
        for v in [
            &mut self.peak_db, &mut self.rms_db, &mut self.crest_db, &mut self.brightness, &mut self.rolloff,
            &mut self.noisiness, &mut self.zcr, &mut self.low_ratio, &mut self.high_ratio, &mut self.onset_rate,
            &mut self.attack_ms, &mut self.tail_ratio, &mut self.pitch_conf, &mut self.key_conf, &mut self.bpm_conf,
            &mut self.tonal, &mut self.loopable,
        ] {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        self.bpm = self.bpm.filter(|b| b.is_finite() && *b > 1.0);
        self.pitch_hz = self.pitch_hz.filter(|h| h.is_finite() && *h > 0.0);
        for f in self.features.iter_mut().filter(|f| !f.is_finite()) {
            *f = 0.0;
        }
    }
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-9).log10()
}

pub fn analyze(x: &[f32], rate: u32, duration: f64) -> Analysis {
    let mut a = Analysis::default();
    let n = x.len();
    if n < 256 {
        a.silent = true;
        a.features = vec![0.0; F_LEN];
        return a;
    }
    let sr = rate as f64;

    // ---- loudness and envelope -------------------------------------------
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
    let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / n as f64).sqrt();
    a.peak_db = db(peak);
    a.rms_db = db(rms);
    a.crest_db = a.peak_db - a.rms_db;
    a.silent = peak < 1e-4;
    let win = (sr * 0.010) as usize; // 10 ms RMS envelope
    let env: Vec<f64> = x
        .chunks(win.max(1))
        .map(|c| (c.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / c.len() as f64).sqrt())
        .collect();
    let emax = env.iter().cloned().fold(0.0, f64::max);
    if emax > 0.0 {
        let i90 = env.iter().position(|v| *v >= 0.9 * emax).unwrap_or(0);
        a.attack_ms = i90 as f64 * 10.0;
        let q = (env.len() / 4).max(1);
        let first: f64 = env[..q].iter().map(|v| v * v).sum();
        let last: f64 = env[env.len() - q..].iter().map(|v| v * v).sum();
        a.tail_ratio = if first > 0.0 { (last / first).min(10.0) } else { 0.0 };
        let edge = |v: f64| v / emax;
        let start = edge(env[0]);
        let end = edge(*env.last().unwrap());
        a.fades = (start < 0.05, end < 0.05);
    }
    let zc = x.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count();
    a.zcr = zc as f64 / n as f64;

    // ---- STFT --------------------------------------------------------------
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(N_FFT);
    let window: Vec<f32> = (0..N_FFT)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N_FFT as f32).cos())
        .collect();
    let bins = N_FFT / 2 + 1;
    let hz_per_bin = sr / N_FFT as f64;
    // Log-spaced band edges, 40 Hz .. 10 kHz.
    let edges: Vec<usize> = (0..=N_BANDS)
        .map(|i| {
            let f = 40.0 * (10000.0f64 / 40.0).powf(i as f64 / N_BANDS as f64);
            ((f / hz_per_bin).round() as usize).clamp(1, bins - 1)
        })
        .collect();
    let mut band_frames: Vec<[f64; N_BANDS]> = Vec::new();
    let mut flux: Vec<f64> = Vec::new();
    let mut chroma = [0f64; 12];
    let (mut c_sum, mut r_sum, mut f_sum, mut w_sum) = (0.0, 0.0, 0.0, 0.0);
    let (mut low_e, mut high_e, mut tot_e) = (0.0, 0.0, 0.0);
    let mut prev: Vec<f32> = vec![0.0; bins];
    let mut buf = vec![Complex::new(0f32, 0f32); N_FFT];
    let mut mag = vec![0f32; bins];
    // Precompute pitch class of each bin for chroma (55 Hz .. 5 kHz).
    let bin_pc: Vec<Option<usize>> = (0..bins)
        .map(|k| {
            let f = k as f64 * hz_per_bin;
            if (55.0..5000.0).contains(&f) {
                Some(music::hz_to_midi(f).round() as i64).map(|m| m.rem_euclid(12) as usize)
            } else {
                None
            }
        })
        .collect();
    let mut start = 0usize;
    while start + N_FFT <= n.max(N_FFT) {
        for i in 0..N_FFT {
            let s = x.get(start + i).copied().unwrap_or(0.0);
            buf[i] = Complex::new(s * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mut e = 0f64;
        for k in 0..bins {
            mag[k] = buf[k].norm();
            e += (mag[k] as f64).powi(2);
        }
        // Onset strength: positive log-magnitude flux.
        let mut fl = 0f64;
        for k in 1..bins {
            let lm = (1.0 + 100.0 * mag[k]).ln();
            let d = lm - prev[k];
            if d > 0.0 {
                fl += d as f64;
            }
            prev[k] = lm;
        }
        flux.push(fl);
        if e > 1e-8 {
            let mut bands = [0f64; N_BANDS];
            for b in 0..N_BANDS {
                let (lo, hi) = (edges[b], edges[b + 1].max(edges[b] + 1));
                let s: f64 = mag[lo..hi].iter().map(|m| (*m as f64).powi(2)).sum();
                bands[b] = (s / (hi - lo) as f64 + 1e-10).log10();
            }
            band_frames.push(bands);
            let mut cen = 0.0;
            let mut cum = 0.0;
            let mut roll = 0.0;
            let mut log_sum = 0.0;
            let mut lin_sum = 0.0;
            for k in 1..bins {
                let p = (mag[k] as f64).powi(2);
                let f = k as f64 * hz_per_bin;
                cen += f * p;
                log_sum += (p + 1e-12).ln();
                lin_sum += p;
                if f < 200.0 {
                    low_e += p;
                } else if f > 5000.0 {
                    high_e += p;
                }
                tot_e += p;
                if let Some(pc) = bin_pc[k] {
                    chroma[pc] += mag[k] as f64;
                }
            }
            for k in 1..bins {
                cum += (mag[k] as f64).powi(2);
                if cum >= 0.85 * lin_sum {
                    roll = k as f64 * hz_per_bin;
                    break;
                }
            }
            let flat = ((log_sum / (bins - 1) as f64).exp()) / (lin_sum / (bins - 1) as f64 + 1e-12);
            // Weight frame statistics by energy so silence does not dominate.
            let w = e.sqrt();
            c_sum += cen / lin_sum.max(1e-12) * w;
            r_sum += roll * w;
            f_sum += flat * w;
            w_sum += w;
        }
        start += HOP;
        if n < N_FFT {
            break;
        }
    }
    if w_sum > 0.0 {
        a.brightness = c_sum / w_sum;
        a.rolloff = r_sum / w_sum;
        a.noisiness = (f_sum / w_sum).clamp(0.0, 1.0);
    }
    if tot_e > 0.0 {
        a.low_ratio = low_e / tot_e;
        a.high_ratio = high_e / tot_e;
    }

    // ---- onsets & tempo ----------------------------------------------------
    let fps = sr / HOP as f64;
    let onsets = pick_onsets(&flux);
    a.onsets = onsets.len();
    a.onset_rate = onsets.len() as f64 / (n as f64 / sr).max(0.05);
    if n as f64 / sr >= 2.5 && onsets.len() >= 4 {
        if let Some((bpm, conf)) = tempo(&flux, fps) {
            a.bpm = Some(bpm);
            a.bpm_conf = conf;
        }
    }

    // ---- pitch (YIN) ---------------------------------------------------------
    let (pitch, pconf, voiced) = yin_track(x, sr);
    a.pitch_conf = pconf;
    if let Some(hz) = pitch {
        a.pitch_hz = Some(hz);
        let (nm, cents) = music::note_name(hz);
        a.note = nm;
        a.cents = cents;
    }

    // ---- key -------------------------------------------------------------------
    let csum: f64 = chroma.iter().sum();
    if csum > 0.0 {
        for c in chroma.iter_mut() {
            *c /= csum;
        }
        if let Some((pc, minor, conf)) = music::detect_key(&chroma) {
            a.key = Some((pc, minor));
            a.key_conf = conf;
        }
    }

    // Tonality: periodicity of voiced frames, discounted by spectral flatness.
    a.tonal = (0.65 * pconf * voiced.sqrt() + 0.35 * (1.0 - (a.noisiness * 4.0).min(1.0))).clamp(0.0, 1.0);

    // ---- loopability -----------------------------------------------------------
    a.loopable = loopability(x, sr, duration, &a);

    // ---- feature vector -----------------------------------------------------------
    let mut f = vec![0f32; F_LEN];
    if !band_frames.is_empty() {
        let m = band_frames.len() as f64;
        for b in 0..N_BANDS {
            let mean = band_frames.iter().map(|fr| fr[b]).sum::<f64>() / m;
            let var = band_frames.iter().map(|fr| (fr[b] - mean).powi(2)).sum::<f64>() / m;
            f[F_BANDS_MEAN + b] = mean as f32;
            f[F_BANDS_STD + b] = var.sqrt() as f32;
        }
    }
    let mean_flux = flux.iter().sum::<f64>() / flux.len().max(1) as f64;
    f[F_TIMBRE] = (a.brightness.max(20.0)).log2() as f32;
    f[F_TIMBRE + 1] = (a.rolloff.max(20.0)).log2() as f32;
    f[F_TIMBRE + 2] = a.noisiness as f32;
    f[F_TIMBRE + 3] = a.zcr as f32;
    f[F_TIMBRE + 4] = (1.0 + mean_flux).ln() as f32;
    for i in 0..12 {
        f[F_CHROMA + i] = chroma[i] as f32;
    }
    if let Some(hz) = a.pitch_hz {
        let m = music::hz_to_midi(hz);
        let ang = (m.rem_euclid(12.0) / 12.0) * std::f64::consts::TAU;
        f[F_PITCH] = (ang.sin() * pconf) as f32;
        f[F_PITCH + 1] = (ang.cos() * pconf) as f32;
        f[F_PITCH + 2] = (m / 12.0) as f32;
    }
    f[F_PITCH + 3] = a.tonal as f32;
    f[F_AMP] = (1.0 + duration).ln() as f32;
    f[F_AMP + 1] = a.crest_db as f32;
    f[F_AMP + 2] = (1.0 + a.attack_ms).ln() as f32;
    f[F_AMP + 3] = (1.0 + a.onset_rate).ln() as f32;
    f[F_AMP + 4] = (a.tail_ratio + 1e-3).ln() as f32;
    f[F_AMP + 5] = a.rms_db as f32;
    f[F_AMP + 6] = a.low_ratio as f32;
    f[F_AMP + 7] = a.high_ratio as f32;
    a.features = f;
    a
}

/// Peak picking on the onset envelope with an adaptive threshold.
fn pick_onsets(flux: &[f64]) -> Vec<usize> {
    if flux.len() < 3 {
        return vec![];
    }
    let maxf = flux.iter().cloned().fold(0.0, f64::max);
    if maxf <= 0.0 {
        return vec![];
    }
    let norm: Vec<f64> = flux.iter().map(|v| v / maxf).collect();
    let mut out = vec![];
    let w = 8;
    let mut last: Option<usize> = None;
    for i in 1..norm.len() - 1 {
        let lo = i.saturating_sub(w);
        let hi = (i + w).min(norm.len());
        let mut local: Vec<f64> = norm[lo..hi].to_vec();
        local.sort_by(|a, b| a.total_cmp(b));
        let median = local[local.len() / 2];
        let thr = median + 0.12;
        if norm[i] > thr && norm[i] >= norm[i - 1] && norm[i] >= norm[i + 1] {
            if last.map_or(true, |l| i - l >= 3) {
                out.push(i);
                last = Some(i);
            }
        }
    }
    out
}

/// Tempo by autocorrelation of the onset envelope, 60..200 BPM, with a
/// preference for the 90..140 range. Returns (bpm, confidence 0..1).
fn tempo(flux: &[f64], fps: f64) -> Option<(f64, f64)> {
    let mean = flux.iter().sum::<f64>() / flux.len() as f64;
    let o: Vec<f64> = flux.iter().map(|v| (v - mean).max(0.0)).collect();
    let ac = |lag: usize| -> f64 { o.iter().zip(o.iter().skip(lag)).map(|(a, b)| a * b).sum() };
    let ac0 = ac(0);
    if ac0 <= 0.0 {
        return None;
    }
    let min_lag = (fps * 60.0 / 200.0).floor() as usize;
    let max_lag = ((fps * 60.0 / 60.0).ceil() as usize).min(o.len() / 2);
    if max_lag <= min_lag + 2 {
        return None;
    }
    let mut best = (0.0, 0usize);
    let raw: Vec<f64> = (0..=max_lag).map(|l| if l >= min_lag { ac(l) } else { 0.0 }).collect();
    for lag in min_lag..=max_lag {
        let bpm = 60.0 * fps / lag as f64;
        // Log-gaussian tempo prior centred on 120 BPM.
        let prior = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp();
        // Reward lags whose double is also periodic (metrical structure).
        let harm = raw.get(lag * 2).copied().unwrap_or(0.0) * 0.5;
        let score = (raw[lag] + harm) * prior;
        if score > best.0 {
            best = (score, lag);
        }
    }
    let lag = best.1;
    if lag == 0 {
        return None;
    }
    // Parabolic interpolation for sub-frame accuracy.
    let l = lag as f64
        + if lag > min_lag && lag < max_lag {
            let (a, b, c) = (raw[lag - 1], raw[lag], raw[lag + 1]);
            let d = a - 2.0 * b + c;
            // When the chosen lag is not a local peak (the prior or the double-lag
            // bonus picked it) this extrapolates without bound, even to a negative
            // lag, so a fit outside the neighbouring lags is ignored.
            let shift = if d < -1e-12 { 0.5 * (a - c) / d } else { 0.0 };
            if shift.abs() <= 1.0 { shift } else { 0.0 }
        } else {
            0.0
        };
    let bpm = 60.0 * fps / l;
    let conf = (raw[lag] / ac0).clamp(0.0, 1.0);
    Some((bpm, conf))
}

/// YIN over short frames. Returns (median f0, confidence, voiced fraction).
fn yin_track(x: &[f32], sr: f64) -> (Option<f64>, f64, f64) {
    let frame = 2048usize;
    let hop = 1024usize;
    let min_lag = (sr / 2000.0) as usize;
    let max_lag = ((sr / 40.0) as usize).min(frame / 2 - 1);
    if x.len() < frame {
        return (None, 0.0, 0.0);
    }
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    let gate = (peak as f64 * 0.03).powi(2);
    let mut f0s: Vec<(f64, f64)> = vec![];
    let mut frames = 0usize;
    let mut d = vec![0f64; max_lag + 1];
    let mut start = 0;
    // Cap work: at most ~120 frames spread across the file.
    let step = ((x.len() - frame) / hop / 120).max(1) * hop;
    while start + frame <= x.len() {
        let w = &x[start..start + frame];
        let energy = w.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / frame as f64;
        start += step;
        if energy < gate {
            continue;
        }
        frames += 1;
        let half = frame / 2;
        for tau in 1..=max_lag {
            let mut s = 0f64;
            for j in 0..half {
                let diff = (w[j] - w[j + tau]) as f64;
                s += diff * diff;
            }
            d[tau] = s;
        }
        // Cumulative mean normalised difference.
        let mut cum = 0.0;
        d[0] = 1.0;
        let mut cmnd = vec![1.0f64; max_lag + 1];
        for tau in 1..=max_lag {
            cum += d[tau];
            cmnd[tau] = if cum > 0.0 { d[tau] * tau as f64 / cum } else { 1.0 };
        }
        let mut found = None;
        for tau in min_lag.max(2)..max_lag {
            if cmnd[tau] < 0.15 {
                let mut t = tau;
                while t + 1 < max_lag && cmnd[t + 1] < cmnd[t] {
                    t += 1;
                }
                found = Some(t);
                break;
            }
        }
        if let Some(t) = found {
            let (a, b, c) = (cmnd[t - 1], cmnd[t], cmnd[t + 1]);
            let den = a - 2.0 * b + c;
            let shift = if den.abs() > 1e-12 { 0.5 * (a - c) / den } else { 0.0 };
            let lag = t as f64 + shift.clamp(-1.0, 1.0);
            f0s.push((sr / lag, 1.0 - b));
        }
    }
    if frames == 0 || f0s.is_empty() {
        return (None, 0.0, 0.0);
    }
    let voiced = f0s.len() as f64 / frames as f64;
    // Median in the MIDI domain, then confidence from how many frames agree
    // within a semitone (stable pitch = tonal sound effect / musical note).
    let mut midis: Vec<f64> = f0s.iter().map(|(f, _)| music::hz_to_midi(*f)).collect();
    midis.sort_by(|a, b| a.total_cmp(b));
    let med = midis[midis.len() / 2];
    let agree = f0s
        .iter()
        .filter(|(f, _)| (music::hz_to_midi(*f) - med).abs() <= 0.6)
        .map(|(_, c)| *c)
        .collect::<Vec<_>>();
    let stability = agree.len() as f64 / frames as f64;
    let clarity = agree.iter().sum::<f64>() / agree.len().max(1) as f64;
    let conf = (stability * clarity).clamp(0.0, 1.0);
    let hz = 440.0 * 2f64.powf((med - 69.0) / 12.0);
    (Some(hz), conf, voiced)
}

/// How likely the file loops: tight bar length at the detected tempo, no
/// fade at either end, and similar levels across the seam.
fn loopability(x: &[f32], sr: f64, duration: f64, a: &Analysis) -> f64 {
    if duration < 0.5 || a.silent {
        return 0.0;
    }
    let mut score: f64 = 0.0;
    if !a.fades.0 && !a.fades.1 {
        score += 0.35;
    }
    let seam = (sr * 0.02) as usize;
    if x.len() > seam * 4 {
        let r = |s: &[f32]| (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
        let head = r(&x[..seam]);
        let tail = r(&x[x.len() - seam..]);
        let ratio = (head.max(1e-6) / tail.max(1e-6)).ln().abs();
        if ratio < 0.7 {
            score += 0.25;
        }
    }
    if let Some(bpm) = a.bpm {
        let beats = duration * bpm / 60.0;
        let nearest = [2.0, 4.0, 8.0, 16.0, 32.0, 64.0]
            .iter()
            .map(|b| (beats / b - (beats / b).round()).abs() * b)
            .fold(f64::MAX, f64::min);
        if nearest < 0.15 {
            score += 0.4;
        }
    }
    score.clamp(0.0, 1.0)
}

/// If the duration is an exact number of bars at a nearby tempo, snap to it.
/// Loops are cut to whole bars, so this is far more precise than detection.
pub fn snap_bpm_to_length(bpm: f64, duration: f64) -> Option<f64> {
    for beats in [4.0, 8.0, 16.0, 32.0, 64.0, 2.0, 12.0, 24.0, 48.0] {
        let exact = beats * 60.0 / duration;
        for cand in [exact, exact * 2.0, exact / 2.0] {
            if (60.0..=200.0).contains(&cand) && (cand / bpm - 1.0).abs() < 0.04 {
                return Some((cand * 100.0).round() / 100.0);
            }
        }
    }
    None
}

/// Fold a tempo into the 70..180 range most libraries label with.
pub fn fold_bpm(mut bpm: f64) -> f64 {
    // Zero, negative and non-finite input would never reach the range.
    if !bpm.is_finite() || bpm <= 1.0 {
        return 0.0;
    }
    while bpm < 70.0 {
        bpm *= 2.0;
    }
    while bpm > 180.0 {
        bpm /= 2.0;
    }
    (bpm * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sine_pitch() {
        let sr = RATE as f64;
        let hz = 369.99; // F#4
        let x: Vec<f32> = (0..(sr as usize * 2))
            .map(|i| (0.5 * (std::f64::consts::TAU * hz * i as f64 / sr).sin()) as f32)
            .collect();
        let a = analyze(&x, RATE, 2.0);
        assert_eq!(a.note, "F#4");
        assert!(a.tonal > 0.6, "tonal {}", a.tonal);
    }
    #[test]
    fn tempo_never_negative() {
        // Regression: an off-peak lag gave a negative tempo and `fold_bpm` spun forever.
        for b in [-3.0, 0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e-300] {
            assert_eq!(fold_bpm(b), 0.0);
        }
        let fps = RATE as f64 / HOP as f64;
        let mut seed = 9u32;
        for n in (40..2400).step_by(37) {
            let mut level = 0.0;
            let flux: Vec<f64> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    level = level * 0.9 + (seed >> 8) as f64 / (1u32 << 24) as f64;
                    level
                })
                .collect();
            if let Some((bpm, _)) = tempo(&flux, fps) {
                assert!((50.0..=260.0).contains(&bpm), "n={n} bpm={bpm}");
            }
        }
    }
    #[test]
    fn odd_audio_is_finite() {
        let cases: Vec<Vec<f32>> = vec![
            vec![], vec![0.0; 10], vec![0.0; 300], vec![1.0; 2047], vec![-1.0; 2048], vec![0.0; 60000],
            vec![f32::MAX; 5000], (0..70000).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect(),
            (0..70000).map(|i| if i == 35000 { 1.0 } else { 0.0 }).collect(),
        ];
        for c in cases {
            let mut a = analyze(&c, RATE, c.len() as f64 / RATE as f64);
            a.make_finite();
            assert_eq!(a.features.len(), F_LEN);
            let s = serde_json::to_string(&a).unwrap();
            serde_json::from_str::<Analysis>(&s).unwrap();
        }
    }
    #[test]
    fn click_tempo() {
        let sr = RATE as f64;
        let bpm = 120.0;
        let n = (sr * 8.0) as usize;
        let mut x = vec![0f32; n];
        let period = (sr * 60.0 / bpm) as usize;
        let mut seed = 1u32;
        for b in (0..n).step_by(period) {
            for j in 0..400.min(n - b) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5;
                x[b + j] = noise * (1.0 - j as f32 / 400.0);
            }
        }
        let a = analyze(&x, RATE, 8.0);
        let got = fold_bpm(a.bpm.unwrap());
        assert!((got - 120.0).abs() < 3.0, "bpm {got}");
    }
}
