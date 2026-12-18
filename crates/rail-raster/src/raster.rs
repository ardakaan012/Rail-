//! Raster stage: half-space (edge function) triangle rasterizer working on one
//! framebuffer band. 4-bit sub-pixel precision, exact top-left fill rule,
//! perspective-correct color, depth test, linear fog, optional vision mask.

use crate::framebuffer::Band;
use crate::palette::Palette;
use crate::pipeline::{FrameData, FrameParams, ScreenPoint, ScreenTri, VisibilityMask, TRI_FOG, TRI_VIS_PIXEL};

const SUB_BITS: i64 = 4;
const SUB: i64 = 1 << SUB_BITS;
const SUB_F: f32 = SUB as f32;

/// Rasterize all primitives that touch `band`, then post-process it.
pub fn raster_band(frame: &FrameData, band: &mut Band, palette: Option<&Palette>) {
    let p = &frame.params;
    band.clear(p.clear_color);
    if band.rows() == 0 {
        return;
    }
    let (y0, y1) = (band.y0 as f32, band.y1 as f32);
    let no_vis = VisibilityMask {
        origin: Default::default(),
        dir: Default::default(),
        cos_half_angle: 0.0,
        range: 0.0,
        near_radius: 0.0,
        dim: 1.0,
    };
    let vis = p.visibility.unwrap_or(no_vis);
    for t in &frame.tris {
        if t.maxy < y0 || t.miny >= y1 {
            continue;
        }
        // Monomorphized inner loops: pay for fog / per-pixel vision only where needed.
        match (t.flags & TRI_FOG != 0, t.flags & TRI_VIS_PIXEL != 0) {
            (false, false) => raster_tri::<false, false>(t, band, p, &vis),
            (true, false) => raster_tri::<true, false>(t, band, p, &vis),
            (false, true) => raster_tri::<false, true>(t, band, p, &vis),
            (true, true) => raster_tri::<true, true>(t, band, p, &vis),
        }
    }
    for pt in &frame.points {
        raster_point(pt, band);
    }
    if let Some(pal) = palette {
        pal.apply(band, p.dither);
    }
}

/// Float 0..1 to byte via the 1.5*2^23 trick: one add + mask instead of a
/// saturating float->int conversion.
#[inline(always)]
fn to_byte(c: f32) -> u32 {
    (c.clamp(0.0, 1.0) * 255.0 + 12_582_912.0).to_bits() & 0xff
}

#[inline]
fn top_left_bias(ax: i64, ay: i64, bx: i64, by: i64) -> i64 {
    let dx = bx - ax;
    let dy = by - ay;
    if (dy == 0 && dx > 0) || dy < 0 {
        0
    } else {
        -1
    }
}

const NA: usize = 7; // z, iw, r, g, b, wx, wz

