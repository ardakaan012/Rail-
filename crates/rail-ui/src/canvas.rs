//! Minimal HUD drawing on a plain `u32` buffer: rectangles and a 3x5 bitmap
//! font. `TextBuf` formats numbers on the stack (no heap allocation).

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    /// Logical size (what HUD code lays out against).
    pub w: usize,
    pub h: usize,
    /// Physical pixels per logical pixel (integer, >= 1).
    pub scale: i32,
    /// Physical row stride / height.
    pw: usize,
    ph: usize,
    /// Physical clip rectangle (x0, y0, x1, y1).
    clip: (i32, i32, i32, i32),
}

impl<'a> Canvas<'a> {
    /// 1:1 canvas over a `w x h` image.
    pub fn new(px: &'a mut [u32], w: usize, h: usize) -> Self {
        Self { px, w, h, scale: 1, pw: w, ph: h, clip: (0, 0, w as i32, h as i32) }
    }

    /// Canvas whose logical pixels are `scale x scale` physical pixels, so a
    /// HUD laid out for 640x360 stays crisp and readable at 1920x1080.
    pub fn scaled(px: &'a mut [u32], pw: usize, ph: usize, scale: i32) -> Self {
        let s = scale.max(1);
        Self { px, w: pw / s as usize, h: ph / s as usize, scale: s, pw, ph, clip: (0, 0, pw as i32, ph as i32) }
    }

    /// The integer UI scale for an output size: logical height >= 360.
    pub fn ui_scale_for(w: usize, h: usize) -> i32 {
        ((h / 360).min(w / 640)).max(1) as i32
    }

    /// Restrict drawing to a logical rectangle (`None` = whole canvas).
    pub fn set_clip(&mut self, r: Option<(i32, i32, i32, i32)>) {
        let s = self.scale;
        self.clip = match r {
            Some((x, y, w, h)) => ((x * s).max(0), (y * s).max(0), ((x + w) * s).min(self.pw as i32), ((y + h) * s).min(self.ph as i32)),
            None => (0, 0, self.pw as i32, self.ph as i32),
        };
    }

    /// Physical-pixel rectangle fill (no scaling).
    fn fill_phys(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (x0, y0) = (x.max(cx0).max(0) as usize, y.max(cy0).max(0) as usize);
        let x1 = ((x + w).min(cx1).max(0) as usize).min(self.pw);
        let y1 = ((y + h).min(cy1).max(0) as usize).min(self.ph);
        for yy in y0..y1 {
            if x0 < x1 {
                self.px[yy * self.pw + x0..yy * self.pw + x1].fill(color);
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let s = self.scale;
        self.fill_phys(x * s, y * s, w * s, h * s, color);
    }

    /// Darken a rectangle to 50% (cheap translucent panel).
    pub fn shade_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let s = self.scale;
        let (x, y, w, h) = (x * s, y * s, w * s, h * s);
        let (x0, y0) = (x.max(0) as usize, y.max(0) as usize);
        let x1 = ((x + w).max(0) as usize).min(self.pw);
        let y1 = ((y + h).max(0) as usize).min(self.ph);
        for yy in y0..y1 {
            for p in &mut self.px[yy * self.pw + x0.min(x1)..yy * self.pw + x1] {
                *p = (*p >> 1) & 0x007f_7f7f;
            }
        }
    }

    pub fn rect_outline(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        self.fill_rect(x, y, w, 1, color);
        self.fill_rect(x, y + h - 1, w, 1, color);
        self.fill_rect(x, y, 1, h, color);
        self.fill_rect(x + w - 1, y, 1, h, color);
    }

    /// Draw text with the 3x5 font. Returns the x after the last glyph.
    pub fn text(&mut self, x: i32, y: i32, scale: i32, color: u32, s: &str) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            if ch == ' ' {
                cx += 4 * scale;
                continue;
            }
            let g = glyph(fold(ch));
            for row in 0..5 {
                let bits = (g >> ((4 - row) * 3)) & 0b111;
                for col in 0..3 {
                    if bits & (0b100 >> col) != 0 {
                        self.fill_rect(cx + col * scale, y + row * scale, scale, scale, color);
                    }
                }
            }
            cx += 4 * scale;
        }
        cx
    }

    /// Text with a 1px dark drop shadow (readable on any background).
    pub fn text_shadow(&mut self, x: i32, y: i32, scale: i32, color: u32, s: &str) -> i32 {
        self.text(x + 1, y + 1, scale, 0x000000, s);
        self.text(x, y, scale, color, s)
    }

    /// 1-pixel (logical) line (Bresenham), clipped to the canvas.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        // Bounded: lines far off-canvas are not walked forever.
        for _ in 0..4096 {
            if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
                let s = self.scale;
                self.fill_phys(x * s, y * s, s, s, color);
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn text_width(s: &str, scale: i32) -> i32 {
        s.chars().count() as i32 * 4 * scale - scale
    }
}

