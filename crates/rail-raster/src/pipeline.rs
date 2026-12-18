//! Geometry stage: transform, light, cull, clip, project into a fixed-capacity
//! screen-triangle buffer. The raster stage (see `raster.rs`) consumes it per band.

use crate::framebuffer::{lock_band, Framebuffer};
pub use rail_render::{Mesh, Shading, VisibilityMask};
use crate::palette::Palette;
use crate::raster::raster_band;
use rail_math::{Mat4, Vec3, Vec4};

/// One projected vertex. Color and world-xz are pre-multiplied by `iw` (1/w)
/// for perspective-correct interpolation.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenVert {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub iw: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub wx: f32,
    pub wz: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenTri {
    pub v: [ScreenVert; 3],
    pub miny: f32,
    pub maxy: f32,
    /// Per-triangle shading classification (see `TRI_*`), computed once in
    /// the geometry stage so the per-pixel loop can skip work.
    pub flags: u8,
}

/// Some pixel may be past `fog_start`.
pub const TRI_FOG: u8 = 1;
/// Straddles the vision cone edge: test per pixel.
pub const TRI_VIS_PIXEL: u8 = 2;
/// Entirely outside the vision cone: dim the whole triangle.
pub const TRI_DIMMED: u8 = 4;

#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub half: f32,
    pub color: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameParams {
    pub width: usize,
    pub height: usize,
    pub clear_color: u32,
    pub fog_color: Vec3,
    pub fog_start: f32,
    pub fog_end: f32,
    pub visibility: Option<VisibilityMask>,
    pub dither: bool,
}

impl Default for FrameParams {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            clear_color: 0x0010_1418,
            fog_color: Vec3::new(0.06, 0.08, 0.09),
            fog_start: 20.0,
            fog_end: 60.0,
            visibility: None,
            dither: false,
        }
    }
}

/// Everything the raster stage needs for one frame. Fixed capacity.
pub struct FrameData {
    pub tris: Vec<ScreenTri>,
    pub points: Vec<ScreenPoint>,
    pub params: FrameParams,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    pub meshes: u32,
    pub meshes_culled: u32,
    pub tris_in: u32,
    pub tris_backface: u32,
    pub tris_clipped: u32,
    pub tris_out: u32,
    pub tris_dropped: u32,
    pub points: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct RendererConfig {
    pub max_tris: usize,
    pub max_points: usize,
    pub max_mesh_verts: usize,
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self { max_tris: 32 * 1024, max_points: 4096, max_mesh_verts: 16 * 1024 }
    }
}

#[derive(Clone, Copy, Default)]
struct ClipVert {
    pos: Vec4,
    col: Vec3,
    world: Vec3,
}

impl ClipVert {
    #[inline]
    fn lerp(a: &ClipVert, b: &ClipVert, t: f32) -> ClipVert {
        ClipVert {
            pos: a.pos.lerp(b.pos, t),
            col: a.col.lerp(b.col, t),
            world: a.world.lerp(b.world, t),
        }
    }
}

/// Guard band: geometry is only clipped against the sides beyond this many
/// screen widths; inside it the rasterizer's bbox clamp handles it.
const GUARD: f32 = 2.0;

pub struct Renderer {
    pub frame: FrameData,
    pub stats: RenderStats,
    pub light_dir: Vec3,
    pub light_color: Vec3,
    pub ambient: Vec3,
    pub cull_backfaces: bool,
    pub palette: Option<Palette>,
    /// Debug/reference: disable per-triangle classification (always shade per pixel).
    pub reference_shading: bool,
    clip: Vec<ClipVert>,
    view_proj: Mat4,
    planes: [Vec4; 6],
    proj_y: f32,
    cfg: RendererConfig,
}

impl Renderer {
    pub fn new(cfg: RendererConfig) -> Self {
        Self {
            frame: FrameData {
                tris: Vec::with_capacity(cfg.max_tris),
                points: Vec::with_capacity(cfg.max_points),
                params: FrameParams::default(),
            },
            stats: RenderStats::default(),
            light_dir: Vec3::new(0.4, 0.8, 0.3).normalize(),
            light_color: Vec3::splat(0.85),
            ambient: Vec3::splat(0.25),
            cull_backfaces: true,
            palette: None,
            reference_shading: false,
            clip: Vec::with_capacity(cfg.max_mesh_verts),
            view_proj: Mat4::IDENTITY,
            planes: [Vec4::ZERO; 6],
            proj_y: 1.0,
            cfg,
        }
    }

    pub fn config(&self) -> RendererConfig {
        self.cfg
    }