#[inline(always)]
fn raster_tri<const FOG: bool, const VISION: bool>(t: &ScreenTri, band: &mut Band, p: &FrameParams, vis: &VisibilityMask) {
    let v = &t.v;
    let snap = |f: f32| (f * SUB_F).round() as i64;
    let (x0, y0) = (snap(v[0].x), snap(v[0].y));
    let (x1, y1) = (snap(v[1].x), snap(v[1].y));
    let (x2, y2) = (snap(v[2].x), snap(v[2].y));
    let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
    if area <= 0 {
        return;
    }

    let w = band.w as i64;
    let min_px = (x0.min(x1).min(x2) >> SUB_BITS).max(0);
    let max_px = (x0.max(x1).max(x2) >> SUB_BITS).min(w - 1);
    let min_py = (y0.min(y1).min(y2) >> SUB_BITS).max(band.y0 as i64);
    let max_py = (y0.max(y1).max(y2) >> SUB_BITS).min(band.y1 as i64 - 1);
    if min_px > max_px || min_py > max_py {
        return;
    }

    // Edge functions: e0 = v1->v2, e1 = v2->v0, e2 = v0->v1.
    let px = min_px * SUB + SUB / 2;
    let py = min_py * SUB + SUB / 2;
    let ef = |ax: i64, ay: i64, bx: i64, by: i64| (bx - ax) * (py - ay) - (by - ay) * (px - ax);
    let w0s = ef(x1, y1, x2, y2);
    let w1s = ef(x2, y2, x0, y0);
    let w2s = ef(x0, y0, x1, y1);
    let mut w0_row = w0s + top_left_bias(x1, y1, x2, y2);
    let mut w1_row = w1s + top_left_bias(x2, y2, x0, y0);
    let mut w2_row = w2s + top_left_bias(x0, y0, x1, y1);
    let (s0x, s0y) = (-(y2 - y1) * SUB, (x2 - x1) * SUB);
    let (s1x, s1y) = (-(y0 - y2) * SUB, (x0 - x2) * SUB);
    let (s2x, s2y) = (-(y1 - y0) * SUB, (x1 - x0) * SUB);

    // Attribute planes from barycentrics.
    let inv_area = 1.0 / area as f32;
    let b1 = w1s as f32 * inv_area;
    let b2 = w2s as f32 * inv_area;
    let b1dx = s1x as f32 * inv_area;
    let b1dy = s1y as f32 * inv_area;
    let b2dx = s2x as f32 * inv_area;
    let b2dy = s2y as f32 * inv_area;
    let at = |sv: &crate::pipeline::ScreenVert| [sv.z, sv.iw, sv.r, sv.g, sv.b, sv.wx, sv.wz];
    let (a0, a1, a2) = (at(&v[0]), at(&v[1]), at(&v[2]));
    let mut row = [0.0f32; NA];
    let mut dx = [0.0f32; NA];
    let mut dy = [0.0f32; NA];
    let na = if VISION { NA } else { 5 };
    for k in 0..na {
        let d1 = a1[k] - a0[k];
        let d2 = a2[k] - a0[k];
        row[k] = a0[k] + d1 * b1 + d2 * b2;
        dx[k] = d1 * b1dx + d2 * b2dx;
        dy[k] = d1 * b1dy + d2 * b2dy;
    }

    let fog_range = (p.fog_end - p.fog_start).max(1e-3);
    let inv_fog = 1.0 / fog_range;
    let (fr, fg, fb) = (p.fog_color.x, p.fog_color.y, p.fog_color.z);
    let stride = band.w;
    let base_y = band.y0;
    let color = &mut band.color;
    let depth = &mut band.depth;

    for py in min_py..=max_py {
        let (mut e0, mut e1, mut e2) = (w0_row, w1_row, w2_row);
        let mut a = row;
        let off = (py as usize - base_y) * stride;
        let crow = &mut color[off..off + stride];
        let drow = &mut depth[off..off + stride];
        let mut inside_seen = false;
        for x in min_px as usize..=max_px as usize {
            if (e0 | e1 | e2) >= 0 {
                inside_seen = true;
                let z = a[0];
                if z < drow[x] {
                    drow[x] = z;
                    let wv = 1.0 / a[1];
                    let mut r = a[2] * wv;
                    let mut g = a[3] * wv;
                    let mut b = a[4] * wv;
                    if VISION {
                        let wx = a[5] * wv - vis.origin.x;
                        let wz = a[6] * wv - vis.origin.y;
                        let d2 = wx * wx + wz * wz;
                        let visible = d2 <= vis.near_radius * vis.near_radius
                            || (d2 <= vis.range * vis.range
                                && wx * vis.dir.x + wz * vis.dir.y >= vis.cos_half_angle * d2.sqrt());
                        if !visible {
                            r *= vis.dim;
                            g *= vis.dim;
                            b *= vis.dim;
                        }
                    }
                    if FOG {
                        let f = ((wv - p.fog_start) * inv_fog).clamp(0.0, 1.0);
                        r += (fr - r) * f;
                        g += (fg - g) * f;
                        b += (fb - b) * f;
                    }
                    crow[x] = (to_byte(r) << 16) | (to_byte(g) << 8) | to_byte(b);
                }
            } else if inside_seen {
                break; // convex: once we leave, the rest of the row is outside
            }
            e0 += s0x;
            e1 += s1x;
            e2 += s2x;
            for k in 0..na {
                a[k] += dx[k];
            }
        }
        w0_row += s0y;
        w1_row += s1y;
        w2_row += s2y;
        for k in 0..na {
            row[k] += dy[k];
        }
    }
}

