//! Small drag chip (waveform + name length bar) encoded as PNG for the
//! Windows shell drag image. The shell composites it, so it follows the
//! cursor without lag or wobble.

pub const W: usize = 120;
pub const H: usize = 28;

pub fn chip(peaks: &[u8]) -> Vec<u8> {
    let mut px = vec![0u8; W * H * 4];
    let mut put = |x: usize, y: usize, c: [u8; 4]| {
        let i = (y * W + x) * 4;
        px[i..i + 4].copy_from_slice(&c);
    };
    // Rounded dark card.
    for y in 0..H {
        for x in 0..W {
            let r = 6.0;
            let dx = (x as f32 + 0.5).min(W as f32 - x as f32 - 0.5);
            let dy = (y as f32 + 0.5).min(H as f32 - y as f32 - 0.5);
            let inside = if dx < r && dy < r { ((r - dx).powi(2) + (r - dy).powi(2)).sqrt() <= r } else { true };
            if inside {
                put(x, y, [16, 28, 40, 225]);
            }
        }
    }
    // Waveform in mint.
    let mid = H as f32 / 2.0;
    for x in 4..W - 4 {
        let i = (x - 4) * peaks.len().max(1) / (W - 8);
        let v = peaks.get(i).copied().unwrap_or(0) as f32 / 255.0;
        let h = (v * (mid - 4.0)).max(0.5);
        let (a, b) = ((mid - h) as usize, (mid + h).ceil() as usize);
        for y in a..b.min(H) {
            put(x, y, [110, 231, 200, 255]);
        }
    }
    png(&px, W as u32, H as u32)
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, ty: &[u8], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut c = ty.to_vec();
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend(crc32(&c).to_be_bytes());
}

/// Minimal RGBA PNG with stored (uncompressed) deflate blocks.
pub fn png(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgba.len() + h as usize);
    for row in rgba.chunks(w as usize * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    for (i, block) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(last as u8);
        z.extend((block.len() as u16).to_le_bytes());
        z.extend((!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