/// Fixed-capacity stack string for HUD text (`core::fmt::Write`, no heap).
pub struct TextBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Default for TextBuf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> TextBuf<N> {
    pub const fn new() -> Self {
        Self { buf: [0; N], len: 0 }
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
    pub fn as_str(&self) -> &str {
        // Only ASCII/UTF-8 from `write_str` is ever stored, truncated at char boundaries.
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> core::fmt::Write for TextBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for ch in s.chars() {
            let mut tmp = [0u8; 4];
            let enc = ch.encode_utf8(&mut tmp).as_bytes();
            if self.len + enc.len() > N {
                return Ok(()); // truncate silently
            }
            self.buf[self.len..self.len + enc.len()].copy_from_slice(enc);
            self.len += enc.len();
        }
        Ok(())
    }
}

/// 3x5 bitmap of an ASCII character (15 bits, row-major, MSB = top-left).
/// Map a character to the font's ASCII set (Turkish / accented letters to
/// their base letter); anything else becomes '?'.
pub fn fold(c: char) -> u8 {
    match c {
        'ç' | 'Ç' => b'C',
        'ş' | 'Ş' => b'S',
        'ğ' | 'Ğ' => b'G',
        'ü' | 'Ü' | 'ú' | 'ù' | 'û' => b'U',
        'ö' | 'Ö' | 'ó' | 'ò' | 'ô' => b'O',
        'ı' | 'İ' | 'í' | 'ì' | 'î' => b'I',
        'á' | 'à' | 'â' | 'ä' | 'Ä' => b'A',
        'é' | 'è' | 'ê' | 'ë' | 'ə' | 'Ə' => b'E',
        c if c.is_ascii() => c as u8,
        _ => b'?',
    }
}

pub fn glyph(c: u8) -> u16 {
    match c.to_ascii_uppercase() {
        b'0' => 0b111_101_101_101_111,
        b'1' => 0b010_110_010_010_111,
        b'2' => 0b111_001_111_100_111,
        b'3' => 0b111_001_111_001_111,
        b'4' => 0b101_101_111_001_001,
        b'5' => 0b111_100_111_001_111,
        b'6' => 0b111_100_111_101_111,
        b'7' => 0b111_001_001_010_010,
        b'8' => 0b111_101_111_101_111,
        b'9' => 0b111_101_111_001_111,
        b'A' => 0b010_101_111_101_101,
        b'B' => 0b110_101_110_101_110,
        b'C' => 0b011_100_100_100_011,
        b'D' => 0b110_101_101_101_110,
        b'E' => 0b111_100_110_100_111,
        b'F' => 0b111_100_110_100_100,
        b'G' => 0b011_100_101_101_011,
        b'H' => 0b101_101_111_101_101,
        b'I' => 0b111_010_010_010_111,
        b'J' => 0b001_001_001_101_010,
        b'K' => 0b101_110_100_110_101,
        b'L' => 0b100_100_100_100_111,
        b'M' => 0b101_111_111_101_101,
        b'N' => 0b110_101_101_101_101,
        b'O' => 0b010_101_101_101_010,
        b'P' => 0b110_101_110_100_100,
        b'Q' => 0b010_101_101_110_011,
        b'R' => 0b110_101_110_101_101,
        b'S' => 0b011_100_010_001_110,
        b'T' => 0b111_010_010_010_010,
        b'U' => 0b101_101_101_101_111,
        b'V' => 0b101_101_101_101_010,
        b'W' => 0b101_101_111_111_101,
        b'X' => 0b101_101_010_101_101,
        b'Y' => 0b101_101_010_010_010,
        b'Z' => 0b111_001_010_100_111,
        b':' => 0b000_010_000_010_000,
        b'.' => 0b000_000_000_000_010,
        b',' => 0b000_000_000_010_100,
        b'-' => 0b000_000_111_000_000,
        b'+' => 0b000_010_111_010_000,
        b'=' => 0b000_111_000_111_000,
        b'/' => 0b001_001_010_100_100,
        b'%' => 0b101_001_010_100_101,
        b'!' => 0b010_010_010_000_010,
        b'?' => 0b111_001_010_000_010,
        b'(' => 0b001_010_010_010_001,
        b')' => 0b100_010_010_010_100,
        b'[' => 0b011_010_010_010_011,
        b']' => 0b110_010_010_010_110,
        b'<' => 0b001_010_100_010_001,
        b'>' => 0b100_010_001_010_100,
        b'_' => 0b000_000_000_000_111,
        b'#' => 0b101_111_101_111_101,
        b'\'' => 0b010_010_000_000_000,
        b'$' => 0b011_110_010_011_110,
        b'{' => 0b011_010_110_010_011,
        b'}' => 0b110_010_011_010_110,
        b'"' => 0b101_101_000_000_000,
        b'*' => 0b000_101_010_101_000,
        b'&' => 0b010_101_010_101_011,
        b'@' => 0b111_101_111_100_111,
        b';' => 0b000_010_000_010_100,
        b'|' => 0b010_010_010_010_010,
        b'\\' => 0b100_100_010_001_001,
        b'^' => 0b010_101_000_000_000,
        b'~' => 0b000_011_110_000_000,
        b'`' => 0b100_010_000_000_000,
        _ => 0b111_111_111_111_111,
    }
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    #[test]
    fn scaled_canvas_maps_logical_to_physical() {
        let mut px = vec![0u32; 1920 * 1080];
        assert_eq!(Canvas::ui_scale_for(1920, 1080), 3);
        assert_eq!(Canvas::ui_scale_for(640, 360), 1);
        assert_eq!(Canvas::ui_scale_for(1600, 900), 2);
        let mut c = Canvas::scaled(&mut px, 1920, 1080, 3);
        assert_eq!((c.w, c.h), (640, 360));
        c.fill_rect(10, 10, 2, 1, 7);
        c.line(0, 0, 0, 0, 9);
        assert_eq!(px[30 * 1920 + 30], 7);
        assert_eq!(px[32 * 1920 + 35], 7);
        assert_eq!(px[33 * 1920 + 30], 0);
        assert_eq!(px[2 * 1920 + 2], 9);
    }
}