    /// Start a frame. `params.width/height` must match the framebuffer's active size.
    pub fn begin_frame(&mut self, view: &Mat4, proj: &Mat4, params: FrameParams) {
        self.frame.tris.clear();
        self.frame.points.clear();
        self.frame.params = params;
        self.stats = RenderStats::default();
        self.view_proj = *proj * *view;
        self.proj_y = proj.at(1, 1);
        let m = &self.view_proj;
        let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let raw = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2];
        for (p, r) in self.planes.iter_mut().zip(raw) {
            let l = r.xyz().length().max(1e-8);
            *p = r * (1.0 / l);
        }
    }

    #[inline]
    fn sphere_visible(&self, c: Vec3, r: f32) -> bool {
        self.planes.iter().all(|p| p.xyz().dot(c) + p.w >= -r)
    }

    /// Submit a mesh. `tint` multiplies vertex colors.
    pub fn draw_mesh(&mut self, mesh: &Mesh, model: &Mat4, tint: Vec3, shading: Shading) {
        self.stats.meshes += 1;
        let scale = model.cols[0]
            .xyz()
            .length()
            .max(model.cols[1].xyz().length())
            .max(model.cols[2].xyz().length());
        let c = model.transform_point(mesh.bounds_center);
        if !self.sphere_visible(c, mesh.bounds_radius * scale) {
            self.stats.meshes_culled += 1;
            return;
        }
        if mesh.vertices.len() > self.clip.capacity() {
            // Fixed budget: refuse instead of growing.
            self.stats.tris_dropped += mesh.tri_count() as u32;
            return;
        }
        let nmat = if shading == Shading::Vertex { model.inverse().transpose() } else { Mat4::IDENTITY };
        let vp = self.view_proj;
        self.clip.clear();
        for v in &mesh.vertices {
            let world = model.transform_point(v.pos);
            let mut col = v.color.mul_elem(tint);
            if shading == Shading::Vertex {
                let n = nmat.transform_vector(v.normal).normalize_or_zero();
                col = col.mul_elem(self.ambient + self.light_color * n.dot(self.light_dir).max(0.0));
            }
            self.clip.push(ClipVert { pos: vp.mul_vec4(world.extend(1.0)), col, world });
        }
        let clip = std::mem::take(&mut self.clip);
        for t in mesh.indices.chunks_exact(3) {
            self.stats.tris_in += 1;
            let mut a = clip[t[0] as usize];
            let mut b = clip[t[1] as usize];
            let mut c = clip[t[2] as usize];
            if shading == Shading::Flat {
                let n = (b.world - a.world).cross(c.world - a.world).normalize_or_zero();
                let l = self.ambient + self.light_color * n.dot(self.light_dir).max(0.0);
                a.col = a.col.mul_elem(l);
                b.col = b.col.mul_elem(l);
                c.col = c.col.mul_elem(l);
            }
            self.emit_tri(&a, &b, &c, self.cull_backfaces);
        }
        self.clip = clip;
    }

    /// Unlit world-space quad (decals, effects). Optionally two-sided.
    pub fn draw_quad(&mut self, p: [Vec3; 4], color: Vec3, two_sided: bool) {
        let vp = self.view_proj;
        let cv = |w: Vec3| ClipVert { pos: vp.mul_vec4(w.extend(1.0)), col: color, world: w };
        let (a, b, c, d) = (cv(p[0]), cv(p[1]), cv(p[2]), cv(p[3]));
        self.stats.tris_in += 2;
        self.emit_tri(&a, &b, &c, !two_sided);
        self.emit_tri(&a, &c, &d, !two_sided);
    }

    /// Screen-aligned square particle of `world_size` meters.
    pub fn draw_point(&mut self, p: Vec3, world_size: f32, color: Vec3) {
        if self.frame.points.len() >= self.frame.points.capacity() {
            return;
        }
        let c = self.view_proj.mul_vec4(p.extend(1.0));
        if c.w < 0.05 || c.z < 0.0 || c.z > c.w || c.x.abs() > c.w || c.y.abs() > c.w {
            return;
        }
        let iw = 1.0 / c.w;
        let fw = self.frame.params.width as f32;
        let fh = self.frame.params.height as f32;
        let half = (world_size * self.proj_y * fh * 0.25 * iw).clamp(0.5, 6.0);
        self.frame.points.push(ScreenPoint {
            x: (c.x * iw * 0.5 + 0.5) * fw,
            y: (0.5 - c.y * iw * 0.5) * fh,
            z: c.z * iw,
            half,
            color: pack_rgb(color),
        });
        self.stats.points += 1;
    }

    fn emit_tri(&mut self, a: &ClipVert, b: &ClipVert, c: &ClipVert, cull: bool) {
        let oa = outcode(&a.pos);
        let ob = outcode(&b.pos);
        let oc = outcode(&c.pos);
        if oa & ob & oc & FRUSTUM_BITS != 0 {
            return; // fully outside one frustum plane
        }
        if (oa | ob | oc) & NEEDS_CLIP == 0 {
            let sa = self.project(a);
            let sb = self.project(b);
            let sc = self.project(c);
            self.push_screen_tri(sa, sb, sc, cull);
            return;
        }
        // Sutherland-Hodgman against near + guard-band sides, fixed arrays.
        self.stats.tris_clipped += 1;
        let mut buf_a = [ClipVert::default(); 9];
        let mut buf_b = [ClipVert::default(); 9];
        buf_a[0] = *a;
        buf_a[1] = *b;
        buf_a[2] = *c;
        let mut n = 3;
        for plane in 0..5 {
            n = clip_poly(&buf_a, n, &mut buf_b, plane);
            if n < 3 {
                return;
            }
            buf_a[..n].copy_from_slice(&buf_b[..n]);
        }
        let s0 = self.project(&buf_a[0]);
        let mut prev = self.project(&buf_a[1]);
        for v in buf_a.iter().take(n).skip(2) {
            let cur = self.project(v);
            self.push_screen_tri(s0, prev, cur, cull);
            prev = cur;
        }
    }

    #[inline]
    fn project(&self, v: &ClipVert) -> ScreenVert {
        let iw = 1.0 / v.pos.w;
        let fw = self.frame.params.width as f32;
        let fh = self.frame.params.height as f32;
        ScreenVert {
            x: (v.pos.x * iw * 0.5 + 0.5) * fw,
            y: (0.5 - v.pos.y * iw * 0.5) * fh,
            z: v.pos.z * iw,
            iw,
            r: v.col.x * iw,
            g: v.col.y * iw,
            b: v.col.z * iw,
            wx: v.world.x * iw,
            wz: v.world.z * iw,
        }
    }

    #[inline]
    fn push_screen_tri(&mut self, a: ScreenVert, b: ScreenVert, c: ScreenVert, cull: bool) {
        // With y pointing down, counter-clockwise (front) faces have negative area.
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area.abs() < 1e-6 {
            return;
        }
        let v = if area < 0.0 {
            [a, c, b]
        } else {
            if cull {
                self.stats.tris_backface += 1;
                return;
            }
            [a, b, c]
        };
        if self.frame.tris.len() >= self.frame.tris.capacity() {
            self.stats.tris_dropped += 1;
            return;
        }
        let miny = a.y.min(b.y).min(c.y);
        let maxy = a.y.max(b.y).max(c.y);
        let flags = self.classify(&v);
        let mut v = v;
        if flags & TRI_DIMMED != 0 {
            // Fold the dimming into the vertex colors: free per pixel.
            let d = self.frame.params.visibility.map_or(1.0, |m| m.dim);
            for sv in &mut v {
                sv.r *= d;
                sv.g *= d;
                sv.b *= d;
            }
        }
        self.frame.tris.push(ScreenTri { v, miny, maxy, flags });
        self.stats.tris_out += 1;
    }

    /// Decide fog / vision handling for a whole triangle.
    #[inline]
    fn classify(&self, v: &[ScreenVert; 3]) -> u8 {
        let p = &self.frame.params;
        if self.reference_shading {
            return TRI_FOG | if p.visibility.is_some() { TRI_VIS_PIXEL } else { 0 };
        }
        let min_iw = v[0].iw.min(v[1].iw).min(v[2].iw);
        let mut f = if 1.0 / min_iw > p.fog_start { TRI_FOG } else { 0 };
        if let Some(vis) = &p.visibility {
            // Cone = disk(range) ∩ two half-planes (half angle < 90°), plus the near disk.
            let d = vis.dir;
            let cs = vis.cos_half_angle.clamp(-1.0, 1.0);
            let sn = (1.0 - cs * cs).sqrt();
            let el = (d.x * cs - d.y * sn, d.x * sn + d.y * cs);
            let er = (d.x * cs + d.y * sn, -d.x * sn + d.y * cs);
            let out_normal = |e: (f32, f32)| {
                let n = (-e.1, e.0);
                if n.0 * d.x + n.1 * d.y > 0.0 {
                    (-n.0, -n.1)
                } else {
                    n
                }
            };
            let (nl, nr) = (out_normal(el), out_normal(er));
            let (mut inside_all, mut near_all, mut far_all) = (true, true, true);
            let mut out_plane = [true; 2];
            for sv in v {
                let w = 1.0 / sv.iw;
                let x = sv.wx * w - vis.origin.x;
                let z = sv.wz * w - vis.origin.y;
                let d2 = x * x + z * z;
                let len = d2.sqrt();
                inside_all &= d2 <= vis.range * vis.range && x * d.x + z * d.y >= cs * len;
                near_all &= d2 <= vis.near_radius * vis.near_radius;
                far_all &= len > vis.range;
                // Beyond a wedge edge by more than the near radius: can't touch either region.
                out_plane[0] &= x * nl.0 + z * nl.1 > vis.near_radius;
                out_plane[1] &= x * nr.0 + z * nr.1 > vis.near_radius;
            }
            if inside_all || near_all {
                // Fully visible: nothing to do per pixel.
            } else if out_plane[0] || out_plane[1] || (far_all && self.tri_far_from_origin(v, vis)) {
                f |= TRI_DIMMED;
            } else {
                f |= TRI_VIS_PIXEL;
            }
        }
        f
    }

    /// Conservative: the triangle's bounding circle misses the vision disk.
    fn tri_far_from_origin(&self, v: &[ScreenVert; 3], vis: &VisibilityMask) -> bool {
        let pts = v.map(|sv| {
            let w = 1.0 / sv.iw;
            (sv.wx * w - vis.origin.x, sv.wz * w - vis.origin.y)
        });
        let cx = (pts[0].0 + pts[1].0 + pts[2].0) / 3.0;
        let cz = (pts[0].1 + pts[1].1 + pts[2].1) / 3.0;
        let r = pts.iter().map(|p| ((p.0 - cx).powi(2) + (p.1 - cz).powi(2)).sqrt()).fold(0.0, f32::max);
        (cx * cx + cz * cz).sqrt() - r > vis.range
    }

    /// Rasterize the frame on the calling thread.
    pub fn flush(&mut self, fb: &mut Framebuffer) {
        debug_assert_eq!(fb.width(), self.frame.params.width);
        debug_assert_eq!(fb.height(), self.frame.params.height);
        for b in fb.bands().iter() {
            let mut band = lock_band(b);
            raster_band(&self.frame, &mut band, self.palette.as_ref());
        }
    }

    /// Hand the frame data to a worker pool (no copy, no allocation).
    pub fn take_frame(&mut self) -> FrameData {
        let empty = FrameData { tris: Vec::new(), points: Vec::new(), params: self.frame.params };
        std::mem::replace(&mut self.frame, empty)
    }

    /// Return frame data previously taken with `take_frame`.
    pub fn restore_frame(&mut self, f: FrameData) {
        self.frame = f;
    }
}

