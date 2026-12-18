//! WAV (RIFF) importer: PCM 8/16/24/32-bit and IEEE float 32/64, any
//! channel count, `WAVE_FORMAT_EXTENSIBLE`. Samples become interleaved f32.
//! (Ogg Vorbis needs a full codec and is not included; convert to WAV.)

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub channels: u16,
    /// Interleaved, -1..1.
    pub samples: Vec<f32>,
}

impl Sound {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
    pub fn duration_secs(&self) -> f32 {
        self.frames() as f32 / self.rate.max(1) as f32
    }
}

pub fn decode(d: &[u8]) -> Result<Sound, String> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return Err("wav: not a RIFF/WAVE file".into());
    }
    let mut p = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let len = u32::from_le_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
        let body = &d[p + 8..(p + 8 + len).min(d.len())];
        match id {
            b"fmt " => {
                if body.len() < 16 {
                    return Err("wav: short fmt chunk".into());
                }
                let mut tag = u16::from_le_bytes([body[0], body[1]]);
                let ch = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if tag == 0xFFFE && body.len() >= 26 {
                    tag = u16::from_le_bytes([body[24], body[25]]);
                }
                fmt = Some((tag, ch, rate, bits));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        p += 8 + len + (len & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or("wav: missing fmt chunk")?;
    let data = data.ok_or("wav: missing data chunk")?;
    if channels == 0 || rate == 0 {
        return Err("wav: zero channels or rate".into());
    }
    let samples: Vec<f32> = match (tag, bits) {
        (1, 8) => data.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
        (1, 16) => data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect(),
        (1, 24) => data.chunks_exact(3).map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0).collect(),
        (1, 32) => data.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0).collect(),
        (3, 32) => data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
        (3, 64) => data.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap_or([0; 8])) as f32).collect(),
        _ => return Err(format!("wav: unsupported format tag {tag} with {bits} bits")),
    };
    Ok(Sound { rate, channels, samples })
}

/// Encode 16-bit PCM WAV (tools, tests, recordings).
pub fn encode_pcm16(s: &Sound) -> Vec<u8> {
    let n = s.samples.len() * 2;
    let mut o = Vec::with_capacity(44 + n);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n as u32).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&s.channels.to_le_bytes());
    o.extend_from_slice(&s.rate.to_le_bytes());
    o.extend_from_slice(&(s.rate * s.channels as u32 * 2).to_le_bytes());
    o.extend_from_slice(&(s.channels * 2).to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&(n as u32).to_le_bytes());
    for &v in &s.samples {
        o.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    o
}

pub fn load(path: &str) -> Result<Sound, String> {
    let d = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    decode(&d).map_err(|e| format!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_round_trip() {
        let s = Sound { rate: 22050, channels: 2, samples: (0..200).map(|i| ((i as f32) * 0.1).sin() * 0.8).collect() };
        let back = decode(&encode_pcm16(&s)).unwrap();
        assert_eq!((back.rate, back.channels, back.frames()), (22050, 2, 100));
        for (a, b) in s.samples.iter().zip(&back.samples) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn float_and_24bit_and_odd_chunks() {
        // Build a float32 mono file with an odd-sized LIST chunk before data.
        let mut d = Vec::new();
        d.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&3u16.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&8000u32.to_le_bytes());
        d.extend_from_slice(&32000u32.to_le_bytes());
        d.extend_from_slice(&4u16.to_le_bytes());
        d.extend_from_slice(&32u16.to_le_bytes());
        d.extend_from_slice(b"LIST\x03\0\0\0abc\0");
        d.extend_from_slice(b"data\x08\0\0\0");
        d.extend_from_slice(&0.5f32.to_le_bytes());
        d.extend_from_slice(&(-1.0f32).to_le_bytes());
        let s = decode(&d).unwrap();
        assert_eq!(s.samples, vec![0.5, -1.0]);
        // 24-bit: 0x400000 = 0.5
        let mut e = d.clone();
        e[20] = 1;
        e[34] = 24;
        let n = e.len();
        e.truncate(n - 8);
        e.extend_from_slice(&[0, 0, 0x40, 0, 0, 0xC0, 0, 0]);
        let s = decode(&e).unwrap();
        assert_eq!(&s.samples[..2], &[0.5, -0.5]);
        assert!(decode(b"RIFF\0\0\0\0WAVE").is_err());
    }
}
