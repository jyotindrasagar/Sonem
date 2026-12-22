use anyhow::{anyhow, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
use symphonia::core::{
    audio::SampleBuffer, codecs::{Decoder, DecoderOptions}, errors::Error as SymErr,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream}, meta::MetadataOptions, probe::{Hint, ProbeResult}, units::Time,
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

/// A file seen from a fixed offset on.
pub struct Skipped {
    file: File,
    start: u64,
    len: u64,
}

impl Read for Skipped {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for Skipped {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let p = match pos {
            SeekFrom::Start(n) => SeekFrom::Start(n.saturating_add(self.start)),
            other => other,
        };
        let at = self.file.seek(p)?;
        if at < self.start {
            self.file.seek(SeekFrom::Start(self.start))?;
        }
        Ok(at.saturating_sub(self.start))
    }
}

impl MediaSource for Skipped {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// The part of an MP3 behind its ID3v2 tag, for files whose tag is malformed
/// (some editors write non-standard flags) but whose audio is fine.
pub fn after_id3(path: &Path) -> Option<Skipped> {
    let mut file = File::open(path).ok()?;
    let mut h = [0u8; 10];
    file.read_exact(&mut h).ok()?;
    if &h[..3] != b"ID3" {
        return None;
    }
    let size = h[6..10].iter().fold(0u64, |a, b| (a << 7) | (*b & 0x7f) as u64);
    let start = 10 + size;
    let len = file.metadata().ok()?.len().checked_sub(start).filter(|n| *n > 0)?;
    file.seek(SeekFrom::Start(start)).ok()?;
    Some(Skipped { file, start, len })
}

struct Info {
    source_rate: u32,
    channels: u32,
    bits: u32,
    /// Frames in the whole file (container value, else counted).
    frames: u64,
    meta: String,
}

/// Open a file and find out its format.
pub(crate) fn probe(path: &Path) -> Result<ProbeResult> {
    let file = File::open(path)?;
    anyhow::ensure!(file.metadata()?.len() > 0, "empty file");
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let try_probe = |src: Box<dyn MediaSource>| {
        symphonia::default::get_probe().format(
            &hint,
            MediaSourceStream::new(src, Default::default()),
            &FormatOptions { enable_gapless: true, ..Default::default() },
            &MetadataOptions::default(),
        )
    };
    match try_probe(Box::new(file)) {
        Ok(p) => Ok(p),
        // Good audio behind a tag the reader rejects.
        Err(e) => match after_id3(path) {
            Some(src) => try_probe(Box::new(src)).map_err(|_| e.into()),
            None => Err(e.into()),
        },
    }
}

/// Plays a file: interleaved samples block by block, with seeking. Used for
/// auditioning, so playback supports exactly what indexing supports.
pub struct Reader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: u32,
    buf: Option<SampleBuffer<f32>>,
    pub rate: u32,
    pub channels: usize,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Reader> {
        let format = probe(path)?.format;
        let track = format.default_track().ok_or_else(|| anyhow!("no audio track"))?.clone();
        let decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
        let mut r = Reader { format, decoder, track: track.id, buf: None, rate: 0, channels: 0 };
        // The first block tells the real rate and layout.
        anyhow::ensure!(r.next_block().is_some(), "no audio data in the file");
        r.seek(0.0);
        Ok(r)
    }

    /// Next interleaved samples; `None` at the end.
    pub fn next_block(&mut self) -> Option<&[f32]> {
        loop {
            let packet = self.format.next_packet().ok()?;
            if packet.track_id() != self.track {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) if d.frames() > 0 => d,
                Ok(_) | Err(SymErr::DecodeError(_)) => continue,
                Err(_) => return None,
            };
            let spec = *decoded.spec();
            let ch = spec.channels.count().max(1);
            if self.rate == 0 {
                (self.rate, self.channels) = (spec.rate.max(1), ch);
            } else if ch != self.channels {
                continue; // a layout change inside one file: skip rather than garble
            }
            let need = decoded.capacity() * ch;
            if self.buf.as_ref().map_or(true, |b| b.capacity() < need) {
                self.buf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
            }
            self.buf.as_mut()?.copy_interleaved_ref(decoded);
            break;
        }
        self.buf.as_ref().map(|b| b.samples())
    }

    /// Jump to `secs`. Returns false if the format cannot.
    pub fn seek(&mut self, secs: f64) -> bool {
        let to = SeekTo::Time { time: Time::from(secs.max(0.0)), track_id: Some(self.track) };
        let ok = self.format.seek(SeekMode::Coarse, to).is_ok();
        self.decoder.reset();
        ok
    }
}