#[inline]
pub fn pack_rgb(c: Vec3) -> u32 {
    let r = ((c.x * 255.0) as u32).min(255);
    let g = ((c.y * 255.0) as u32).min(255);
    let b = ((c.z * 255.0) as u32).min(255);
    (r << 16) | (g << 8) | b
}

const OUT_L: u8 = 1;
const OUT_R: u8 = 2;
const OUT_B: u8 = 4;
const OUT_T: u8 = 8;
const OUT_N: u8 = 16;
const OUT_F: u8 = 32;
const GB_X: u8 = 64; // outside the guard band (x or y)
const NEEDS_CLIP: u8 = OUT_N | GB_X;
const FRUSTUM_BITS: u8 = OUT_L | OUT_R | OUT_B | OUT_T | OUT_N | OUT_F;

#[inline]
fn outcode(p: &Vec4) -> u8 {
    let mut c = 0;
    if p.x < -p.w {
        c |= OUT_L;
    }
    if p.x > p.w {
        c |= OUT_R;
    }
    if p.y < -p.w {
        c |= OUT_B;
    }
    if p.y > p.w {
        c |= OUT_T;
    }
    if p.z < 0.0 {
        c |= OUT_N;
    }
    if p.z > p.w {
        c |= OUT_F;
    }
    let g = GUARD * p.w;
    if p.x.abs() > g || p.y.abs() > g {
        c |= GB_X;
    }
    c
}

/// Signed distance to clip plane `i` (>= 0 is inside).
#[inline]
fn plane_dist(p: &Vec4, i: usize) -> f32 {
    match i {
        0 => p.z,                // near: z >= 0
        1 => p.x + GUARD * p.w,  // guard left
        2 => GUARD * p.w - p.x,  // guard right
        3 => p.y + GUARD * p.w,  // guard bottom
        _ => GUARD * p.w - p.y,  // guard top
    }
}

fn clip_poly(src: &[ClipVert; 9], n: usize, dst: &mut [ClipVert; 9], plane: usize) -> usize {
    let mut out = 0;
    for i in 0..n {
        let a = &src[i];
        let b = &src[(i + 1) % n];
        let da = plane_dist(&a.pos, plane);
        let db = plane_dist(&b.pos, plane);
        if da >= 0.0 && out < 9 {
            dst[out] = *a;
            out += 1;
        }
        if (da >= 0.0) != (db >= 0.0) && out < 9 {
            let t = da / (da - db);
            dst[out] = ClipVert::lerp(a, b, t);
            out += 1;
        }
    }
    out
}