fn raster_point(p: &ScreenPoint, band: &mut Band) {
    let x0 = ((p.x - p.half) as i32).max(0);
    let x1 = ((p.x + p.half) as i32).min(band.w as i32 - 1);
    let y0 = ((p.y - p.half) as i32).max(band.y0 as i32);
    let y1 = ((p.y + p.half) as i32).min(band.y1 as i32 - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    for y in y0..=y1 {
        let off = (y as usize - band.y0) * band.w;
        for x in x0 as usize..=x1 as usize {
            if p.z < band.depth[off + x] {
                band.color[off + x] = p.color;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::*;
    use rail_math::{Mat4, Vec3};

    fn setup(w: usize, h: usize) -> (Framebuffer, Renderer, Mat4, Mat4) {
        let fb = Framebuffer::new(w, h, 3);
        let r = Renderer::new(RendererConfig::default());
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, w as f32 / h as f32, 0.05, 100.0);
        (fb, r, view, proj)
    }

    fn params(w: usize, h: usize) -> FrameParams {
        FrameParams { width: w, height: h, clear_color: 0, fog_start: 1000.0, fog_end: 2000.0, ..Default::default() }
    }

    #[test]
    fn cube_covers_center_and_not_corners() {
        let (mut fb, mut r, view, proj) = setup(64, 48);
        r.begin_frame(&view, &proj, params(64, 48));
        r.draw_mesh(&Mesh::color_cube(0.5), &Mat4::IDENTITY, Vec3::ONE, Shading::Unlit);
        r.flush(&mut fb);
        assert_ne!(fb.pixel(32, 24), 0);
        assert_eq!(fb.pixel(0, 0), 0);
        // Exactly the +Z face is visible (6 faces in, 2 tris out after culling).
        assert_eq!(r.stats.tris_out, 2);
        assert_eq!(r.stats.tris_backface, 10); // 4 sides + back face
    }

    #[test]
    fn depth_test_nearest_wins() {
        let (mut fb, mut r, view, proj) = setup(32, 32);
        r.begin_frame(&view, &proj, params(32, 32));
        let far = Mesh::cuboid(Vec3::splat(0.5), Vec3::new(0.0, 0.0, 1.0));
        let near = Mesh::cuboid(Vec3::splat(0.2), Vec3::new(1.0, 0.0, 0.0));
        // Draw near first, then far: depth test must keep near.
        r.draw_mesh(&near, &Mat4::translation(Vec3::new(0.0, 0.0, 1.0)), Vec3::ONE, Shading::Unlit);
        r.draw_mesh(&far, &Mat4::IDENTITY, Vec3::ONE, Shading::Unlit);
        r.flush(&mut fb);
        assert_eq!(fb.pixel(16, 16) >> 16 & 0xff, 255);
    }

    #[test]
    fn near_plane_clipping_keeps_visible_part() {
        // Camera inside a big floor quad: geometry crosses the near plane.
        let (mut fb, mut r, _, proj) = setup(64, 64);
        let view = Mat4::look_at_rh(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.5, -1.0), Vec3::Y);
        r.begin_frame(&view, &proj, params(64, 64));
        let floor = Mesh::grid(200.0, 200.0, 1, 1, Vec3::new(0.0, 1.0, 0.0));
        r.draw_mesh(&floor, &Mat4::IDENTITY, Vec3::ONE, Shading::Unlit);
        r.flush(&mut fb);
        assert!(r.stats.tris_clipped > 0, "{:?}", r.stats);
        assert_ne!(fb.pixel(32, 63), 0, "floor visible at bottom of screen");
        assert_eq!(fb.pixel(32, 0), 0, "sky at top");
        for y in 0..64 {
            for x in 0..64 {
                assert!(fb.depth_at(x, y) >= 0.0);
            }
        }
    }

    #[test]
    fn shared_edges_have_no_gaps_or_overdraw() {
        // Two triangles of a full-screen quad: every pixel drawn exactly once.
        let (mut fb, mut r, _, _) = setup(37, 23);
        let view = Mat4::IDENTITY;
        let proj = Mat4::IDENTITY;
        let mut p = params(37, 23);
        p.clear_color = 0;
        r.begin_frame(&view, &proj, p);
        r.cull_backfaces = false;
        let q = [
            Vec3::new(-1.0, -1.0, 0.5),
            Vec3::new(1.0, -1.0, 0.5),
            Vec3::new(1.0, 1.0, 0.5),
            Vec3::new(-1.0, 1.0, 0.5),
        ];
        r.draw_quad(q, Vec3::ONE, true);
        r.flush(&mut fb);
        for y in 0..23 {
            for x in 0..37 {
                assert_eq!(fb.pixel(x, y), 0xffffff, "gap at {x},{y}");
            }
        }
    }

    #[test]
    fn triangle_classification_matches_per_pixel_reference() {
        let render = |reference: bool| {
            let (mut fb, mut r, _, proj) = setup(160, 90);
            r.reference_shading = reference;
            let view = Mat4::look_at_rh(Vec3::new(0.0, 18.0, 8.0), Vec3::ZERO, Vec3::Y);
            let vision = VisibilityMask {
                origin: rail_math::Vec2::new(1.0, -2.0),
                dir: rail_math::Vec2::new(0.6, -0.8),
                cos_half_angle: 50f32.to_radians().cos(),
                range: 12.0,
                near_radius: 2.5,
                dim: 0.3,
            };
            let p = FrameParams { width: 160, height: 90, clear_color: 0, fog_start: 19.0, fog_end: 40.0, visibility: Some(vision), ..Default::default() };
            r.begin_frame(&view, &proj, p);
            r.draw_mesh(&Mesh::grid(60.0, 60.0, 30, 30, Vec3::splat(0.6)), &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
            for i in 0..20 {
                let a = i as f32 * 0.7;
                let m = Mat4::translation(Vec3::new(a.cos() * (3.0 + i as f32), 1.0, a.sin() * (3.0 + i as f32)));
                r.draw_mesh(&Mesh::color_cube(0.8), &m, Vec3::ONE, Shading::Flat);
            }
            r.flush(&mut fb);
            (0..90).flat_map(|y| (0..160).map(move |x| (x, y))).map(|(x, y)| fb.pixel(x, y)).collect::<Vec<u32>>()
        };
        let fast = render(false);
        let reference = render(true);
        let diff = fast
            .iter()
            .zip(&reference)
            .filter(|(a, b)| {
                let d = |s: u32| ((**a >> s & 0xff) as i32 - (**b >> s & 0xff) as i32).abs();
                d(0) > 1 || d(8) > 1 || d(16) > 1
            })
            .count();
        assert!(diff <= 2, "{diff} pixels differ");
    }

    #[test]
    fn resolution_change_does_not_reallocate() {
        let (mut fb, mut r, view, proj) = setup(128, 96);
        let caps: Vec<usize> = fb.bands().iter().map(|b| b.lock().unwrap().color.capacity()).collect();
        for (w, h) in [(64, 48), (96, 72), (128, 96)] {
            fb.set_size(w, h);
            r.begin_frame(&view, &proj, params(w, h));
            r.draw_mesh(&Mesh::color_cube(0.5), &Mat4::IDENTITY, Vec3::ONE, Shading::Flat);
            r.flush(&mut fb);
        }
        let after: Vec<usize> = fb.bands().iter().map(|b| b.lock().unwrap().color.capacity()).collect();
        assert_eq!(caps, after);
    }
}
