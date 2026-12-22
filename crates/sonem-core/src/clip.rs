//! Cutting a part out of a sound file, fast and without loss. A WAV's samples
//! are copied byte for byte; anything else is decoded from just before the
//! part on and written as WAV, so nothing is compressed a second time.

use crate::decode;
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error as SymErr,
    formats::{SeekMode, SeekTo}, units::Time,
};

/// Where clips go unless the user chose another folder. Projects keep pointing
/// at them, so this is not a temporary place.
pub fn default_dir() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    let music = home.join("Music");
    if music.is_dir() { music } else { home }.join("Sonem Clips")
}

/// The file a cut from `a` to `b` seconds is stored in: the same cut of the same
/// file always has the same name, another file with the same name does not.
pub fn target(src: &Path, a: f64, b: f64, dir: &Path) -> PathBuf {
    let mtime = src.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
    let id = format!("{}|{mtime}|{a:.6}|{b:.6}", src.display()).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3));
    let stem: String = src.file_stem().unwrap_or_default().to_string_lossy().chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).take(80).collect();
    // No colons in file names: 1m05.20s
    let t = |s: f64| if s >= 60.0 { format!("{}m{:05.2}", (s / 60.0) as u32, s % 60.0) } else { format!("{s:.2}") };
    dir.join(format!("{} [{}-{}] {:04x}.wav", stem.trim(), t(a), t(b), id as u16))
}

