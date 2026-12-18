//! Optional fixed palette with 4x4 ordered (Bayer) dithering.
//! A 32x32x32 lookup table maps 15-bit color to a palette index: one table
//! read per pixel, built once at startup.

use crate::framebuffer::Band;

pub struct Palette {
    colors: Vec<u32>,
    lut: Vec<u8>,
}

const BAYER4: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

impl Palette {
    /// Build from up to 256 `0xRRGGBB` colors.
    pub fn new(colors: &[u32]) -> Self {
        assert!(!colors.is_empty() && colors.len() <= 256);
        let mut lut = vec![0u8; 32 * 32 * 32];
        for r in 0..32u32 {
            for g in 0..32u32 {
                for b in 0..32u32 {
                    let (rr, gg, bb) = ((r << 3 | r >> 2) as i32, (g << 3 | g >> 2) as i32, (b << 3 | b >> 2) as i32);
                    let mut best = 0;
                    let mut best_d = i32::MAX;
                    for (i, &c) in colors.iter().enumerate() {
                        let dr = rr - ((c >> 16) & 0xff) as i32;
                        let dg = gg - ((c >> 8) & 0xff) as i32;
                        let db = bb - (c & 0xff) as i32;
                        // Perceptual-ish weights.
                        let d = 3 * dr * dr + 4 * dg * dg + 2 * db * db;
                        if d < best_d {
                            best_d = d;
                            best = i;
                        }
                    }
                    lut[((r << 10) | (g << 5) | b) as usize] = best as u8;
                }
            }
        }
        Self { colors: colors.to_vec(), lut }
    }

    /// A muted 32-color palette suited to low-poly scenes.
    pub fn default_32() -> Self {
        Self::new(&[
            0x0b0d10, 0x1b1f24, 0x2c3238, 0x454c53, 0x666e75, 0x8f979c, 0xbcc3c6, 0xeef0f0,
            0x2a1a14, 0x4d2f22, 0x7a4a2e, 0xa8713f, 0xd6a35c, 0xf2d48c, 0x3b0f12, 0x6e1419,
            0xa31d22, 0xd8352f, 0xf2735a, 0x14301c, 0x235232, 0x3d7a43, 0x6aa35a, 0xa8cf7c,
            0x122a3f, 0x1f4a6b, 0x2f7299, 0x55a3c7, 0x9fd2e6, 0x3d2a52, 0x6b4a80, 0xc9b458,
        ])
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    pub fn apply(&self, band: &mut Band, dither: bool) {
        let w = band.w;
        for row in 0..band.rows() {
            let y = band.y0 + row;
            let px = &mut band.color[row * w..row * w + w];
            for (x, c) in px.iter_mut().enumerate() {
                let (mut r, mut g, mut b) = ((*c >> 16 & 0xff) as i32, (*c >> 8 & 0xff) as i32, (*c & 0xff) as i32);
                if dither {
                    // One 5-bit step is 8 levels; spread the threshold over it.
                    let d = BAYER4[(y & 3) * 4 + (x & 3)] / 2 - 4;
                    r = (r + d).clamp(0, 255);
                    g = (g + d).clamp(0, 255);
                    b = (b + d).clamp(0, 255);
                }
                let idx = ((r as usize >> 3) << 10) | ((g as usize >> 3) << 5) | (b as usize >> 3);
                *c = self.colors[self.lut[idx] as usize];
            }
        }
    }
}