/// Decode a file packet by packet and hand each mono block to `sink`, so
/// memory stays flat however long the file is. When `sink` returns false
/// decoding ends; the length is then still counted if the container has none.
fn stream(path: &Path, mut sink: impl FnMut(&[f32], u32) -> bool) -> Result<Info> {
    let mut probed = probe(path)?;
    let mut meta = String::new();
    let mut collect = |rev: &symphonia::core::meta::MetadataRevision| {
        for t in rev.tags() {
            let v = t.value.to_string();
            if !v.trim().is_empty() && v.len() < 400 && meta.len() < 4000 && !meta.contains(&v) {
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
    let track = format.default_track().ok_or_else(|| anyhow!("no audio track"))?.clone();
    let params = &track.codec_params;
    let mut source_rate = params.sample_rate.filter(|r| *r > 0).unwrap_or(0);
    let mut channels = params.channels.map(|c| c.count() as u32).unwrap_or(0);
    let bits = params.bits_per_sample.or(params.bits_per_coded_sample).unwrap_or(0);
    let total_frames = params.n_frames.filter(|n| *n > 0);
    let mut decoder = symphonia::default::get_codecs().make(params, &DecoderOptions::default())?;

    let mut counted: u64 = 0;
    let mut got_audio = false;
    let mut want = true;
    let mut mono: Vec<f32> = vec![];
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymErr::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymErr::ResetRequired) => break,
            // A damaged tail still leaves a usable sound.
            Err(_) if got_audio => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != track.id {
            continue;
        }
        if !want {
            // Only the length is still unknown: packet headers are enough.
            counted += packet.dur();
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymErr::DecodeError(_)) => continue,
            Err(_) if got_audio => break,
            Err(e) => return Err(e.into()),
        };
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        if decoded.frames() == 0 {
            continue;
        }
        if source_rate == 0 {
            source_rate = spec.rate;
        }
        if channels == 0 {
            channels = ch as u32;
        }
        counted += decoded.frames() as u64;
        // Capacity is per block and per layout; replace the buffer when either grows.
        let need = decoded.capacity() * ch;
        if buf.as_ref().map_or(true, |b| b.capacity() < need) {
            buf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let sb = buf.as_mut().unwrap();
        sb.copy_interleaved_ref(decoded);
        let inv = 1.0 / ch as f32;
        mono.clear();
        mono.extend(sb.samples().chunks_exact(ch).map(|f| {
            let v = f.iter().sum::<f32>() * inv;
            // Corrupt float files can hold NaN or absurd values.
            if v.is_finite() { v.clamp(-16.0, 16.0) } else { 0.0 }
        }));
        got_audio = true;
        want = sink(&mono, source_rate);
        if !want && total_frames.is_some() {
            break;
        }
    }
    anyhow::ensure!(got_audio, "no audio data in the file");
    anyhow::ensure!(source_rate > 0, "unknown sample rate");
    Ok(Info { source_rate, channels: channels.max(1), bits, frames: total_frames.unwrap_or(counted), meta })
}

/// Decode a file to mono, resampled to `target_rate`, keeping at most
/// `max_secs` seconds. `target_rate = 0` keeps the source rate.
pub fn decode_mono(path: &Path, target_rate: u32, max_secs: f64) -> Result<Decoded> {
    let mut mono: Vec<f32> = vec![];
    let info = stream(path, |block, rate| {
        let max = (max_secs * rate as f64) as usize;
        mono.extend_from_slice(&block[..block.len().min(max.saturating_sub(mono.len()))]);
        mono.len() < max
    })?;
    let duration = info.frames as f64 / info.source_rate as f64;
    let (samples, rate) = if target_rate == 0 || target_rate == info.source_rate {
        (mono, info.source_rate)
    } else {
        (resample(&mono, info.source_rate, target_rate), target_rate)
    };
    Ok(Decoded { samples, rate, source_rate: info.source_rate, channels: info.channels, bits: info.bits, duration, meta: info.meta })
}

/// Waveform of the whole file for display: `bins` peaks. `cancelled` is
/// polled so a newer selection can end a long decode. Uses a few KB.
pub fn waveform(path: &Path, bins: usize, cancelled: impl Fn() -> bool) -> Result<Vec<u8>> {
    const BLOCK: usize = 256;
    let mut peaks: Vec<f32> = vec![];
    let (mut cur, mut n) = (0f32, 0usize);
    stream(path, |block, _| {
        for v in block {
            cur = cur.max(v.abs());
            n += 1;
            if n == BLOCK {
                peaks.push(cur);
                (cur, n) = (0.0, 0);
            }
        }
        !cancelled()
    })?;
    anyhow::ensure!(!cancelled(), "cancelled");
    if n > 0 {
        peaks.push(cur);
    }
    Ok(overview(&peaks, bins))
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skipped_reads_and_seeks_from_the_offset() {
        let p = std::env::temp_dir().join(format!("sonem-id3-{}.mp3", std::process::id()));
        let mut data = b"ID3\x03\x00\x00\x00\x00\x01\x02".to_vec(); // 130 byte tag
        data.extend(vec![9u8; 130]);
        data.extend(b"audio");
        std::fs::write(&p, &data).unwrap();
        let mut s = after_id3(&p).unwrap();
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        assert_eq!((t.as_str(), s.byte_len()), ("audio", Some(5)));
        assert_eq!(s.seek(SeekFrom::Start(2)).unwrap(), 2);
        assert_eq!(s.seek(SeekFrom::End(-1)).unwrap(), 4);
        drop(s);
        // A tag that claims more than the file holds is not skipped.
        std::fs::write(&p, &data[..100]).unwrap();
        assert!(after_id3(&p).is_none());
        std::fs::remove_file(p).unwrap();
    }
}
