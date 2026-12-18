//! Backend-neutral 2D rendering: images/textures, sprites, a 2D camera,
//! sorted sprite batches, tilemaps and bitmap-font text.
//!
//! World space is y-up; the camera maps world units to pixels with `zoom`.
//! `SpriteList::sort` orders by (layer, texture) so GPU backends can batch
//! consecutive sprites sharing a texture; the software backend draws in
//! that order.

use rail_math::Vec2;

/// RGBA image, `0xAARRGGBB` per pixel, row 0 at the top.
#[derive(Clone, Debug, Default)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

impl Image {
    pub fn new(w: u32, h: u32, fill: u32) -> Self {
        Self { w, h, px: vec![fill; (w * h) as usize] }
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> u32 {
        self.px[(y * self.w + x) as usize]
    }

    #[inline]
    pub fn set(&mut self, x: u32, y: u32, c: u32) {
        let i = (y * self.w + x) as usize;
        self.px[i] = c;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureHandle(pub u32);

#[derive(Default)]
pub struct TextureStore {
    images: Vec<Image>,
    versions: Vec<u32>,
}

impl TextureStore {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, img: Image) -> TextureHandle {
        self.images.push(img);
        self.versions.push(0);
        TextureHandle((self.images.len() - 1) as u32)
    }
    pub fn get(&self, h: TextureHandle) -> Option<&Image> {
        self.images.get(h.0 as usize)
    }
    /// Mutable access; bumps the version (GPU re-upload).
    pub fn get_mut(&mut self, h: TextureHandle) -> Option<&mut Image> {
        let v = self.versions.get_mut(h.0 as usize)?;
        *v = v.wrapping_add(1);
        self.images.get_mut(h.0 as usize)
    }
    pub fn version(&self, h: TextureHandle) -> u32 {
        self.versions.get(h.0 as usize).copied().unwrap_or(0)
    }
    pub fn len(&self) -> usize {
        self.images.len()
    }
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
}

/// One textured (or solid) quad.
#[derive(Clone, Copy, Debug)]
pub struct Sprite {
    /// `None` draws a solid rectangle in `color`.
    pub tex: Option<TextureHandle>,
    /// Source rectangle in texels (x, y, w, h); w == 0 means the whole texture.
    pub src: [u16; 4],
    /// Centre in world units.
    pub pos: Vec2,
    /// Size in world units.
    pub size: Vec2,
    /// Rotation in radians (counter-clockwise).
    pub rot: f32,
    /// Tint `0xAARRGGBB` (alpha multiplies texture alpha).
    pub color: u32,
    pub layer: i16,
    pub flip_x: bool,
}

impl Sprite {
    pub fn solid(pos: Vec2, size: Vec2, color: u32, layer: i16) -> Self {
        Self { tex: None, src: [0; 4], pos, size, rot: 0.0, color, layer, flip_x: false }
    }
    pub fn textured(tex: TextureHandle, pos: Vec2, size: Vec2, layer: i16) -> Self {
        Self { tex: Some(tex), src: [0; 4], pos, size, rot: 0.0, color: 0xffff_ffff, layer, flip_x: false }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Camera2D {
    pub center: Vec2,
    /// Pixels per world unit.
    pub zoom: f32,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self { center: Vec2::ZERO, zoom: 32.0 }
    }
}

impl Camera2D {
    /// Visible world rectangle (min, max) for a `w x h` pixel target.
    pub fn view_rect(&self, w: usize, h: usize) -> (Vec2, Vec2) {
        let hw = w as f32 * 0.5 / self.zoom;
        let hh = h as f32 * 0.5 / self.zoom;
        (Vec2::new(self.center.x - hw, self.center.y - hh), Vec2::new(self.center.x + hw, self.center.y + hh))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Frame2D {
    pub camera: Camera2D,
    /// Clear to this color first; `None` draws over the existing image (UI over 3D).
    pub clear: Option<u32>,
}

/// Fixed-capacity sprite list with a sort index (no per-frame allocation).
pub struct SpriteList {
    items: Vec<Sprite>,
    order: Vec<u32>,
    pub dropped: u32,
}

impl SpriteList {
    pub fn with_capacity(cap: usize) -> Self {
        Self { items: Vec::with_capacity(cap), order: Vec::with_capacity(cap), dropped: 0 }
    }
    pub fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.dropped = 0;
    }
    pub fn push(&mut self, s: Sprite) {
        if self.items.len() < self.items.capacity() {
            self.order.push(self.items.len() as u32);
            self.items.push(s);
        } else {
            self.dropped += 1;
        }
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// Sort for drawing: by layer, then texture (stable for equal keys).
    pub fn sort(&mut self) {
        let items = &self.items;
        self.order.sort_by_key(|&i| {
            let s = &items[i as usize];
            (s.layer, s.tex.map_or(u32::MAX, |t| t.0), i)
        });
    }
    /// Sprites in draw order (call `sort` first).
    pub fn iter_sorted(&self) -> impl Iterator<Item = &Sprite> {
        self.order.iter().map(|&i| &self.items[i as usize])
    }
    /// Number of texture switches in draw order (= GPU batches).
    pub fn batches(&self) -> usize {
        let mut n = 0;
        let mut last: Option<Option<TextureHandle>> = None;
        for s in self.iter_sorted() {
            if last != Some(s.tex) {
                n += 1;
                last = Some(s.tex);
            }
        }
        n
    }

    /// Text with a bitmap font; `pos` is the top-left of the first glyph,
    /// `scale` is world units per font pixel.
    pub fn text(&mut self, font: &BitmapFont, s: &str, pos: Vec2, scale: f32, color: u32, layer: i16) {
        let (gw, gh) = (font.glyph_w as f32 * scale, font.glyph_h as f32 * scale);
        let mut x = pos.x;
        for ch in s.bytes() {
            if let Some(src) = font.glyph_src(ch) {
                self.push(Sprite {
                    tex: Some(font.tex),
                    src,
                    pos: Vec2::new(x + gw * 0.5, pos.y - gh * 0.5),
                    size: Vec2::new(gw, gh),
                    rot: 0.0,
                    color,
                    layer,
                    flip_x: false,
                });
            }
            x += gw + scale;
        }
    }
}

/// Fixed-cell bitmap font in a texture atlas (ASCII 32..127, 16 per row).
#[derive(Clone, Copy, Debug)]
pub struct BitmapFont {
    pub tex: TextureHandle,
    pub glyph_w: u16,
    pub glyph_h: u16,
}

impl BitmapFont {
    pub fn glyph_src(&self, ch: u8) -> Option<[u16; 4]> {
        if ch == b' ' || !(32..128).contains(&ch) {
            return None;
        }
        let i = (ch - 32) as u16;
        Some([(i % 16) * self.glyph_w, (i / 16) * self.glyph_h, self.glyph_w, self.glyph_h])
    }

    /// Build the atlas image from 3x5 glyph bitmaps (`glyph(ch) -> 15 bits`).
    pub fn atlas_from_3x5(glyph: impl Fn(u8) -> u16) -> Image {
        let (gw, gh) = (3u32, 5u32);
        let mut img = Image::new(16 * gw, 6 * gh, 0);
        for ch in 33u8..127 {
            let g = glyph(ch);
            let i = (ch - 32) as u32;
            let (ox, oy) = ((i % 16) * gw, (i / 16) * gh);
            for row in 0..5u32 {
                let bits = (g >> ((4 - row) * 3)) & 0b111;
                for col in 0..3u32 {
                    if bits & (0b100 >> col) != 0 {
                        img.set(ox + col, oy + row, 0xffff_ffff);
                    }
                }
            }
        }
        img
    }
}

/// Grid of tiles from an atlas. Tile value 0 = empty, n = atlas tile n-1.
#[derive(Clone, Debug)]
pub struct TileMap {
    pub w: u32,
    pub h: u32,
    pub tiles: Vec<u16>,
    /// World size of one tile.
    pub tile_size: f32,
    /// World position of the bottom-left corner of tile (0, h-1) — i.e. row 0 is the top row.
    pub origin: Vec2,
    pub atlas: TextureHandle,
    pub atlas_cols: u16,
    pub tile_px: u16,
    pub layer: i16,
}

impl TileMap {
    pub fn get(&self, x: i32, y: i32) -> u16 {
        if x < 0 || y < 0 || x as u32 >= self.w || y as u32 >= self.h {
            return 0;
        }
        self.tiles[(y as u32 * self.w + x as u32) as usize]
    }

    /// World-space centre of tile (x, y) (row 0 = top).
    pub fn tile_center(&self, x: u32, y: u32) -> Vec2 {
        Vec2::new(
            self.origin.x + (x as f32 + 0.5) * self.tile_size,
            self.origin.y + ((self.h - 1 - y) as f32 + 0.5) * self.tile_size,
        )
    }

    /// Emit sprites for non-empty tiles inside the camera view. Returns count.
    pub fn emit(&self, cam: &Camera2D, w: usize, h: usize, out: &mut SpriteList) -> usize {
        let (lo, hi) = cam.view_rect(w, h);
        let ts = self.tile_size;
        let x0 = (((lo.x - self.origin.x) / ts).floor() as i32).max(0);
        let x1 = (((hi.x - self.origin.x) / ts).ceil() as i32).min(self.w as i32 - 1);
        let r0 = (((lo.y - self.origin.y) / ts).floor() as i32).max(0); // rows from the bottom
        let r1 = (((hi.y - self.origin.y) / ts).ceil() as i32).min(self.h as i32 - 1);
        let mut n = 0;
        for rb in r0..=r1 {
            let y = self.h as i32 - 1 - rb;
            for x in x0..=x1 {
                let t = self.get(x, y);
                if t == 0 {
                    continue;
                }
                let i = t - 1;
                let src = [(i % self.atlas_cols) * self.tile_px, (i / self.atlas_cols) * self.tile_px, self.tile_px, self.tile_px];
                out.push(Sprite {
                    tex: Some(self.atlas),
                    src,
                    pos: self.tile_center(x as u32, y as u32),
                    size: Vec2::new(ts, ts),
                    rot: 0.0,
                    color: 0xffff_ffff,
                    layer: self.layer,
                    flip_x: false,
                });
                n += 1;
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_batches_by_layer_then_texture() {
        let mut l = SpriteList::with_capacity(8);
        let (a, b) = (TextureHandle(0), TextureHandle(1));
        l.push(Sprite::textured(b, Vec2::ZERO, Vec2::new(1.0, 1.0), 0));
        l.push(Sprite::textured(a, Vec2::ZERO, Vec2::new(1.0, 1.0), 0));
        l.push(Sprite::textured(b, Vec2::ZERO, Vec2::new(1.0, 1.0), 0));
        l.push(Sprite::solid(Vec2::ZERO, Vec2::new(1.0, 1.0), 0xff00ff00, -1));
        l.sort();
        let order: Vec<_> = l.iter_sorted().map(|s| (s.layer, s.tex)).collect();
        assert_eq!(order, vec![(-1, None), (0, Some(a)), (0, Some(b)), (0, Some(b))]);
        assert_eq!(l.batches(), 3);
        for _ in 0..20 {
            l.push(Sprite::solid(Vec2::ZERO, Vec2::new(1.0, 1.0), 0, 0));
        }
        assert_eq!(l.len(), 8);
        assert_eq!(l.dropped, 16);
    }

    #[test]
    fn tilemap_emits_only_visible_tiles() {
        let tm = TileMap {
            w: 100,
            h: 10,
            tiles: vec![1; 1000],
            tile_size: 1.0,
            origin: Vec2::ZERO,
            atlas: TextureHandle(0),
            atlas_cols: 4,
            tile_px: 8,
            layer: 0,
        };
        let cam = Camera2D { center: Vec2::new(5.0, 5.0), zoom: 32.0 };
        let mut l = SpriteList::with_capacity(4096);
        let n = tm.emit(&cam, 320, 180, &mut l);
        // 10 x 5.6 tiles visible (+ partial edges), far fewer than 1000.
        assert!(n > 40 && n < 120, "{n}");
        assert_eq!(tm.tile_center(0, 9), Vec2::new(0.5, 0.5), "row 9 is the bottom row");
    }

    #[test]
    fn text_emits_one_sprite_per_visible_glyph() {
        let font = BitmapFont { tex: TextureHandle(0), glyph_w: 3, glyph_h: 5 };
        let mut l = SpriteList::with_capacity(16);
        l.text(&font, "HI 2", Vec2::ZERO, 1.0, 0xffffffff, 5);
        assert_eq!(l.len(), 3);
        assert_eq!(font.glyph_src(b'!'), Some([3, 0, 3, 5]));
    }
}
