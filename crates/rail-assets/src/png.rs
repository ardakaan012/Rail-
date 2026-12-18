//! Dependency-free PNG writer (stored/uncompressed deflate) and decoder
//! (all color types, bit depths 1-16, Adam7, tRNS). Load/screenshot time
//! only; both allocate.

use crate::inflate::zlib_decompress;
use rail_render::Image;
use std::io::{self, Write};

fn crc32(data: &[u8], mut crc: u32) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(ty);
    out.extend_from_slice(data);
    let crc = crc32(data, crc32(ty, 0xFFFF_FFFF)) ^ 0xFFFF_FFFF;
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Encode a `0x00RRGGBB` buffer as PNG bytes.
pub fn encode(buf: &[u32], w: usize, h: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0);
        for &p in &buf[y * w..(y + 1) * w] {
            raw.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    let z = zlib_stored(&raw);

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Wrap bytes in a zlib stream made of stored (uncompressed) blocks.
pub(crate) fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    if raw.is_empty() {
        z.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        let len = c.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&crate::inflate::adler32(raw).to_be_bytes());
    z
}

/// Decode PNG bytes into a `0xAARRGGBB` image.
pub fn decode(data: &[u8]) -> Result<Image, String> {
    if data.len() < 8 || data[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err("png: bad signature".into());
    }
    let mut p = 8;
    let (mut w, mut h, mut depth, mut ctype, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut idat = Vec::new();
    let mut plte: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut seen_ihdr = false;
    loop {
        if p + 12 > data.len() {
            return Err("png: truncated chunk".into());
        }
        let len = u32::from_be_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize;
        let ty = &data[p + 4..p + 8];
        let body = data.get(p + 8..p + 8 + len).ok_or("png: truncated chunk")?;
        let crc = data.get(p + 8 + len..p + 12 + len).ok_or("png: truncated chunk")?;
        if crc32(body, crc32(ty, 0xFFFF_FFFF)) ^ 0xFFFF_FFFF != u32::from_be_bytes([crc[0], crc[1], crc[2], crc[3]]) {
            return Err(format!("png: CRC mismatch in {} chunk", String::from_utf8_lossy(ty)));
        }
        match ty {
            b"IHDR" => {
                if len != 13 {
                    return Err("png: bad IHDR".into());
                }
                w = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                h = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                depth = body[8];
                ctype = body[9];
                interlace = body[12];
                seen_ihdr = true;
            }
            b"PLTE" => plte = body.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => trns = body.to_vec(),
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        p += 12 + len;
    }
    if !seen_ihdr || w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err("png: missing or invalid IHDR".into());
    }
    let channels: usize = match ctype {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err(format!("png: bad color type {ctype}")),
    };
    let ok_depth = match ctype {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => matches!(depth, 8 | 16),
    };
    if !ok_depth {
        return Err(format!("png: bad bit depth {depth} for color type {ctype}"));
    }
    if ctype == 3 && plte.is_empty() {
        return Err("png: palette image without PLTE".into());
    }
    let raw = zlib_decompress(&idat)?;
    let bits_pp = channels * depth as usize;
    let bpp = bits_pp.div_ceil(8).max(1);
    let mut img = Image::new(w, h, 0);
    // Transparent key for gray / RGB.
    let key16 = |i: usize| trns.get(i * 2..i * 2 + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let sample = |row: &[u8], x: usize, c: usize| -> u16 {
        let d = depth as usize;
        if d == 16 {
            let i = (x * channels + c) * 2;
            u16::from_be_bytes([row[i], row[i + 1]])
        } else if d == 8 {
            row[x * channels + c] as u16
        } else {
            let bit = (x * channels + c) * d;
            ((row[bit / 8] >> (8 - d - bit % 8)) & ((1 << d) - 1) as u8) as u16
        }
    };
    let to8 = |v: u16| -> u32 {
        match depth {
            16 => (v >> 8) as u32,
            8 => v as u32,
            4 => v as u32 * 17,
            2 => v as u32 * 85,
            _ => v as u32 * 255,
        }
    };
    let mut put = |row: &[u8], rw: usize, place: &mut dyn FnMut(usize) -> (u32, u32)| {
        for x in 0..rw {
            let argb = match ctype {
                0 => {
                    let g = sample(row, x, 0);
                    let a = if key16(0) == Some(g) { 0 } else { 255 };
                    let v = to8(g);
                    a << 24 | v << 16 | v << 8 | v
                }
                2 => {
                    let (r, g, b) = (sample(row, x, 0), sample(row, x, 1), sample(row, x, 2));
                    let a = if key16(0) == Some(r) && key16(1) == Some(g) && key16(2) == Some(b) { 0 } else { 255 };
                    a << 24 | to8(r) << 16 | to8(g) << 8 | to8(b)
                }
                3 => {
                    let i = sample(row, x, 0) as usize;
                    let c = plte.get(i).copied().unwrap_or([0, 0, 0]);
                    let a = trns.get(i).copied().unwrap_or(255) as u32;
                    a << 24 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
                }
                4 => {
                    let v = to8(sample(row, x, 0));
                    to8(sample(row, x, 1)) << 24 | v << 16 | v << 8 | v
                }
                _ => {
                    to8(sample(row, x, 3)) << 24 | to8(sample(row, x, 0)) << 16 | to8(sample(row, x, 1)) << 8 | to8(sample(row, x, 2))
                }
            };
            let (px, py) = place(x);
            img.px[(py * w + px) as usize] = argb;
        }
    };
    // Passes: (x0, y0, dx, dy). Non-interlaced = one full pass.
    const ADAM7: [(u32, u32, u32, u32); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];
    let passes: &[(u32, u32, u32, u32)] = if interlace == 1 { &ADAM7 } else { &[(0, 0, 1, 1)] };
    let mut off = 0usize;
    for &(x0, y0, dx, dy) in passes {
        if x0 >= w || y0 >= h {
            continue;
        }
        let pw = ((w - x0).div_ceil(dx)) as usize;
        let ph = ((h - y0).div_ceil(dy)) as usize;
        let stride = (pw * bits_pp).div_ceil(8);
        let mut prev = vec![0u8; stride];
        let mut cur = vec![0u8; stride];
        for py in 0..ph {
            let f = *raw.get(off).ok_or("png: image data too short")?;
            let src = raw.get(off + 1..off + 1 + stride).ok_or("png: image data too short")?;
            off += 1 + stride;
            for i in 0..stride {
                let a = if i >= bpp { cur[i - bpp] } else { 0 } as i16;
                let b = prev[i] as i16;
                let c = if i >= bpp { prev[i - bpp] } else { 0 } as i16;
                let pred = match f {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => (a + b) / 2,
                    4 => {
                        let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                    _ => return Err(format!("png: bad filter type {f}")),
                };
                cur[i] = src[i].wrapping_add(pred as u8);
            }
            let yy = y0 + py as u32 * dy;
            put(&cur, pw, &mut |x| (x0 + x as u32 * dx, yy));
            std::mem::swap(&mut prev, &mut cur);
        }
    }
    Ok(img)
}

/// Read and decode a PNG file.
pub fn load(path: &str) -> Result<Image, String> {
    let d = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    decode(&d).map_err(|e| format!("{path}: {e}"))
}

pub fn write(path: &str, buf: &[u32], w: usize, h: usize) -> io::Result<()> {
    std::fs::File::create(path)?.write_all(&encode(buf, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(img: &Image, x: u32, y: u32) -> [u32; 4] {
        let p = img.px[(y * img.w + x) as usize];
        [p >> 16 & 255, p >> 8 & 255, p & 255, p >> 24]
    }

    #[test]
    fn round_trip_own_writer() {
        let buf: Vec<u32> = (0..37 * 23u32).map(|i| i.wrapping_mul(2654435761) & 0xffffff).collect();
        let img = decode(&encode(&buf, 37, 23)).unwrap();
        assert_eq!((img.w, img.h), (37, 23));
        for (a, b) in buf.iter().zip(&img.px) {
            assert_eq!(*a | 0xff00_0000, *b);
        }
    }

    // Test images written by Python's zlib at level 9 with all five filter
    // types (row y uses filter y % 5) and two IDAT chunks.
    #[test]
    fn decodes_rgba_rgb_with_all_filters() {
        for (file, alpha) in [(&include_bytes!("../testdata/rgba.png")[..], true), (&include_bytes!("../testdata/rgb.png")[..], false)] {
            let img = decode(file).unwrap();
            assert_eq!((img.w, img.h), (13, 11));
            for y in 0..11 {
                for x in 0..13 {
                    let want = [(x * 19 + y * 7) & 255, (x * x + y * 3) & 255, (y * 23) & 255, if alpha { (255 - x * 9) & 255 } else { 255 }];
                    assert_eq!(rgb(&img, x, y), want, "{x},{y}");
                }
            }
        }
    }

    #[test]
    fn decodes_palette_and_gray16() {
        let img = decode(include_bytes!("../testdata/pal4.png")).unwrap();
        for y in 0..11u32 {
            for x in 0..13u32 {
                let i = (x + y) % 16;
                let a = [0, 128].get(i as usize).copied().unwrap_or(255);
                assert_eq!(rgb(&img, x, y), [i * 16, 255 - i * 16, (i * 40) & 255, a]);
            }
        }
        let img = decode(include_bytes!("../testdata/gray16.png")).unwrap();
        let v = ((3 * 5000 + 2 * 300) >> 8) & 255;
        assert_eq!(rgb(&img, 3, 2), [v, v, v, 255]);
    }

    #[test]
    fn rejects_corruption() {
        let mut d = include_bytes!("../testdata/rgb.png").to_vec();
        d[40] ^= 0x55;
        assert!(decode(&d).is_err());
        assert!(decode(b"not a png").is_err());
    }

    #[test]
    fn crc_known_value() {
        assert_eq!(super::crc32(b"IEND", 0xFFFF_FFFF) ^ 0xFFFF_FFFF, 0xAE42_6082);
    }
}
