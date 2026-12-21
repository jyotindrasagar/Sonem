use anyhow::{anyhow, Result};
use std::{fs::File, path::Path};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error as SymErr, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

pub struct Decoded {
    /// Mono samples at `rate`, covering at most the requested window.
    pub samples: Vec<f32>,
    pub rate: u32,
    pub source_rate: u32,
    pub channels: u32,
    pub bits: u32,
    /// Duration of the whole file in seconds (not only the decoded window).
    pub duration: f64,
    /// Embedded text tags (title, comment, genre, ...), joined.
    pub meta: String,
}

/// Decode a file to mono, resampled to `target_rate`, keeping at most
/// `max_secs` seconds. `target_rate = 0` keeps the source rate.
pub fn decode_mono(path: &Path, target_rate: u32, max_secs: f64) -> Result<Decoded> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut probed = symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions { enable_gapless: true, ..Default::default() },
        &MetadataOptions::default(),
    )?;
    let mut meta = String::new();
    let mut collect = |rev: &symphonia::core::meta::MetadataRevision| {
        for t in rev.tags() {
            let v = t.value.to_string();
            if !v.trim().is_empty() && v.len() < 400 && !meta.contains(&v) {
                if !meta.is_empty() {
                    meta.push_str(" | ");
                }
                meta.push_str(v.trim());
            }
        }
    };
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            collect(rev);
        }
    }
    let mut format = probed.format;
    if let Some(rev) = format.metadata().current() {
        collect(rev);
    }
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("no audio track"))?
        .clone();
    let params = &track.codec_params;
    let source_rate = params.sample_rate.ok_or_else(|| anyhow!("unknown sample rate"))?;
    let channels = params.channels.map(|c| c.count() as u32).unwrap_or(1);
    let bits = params.bits_per_sample.or(params.bits_per_coded_sample).unwrap_or(0);
    let total_frames = params.n_frames;
    let mut decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default())?;

    let max_frames = (max_secs * source_rate as f64) as usize;
    let mut mono: Vec<f32> = Vec::with_capacity(max_frames.min(source_rate as usize * 120));
    let mut frames_seen: u64 = 0;
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymErr::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymErr::ResetRequired) => break,
            Err(e) => {
                if mono.is_empty() {
                    return Err(e.into());
                }
                break;
            }
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymErr::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let spec = *decoded.spec();
        let frames = decoded.frames();
        frames_seen += frames as u64;
        if mono.len() >= max_frames {
            // Past the analysis window: keep counting frames only when the
            // container did not tell us the length.
            if total_frames.is_some() {
                break;
            }
            continue;
        }
        let sb = buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec));
        if sb.capacity() < decoded.capacity() {
            *sb = SampleBuffer::new(decoded.capacity() as u64, spec);
        }
        sb.copy_interleaved_ref(decoded);
        let ch = spec.channels.count().max(1);
        let s = sb.samples();
        let inv = 1.0 / ch as f32;
        for f in s.chunks_exact(ch) {
            mono.push(f.iter().sum::<f32>() * inv);
        }
    }
    mono.truncate(max_frames);
    let duration = total_frames.unwrap_or(frames_seen) as f64 / source_rate as f64;
    let (samples, rate) = if target_rate == 0 || target_rate == source_rate {
        (mono, source_rate)
    } else {
        (resample(&mono, source_rate, target_rate), target_rate)
    };
    Ok(Decoded { samples, rate, source_rate, channels, bits, duration, meta })
}

/// Box-filtered linear resampler. Good enough for feature extraction.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if x.is_empty() {
        return vec![];
    }
    let ratio = from as f64 / to as f64;
    let out_len = (x.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    if ratio > 1.0 {
        // Average the source samples that fall into each output slot (anti-alias).
        for i in 0..out_len {
            let a = (i as f64 * ratio) as usize;
            let b = (((i + 1) as f64 * ratio) as usize).min(x.len()).max(a + 1);
            let s: f32 = x[a..b].iter().sum();
            out.push(s / (b - a) as f32);
        }
    } else {
        for i in 0..out_len {
            let p = i as f64 * ratio;
            let a = p as usize;
            let t = (p - a as f64) as f32;
            let b = (a + 1).min(x.len() - 1);
            out.push(x[a] * (1.0 - t) + x[b] * t);
        }
    }
    out
}

/// Waveform overview: `bins` peak values (0..255) across the whole file.
pub fn overview(samples: &[f32], bins: usize) -> Vec<u8> {
    if samples.is_empty() {
        return vec![0; bins];
    }
    let per = (samples.len() as f64 / bins as f64).max(1.0);
    (0..bins)
        .map(|i| {
            let a = (i as f64 * per) as usize;
            let b = (((i + 1) as f64 * per) as usize).min(samples.len());
            let m = samples[a.min(samples.len())..b.max(a.min(samples.len()))]
                .iter()
                .fold(0f32, |m, v| m.max(v.abs()));
            (m.min(1.0) * 255.0) as u8
        })
        .collect()
}
