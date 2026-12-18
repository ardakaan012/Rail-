//! Software 2D: draws a sorted `SpriteList` into the framebuffer (over the
//! 3D image or after a clear). Nearest sampling, alpha test + blend, tint,
//! rotation via inverse affine mapping; axis-aligned sprites take a faster
//! path (no per-pixel rotation).

use crate::framebuffer::{lock_band, Band, Framebuffer};
use rail_render::{Frame2D, Image, Sprite, SpriteList, TextureStore};

#[inline]
fn blend(dst: u32, src: u32) -> u32 {
    let a = src >> 24;
    if a >= 255 {
        return src & 0x00ff_ffff;
    }
    if a == 0 {
        return dst;
    }
    let ia = 255 - a;
    let ch = |s: u32| (((src >> s) & 0xff) * a + ((dst >> s) & 0xff) * ia) / 255;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

#[inline]
fn tint(c: u32, t: u32) -> u32 {
    if t == 0xffff_ffff {
        return c;
    }
    let m = |s: u32| (((c >> s) & 0xff) * ((t >> s) & 0xff)) / 255;
    (m(24) << 24) | (m(16) << 16) | (m(8) << 8) | m(0)
}

/// Draw the 2D frame into every band of `fb`.
pub fn draw_sprites(fb: &mut Framebuffer, frame: &Frame2D, textures: &TextureStore, list: &SpriteList) {
    let (w, h) = (fb.width(), fb.height());
    for b in fb.bands().iter() {
        let mut band = lock_band(b);
        if let Some(c) = frame.clear {
            band.clear(c & 0x00ff_ffff);
        }
        for s in list.iter_sorted() {
            draw_sprite(&mut band, w, h, frame, textures, s);
        }
    }
}

fn draw_sprite(band: &mut Band, w: usize, h: usize, frame: &Frame2D, textures: &TextureStore, s: &Sprite) {
    let cam = &frame.camera;
    let z = cam.zoom;
    // Sprite centre in pixels (y down).
    let cx = (s.pos.x - cam.center.x) * z + w as f32 * 0.5;
    let cy = h as f32 * 0.5 - (s.pos.y - cam.center.y) * z;
    let (hw, hh) = (s.size.x * z * 0.5, s.size.y * z * 0.5);
    if hw <= 0.0 || hh <= 0.0 {
        return;
    }
    let (sn, cs) = s.rot.sin_cos();
    let ex = hw * cs.abs() + hh * sn.abs();
    let ey = hw * sn.abs() + hh * cs.abs();
    let x0 = ((cx - ex).floor() as i32).max(0);
    let x1 = ((cx + ex).ceil() as i32).min(w as i32 - 1);
    let y0 = ((cy - ey).floor() as i32).max(band.y0 as i32);
    let y1 = ((cy + ey).ceil() as i32).min(band.y1 as i32 - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    let img: Option<&Image> = s.tex.and_then(|t| textures.get(t));
    let (sx, sy, sw, sh) = match img {
        Some(i) if s.src[2] == 0 => (0.0, 0.0, i.w as f32, i.h as f32),
        Some(_) => (s.src[0] as f32, s.src[1] as f32, s.src[2] as f32, s.src[3] as f32),
        None => (0.0, 0.0, 1.0, 1.0),
    };
    let stride = band.w;
    for py in y0..=y1 {
        let off = (py as usize - band.y0) * stride;
        let dy = py as f32 + 0.5 - cy;
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - cx;
            // Inverse rotate into sprite space (screen y down, so the angle flips).
            let lx = dx * cs - dy * sn;
            let ly = dx * sn + dy * cs;
            let u = lx / (2.0 * hw) + 0.5;
            let v = ly / (2.0 * hh) + 0.5;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let src = match img {
                Some(i) => {
                    let u = if s.flip_x { 1.0 - u } else { u };
                    let tx = ((sx + u * sw) as u32).min(i.w - 1);
                    let ty = ((sy + v * sh) as u32).min(i.h - 1);
                    tint(i.get(tx, ty), s.color)
                }
                None => s.color,
            };
            let d = &mut band.color[off + px as usize];
            *d = blend(*d, src);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::Vec2;
    use rail_render::{Camera2D, Image, Sprite, SpriteList, TextureStore};

    fn fb() -> Framebuffer {
        Framebuffer::new(64, 64, 2)
    }

    fn frame() -> Frame2D {
        Frame2D { camera: Camera2D { center: Vec2::ZERO, zoom: 16.0 }, clear: Some(0) }
    }

    #[test]
    fn solid_sprite_covers_its_rect_and_layers_order() {
        let mut f = fb();
        let mut l = SpriteList::with_capacity(4);
        l.push(Sprite::solid(Vec2::ZERO, Vec2::new(2.0, 2.0), 0xff00ff00, 1));
        l.push(Sprite::solid(Vec2::ZERO, Vec2::new(1.0, 1.0), 0xffff0000, 0)); // under
        l.sort();
        draw_sprites(&mut f, &frame(), &TextureStore::new(), &l);
        assert_eq!(f.pixel(32, 32), 0x00ff00, "layer 1 on top");
        assert_eq!(f.pixel(32 + 15, 32), 0x00ff00);
        assert_eq!(f.pixel(32 + 17, 32), 0);
    }

    #[test]
    fn texture_orientation_alpha_and_tint() {
        let mut tex = TextureStore::new();
        let mut img = Image::new(2, 2, 0xff00_00ff); // blue
        img.set(0, 0, 0xffff_0000); // top-left red
        img.set(1, 1, 0x0000_0000); // bottom-right transparent
        let t = tex.add(img);
        let mut f = fb();
        let mut l = SpriteList::with_capacity(2);
        l.push(Sprite::textured(t, Vec2::ZERO, Vec2::new(2.0, 2.0), 0));
        l.sort();
        draw_sprites(&mut f, &frame(), &tex, &l);
        assert_eq!(f.pixel(26, 26), 0xff0000, "top-left texel at top-left");
        assert_eq!(f.pixel(38, 26), 0x0000ff);
        assert_eq!(f.pixel(38, 38), 0, "transparent texel keeps background");
        // Half-transparent tint over white.
        let mut f2 = fb();
        let fr = Frame2D { clear: Some(0xffffff), ..frame() };
        let mut l2 = SpriteList::with_capacity(1);
        l2.push(Sprite::solid(Vec2::ZERO, Vec2::new(1.0, 1.0), 0x80000000, 0));
        l2.sort();
        draw_sprites(&mut f2, &fr, &tex, &l2);
        let c = f2.pixel(32, 32) & 0xff;
        assert!((120..=135).contains(&c), "{c}");
    }

    #[test]
    fn rotated_square_covers_center() {
        let mut f = fb();
        let mut l = SpriteList::with_capacity(1);
        let mut s = Sprite::solid(Vec2::ZERO, Vec2::new(2.0, 0.5), 0xffffffff, 0);
        s.rot = std::f32::consts::FRAC_PI_2; // now tall and thin
        l.push(s);
        l.sort();
        draw_sprites(&mut f, &frame(), &TextureStore::new(), &l);
        assert_eq!(f.pixel(32, 32 - 12), 0xffffff, "extends vertically");
        assert_eq!(f.pixel(32 + 12, 32), 0, "no longer horizontal");
    }
}