/// Cut `a`..`b` seconds out of `src` into `dir`. Returns the file, and whether it was made just now.
pub fn cut(src: &Path, a: f64, b: f64, dir: &Path) -> Result<(PathBuf, bool)> {
    ensure!(a.is_finite() && b.is_finite() && a >= 0.0 && b - a >= 0.001, "nothing selected");
    let out = target(src, a, b, dir);
    if out.metadata().is_ok_and(|m| m.len() > 44) {
        return Ok((out, false));
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot use the folder {}", dir.display()))?;
    // Under another name first, so that a half-written clip is never picked up.
    let tmp = out.with_extension(format!("{}.part", std::process::id()));
    let made = match cut_wav(src, a, b, &tmp) {
        Ok(true) => Ok(()),
        Ok(false) => cut_any(src, a, b, &tmp),
        Err(e) => Err(e),
    }
    .and_then(|_| Ok(std::fs::rename(&tmp, &out)?));
    if let Err(e) = made {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok((out, true))
}

fn header(w: &mut impl Write, fmt: &[u8], data: u64) -> Result<()> {
    let pad = fmt.len() as u64 % 2;
    let riff = 4 + 8 + fmt.len() as u64 + pad + 8 + data + data % 2;
    ensure!(riff <= u32::MAX as u64, "the selection is too long for a WAV file");
    w.write_all(b"RIFF")?;
    w.write_all(&(riff as u32).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&(fmt.len() as u32).to_le_bytes())?;
    w.write_all(fmt)?;
    w.write_all(&[0][..pad as usize])?;
    w.write_all(b"data")?;
    w.write_all(&(data as u32).to_le_bytes())?;
    Ok(())
}

/// Copy samples of an uncompressed WAV as they are. False when `src` is not one.
fn cut_wav(src: &Path, a: f64, b: f64, out: &Path) -> Result<bool> {
    let mut f = File::open(src)?;
    let len = f.metadata()?.len();
    let mut h = [0u8; 12];
    if f.read_exact(&mut h).is_err() || &h[..4] != b"RIFF" || &h[8..] != b"WAVE" {
        return Ok(false);
    }
    let (mut fmt, mut at) = (Vec::new(), 12u64);
    let (start, size) = loop {
        let mut c = [0u8; 8];
        f.seek(SeekFrom::Start(at))?;
        if f.read_exact(&mut c).is_err() {
            return Ok(false);
        }
        let n = u32::from_le_bytes(c[4..].try_into().unwrap()) as u64;
        match &c[..4] {
            b"fmt " if (16..=256).contains(&n) => {
                fmt = vec![0; n as usize];
                if f.read_exact(&mut fmt).is_err() {
                    return Ok(false);
                }
            }
            // Some writers leave the size at 0 or too large.
            b"data" => break (at + 8, if n == 0 { len - at - 8 } else { n.min(len - at - 8) }),
            _ => {}
        }
        at += 8 + n + n % 2;
    };
    if fmt.is_empty() {
        return Ok(false);
    }
    let u16_at = |i: usize| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
    let (tag, ch, align, bits) = (u16_at(0), u16_at(2), u16_at(12) as u64, u16_at(14));
    let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
    // PCM, float, or either of them in the long form.
    let plain = matches!(tag, 1 | 3) || (tag == 0xFFFE && fmt.len() >= 40 && matches!(u16_at(24), 1 | 3));
    if !plain || rate == 0 || ch == 0 || align != ch as u64 * (bits as u64).div_ceil(8) {
        return Ok(false);
    }
    let frames = size / align;
    let first = ((a * rate as f64).round() as u64).min(frames);
    let last = ((b * rate as f64).round() as u64).min(frames);
    ensure!(last > first, "the selection is past the end of the file");
    let n = (last - first) * align;
    let mut w = BufWriter::new(File::create(out)?);
    header(&mut w, &fmt, n)?;
    f.seek(SeekFrom::Start(start + first * align))?;
    ensure!(std::io::copy(&mut f.take(n), &mut w)? == n, "the file ended early");
    w.write_all(&[0][..(n % 2) as usize])?;
    w.flush()?;
    Ok(true)
}

enum Buf {
    Int(SampleBuffer<i32>),
    Float(SampleBuffer<f32>),
}

/// Decode the part and write it with the source's own depth, or as float when
/// the source is lossy (its peaks may go over full scale).
fn cut_any(src: &Path, a: f64, b: f64, out: &Path) -> Result<()> {
    let mut format = decode::probe(src)?.format;
    let track = format.default_track().ok_or_else(|| anyhow!("no audio track"))?.clone();
    let mut dec = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
    let rate = track.codec_params.sample_rate.filter(|r| *r > 0).ok_or_else(|| anyhow!("unknown sample rate"))?;
    let bits = track.codec_params.bits_per_sample.filter(|b| (1..=32).contains(b)).map(|b| b.div_ceil(8).max(2) * 8);
    let (first, last) = ((a * rate as f64).round() as u64, (b * rate as f64).round() as u64);
    // Start a little early: MP3 frames lean on the ones before them.
    let early = (a - 0.25).max(0.0);
    let to = SeekTo::Time { time: Time::from(early), track_id: Some(track.id) };
    if early > 0.0 && format.seek(SeekMode::Accurate, to).is_err() {
        // This format cannot jump: read it from the start.
        format = decode::probe(src)?.format;
    }
    dec.reset();
    let mut w = BufWriter::with_capacity(1 << 18, File::create(out)?);
    let (mut channels, mut written, mut buf) = (0usize, 0u64, None::<Buf>);
    let mut bytes: Vec<u8> = vec![];
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(_) => break,
        };
        if packet.track_id() != track.id {
            continue;
        }
        let tb = track.codec_params.time_base;
        let ts = match tb {
            Some(t) if t.numer != 1 || t.denom != rate => {
                let t = t.calc_time(packet.ts());
                ((t.seconds as f64 + t.frac) * rate as f64).round() as u64
            }
            _ => packet.ts(),
        };
        if ts >= last {
            break;
        }
        let d = match dec.decode(&packet) {
            Ok(d) if d.frames() > 0 => d,
            Ok(_) | Err(SymErr::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let spec = *d.spec();
        let ch = spec.channels.count().max(1);
        if channels == 0 {
            channels = ch;
            let (tag, depth) = bits.map_or((3u16, 32u16), |b| (1, b as u16));
            let align = (ch * depth as usize / 8) as u16;
            let mut fmt = vec![];
            fmt.extend(tag.to_le_bytes());
            fmt.extend((ch as u16).to_le_bytes());
            fmt.extend(rate.to_le_bytes());
            fmt.extend((rate * align as u32).to_le_bytes());
            fmt.extend(align.to_le_bytes());
            fmt.extend(depth.to_le_bytes());
            header(&mut w, &fmt, 0)?; // sizes follow at the end
        } else if ch != channels {
            continue;
        }
        let n = d.frames() as u64;
        let (from, till) = (first.saturating_sub(ts).min(n) as usize * ch, (last - ts).min(n) as usize * ch);
        if from >= till {
            continue;
        }
        let cap = d.capacity() as u64;
        bytes.clear();
        if let Some(bits) = bits {
            if !matches!(&buf, Some(Buf::Int(b)) if b.capacity() >= cap as usize * ch) {
                buf = Some(Buf::Int(SampleBuffer::new(cap, spec)));
            }
            let Some(Buf::Int(sb)) = &mut buf else { unreachable!() };
            sb.copy_interleaved_ref(d);
            let skip = 4 - bits as usize / 8; // samples sit at the top of the 32 bits
            for s in &sb.samples()[from..till] {
                bytes.extend(&s.to_le_bytes()[skip..]);
            }
        } else {
            if !matches!(&buf, Some(Buf::Float(b)) if b.capacity() >= cap as usize * ch) {
                buf = Some(Buf::Float(SampleBuffer::new(cap, spec)));
            }
            let Some(Buf::Float(sb)) = &mut buf else { unreachable!() };
            sb.copy_interleaved_ref(d);
            for s in &sb.samples()[from..till] {
                bytes.extend(if s.is_finite() { *s } else { 0.0 }.to_le_bytes());
            }
        }
        w.write_all(&bytes)?;
        written += bytes.len() as u64;
    }
    if written == 0 {
        bail!("no sound could be read in the selection");
    }
    ensure!(written + 40 <= u32::MAX as u64, "the selection is too long for a WAV file");
    if written % 2 == 1 {
        w.write_all(&[0])?;
    }
    let mut f = w.into_inner().map_err(|e| anyhow!("{e}"))?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&((36 + written + written % 2) as u32).to_le_bytes())?;
    f.seek(SeekFrom::Start(40))?;
    f.write_all(&(written as u32).to_le_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sonem-clip-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn wav_part_is_bit_identical() {
        let d = dir("wav");
        // 3 seconds of 24-bit stereo with a chunk before and after the samples.
        let data: Vec<u8> = (0..1000u32 * 3 * 6).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let mut fmt = vec![1, 0, 2, 0];
        fmt.extend(1000u32.to_le_bytes());
        fmt.extend(6000u32.to_le_bytes());
        fmt.extend([6, 0, 24, 0]);
        let mut v = b"RIFF\0\0\0\0WAVEjunk\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        v.extend(&fmt);
        v.extend(b"data");
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(&data);
        v.extend(b"LIST\x02\0\0\0ab");
        let src = d.join("a: b.wav".replace(':', "_"));
        std::fs::write(&src, v).unwrap();
        let (out, new) = cut(&src, 0.5, 1.25, &d).unwrap();
        let got = std::fs::read(&out).unwrap();
        assert!(new && got[20..36] == fmt[..] && got[44..] == data[500 * 6..1250 * 6]);
        assert_eq!(u32::from_le_bytes(got[4..8].try_into().unwrap()) as usize + 8, got.len());
        assert!(!cut(&src, 0.5, 1.25, &d).unwrap().1, "made once");
        // Past the end is cut at the end; wholly past it, or empty, is refused and leaves nothing.
        assert_eq!(std::fs::read(cut(&src, 2.5, 9.0, &d).unwrap().0).unwrap().len(), 44 + 500 * 6);
        let n = || std::fs::read_dir(&d).unwrap().count();
        let before = n();
        for (a, b) in [(5.0, 6.0), (1.0, 1.0), (f64::NAN, 1.0), (2.0, 1.0)] {
            assert!(cut(&src, a, b, &d).is_err());
        }
        std::fs::write(d.join("bad.wav"), b"RIFF0000WAVEfmt ").unwrap();
        assert!(cut(&d.join("bad.wav"), 0.0, 1.0, &d).is_err());
        assert_eq!(n(), before + 1);
        std::fs::remove_dir_all(d).unwrap();
    }
}
