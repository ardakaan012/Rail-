//! Backend #1: the software rasterizer behind `rail_render::RenderBackend`.
//! Wraps the existing `Renderer` + `Framebuffer` + optional `RasterPool`
//! without changing them; `replay` turns a `DrawList` into renderer calls.

use crate::framebuffer::Framebuffer;
use crate::pipeline::{FrameParams, Renderer, RendererConfig};
use crate::pool::RasterPool;
use rail_render::{BackendInfo, BackendStats, DrawCmd, DrawList, Frame2D, FrameDesc, MeshStore, RenderBackend, SpriteList, TextureStore};

/// Submit a draw list to a renderer (geometry stage only; call `flush` after).
pub fn replay(r: &mut Renderer, meshes: &MeshStore, list: &DrawList) {
    for cmd in list.cmds() {
        match *cmd {
            DrawCmd::Mesh { mesh, model, tint, shading } => {
                if let Some(m) = meshes.get(mesh) {
                    r.draw_mesh(m, &model, tint, shading);
                }
            }
            DrawCmd::Quad { p, color, two_sided } => r.draw_quad(p, color, two_sided),
            DrawCmd::Point { p, size, color } => r.draw_point(p, size, color),
        }
    }
}

pub struct SoftBackend {
    pub fb: Framebuffer,
    pub r: Renderer,
    pool: Option<RasterPool>,
    xmap: Vec<u32>,
    stats: BackendStats,
}

impl SoftBackend {
    /// `workers` extra raster threads (0 = render on the calling thread).
    pub fn new(max_w: usize, max_h: usize, workers: usize) -> Self {
        let bands = if workers == 0 { 1 } else { (workers + 1) * 4 };
        let fb = Framebuffer::new(max_w, max_h, bands);
        let pool = (workers > 0).then(|| RasterPool::new(workers, &fb));
        Self { fb, r: Renderer::new(RendererConfig::default()), pool, xmap: vec![0; max_w.max(1) * 4], stats: BackendStats::default() }
    }
}

impl RenderBackend for SoftBackend {
    fn info(&self) -> BackendInfo {
        BackendInfo { name: "software", gpu: false, threads: self.pool.as_ref().map_or(1, |p| p.threads()) }
    }

    fn resize(&mut self, width: usize, height: usize) {
        self.fb.set_size(width, height);
    }

    fn size(&self) -> (usize, usize) {
        (self.fb.width(), self.fb.height())
    }

    fn render(&mut self, f: &FrameDesc, meshes: &MeshStore, list: &DrawList) {
        let params = FrameParams {
            width: self.fb.width(),
            height: self.fb.height(),
            clear_color: f.clear_color,
            fog_color: f.fog_color,
            fog_start: f.fog_start,
            fog_end: f.fog_end,
            visibility: f.visibility,
            dither: f.dither,
        };
        self.r.begin_frame(&f.view, &f.proj, params);
        replay(&mut self.r, meshes, list);
        match &self.pool {
            Some(p) => p.flush(&mut self.r),
            None => self.r.flush(&mut self.fb),
        }
        let s = self.r.stats;
        self.stats = BackendStats { draws: s.meshes, tris_submitted: s.tris_in, tris_drawn: s.tris_out };
    }

    fn render_2d(&mut self, frame: &Frame2D, textures: &TextureStore, list: &SpriteList) {
        crate::raster2d::draw_sprites(&mut self.fb, frame, textures, list);
    }

    fn read_pixels(&mut self, out: &mut [u32], width: usize, height: usize) -> bool {
        if out.len() < width * height {
            return false;
        }
        if self.xmap.len() < width {
            return false; // scratch is sized at construction (4x max width)
        }
        self.fb.blit_scaled(out, width, height, &mut self.xmap);
        true
    }

    fn stats(&self) -> BackendStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::{Mat4, Quat, Vec3};
    use rail_render::{Mesh, Shading};

    #[test]
    fn backend_matches_direct_renderer_pixel_for_pixel() {
        let (w, h) = (160, 90);
        let view = Mat4::look_at_rh(Vec3::new(2.0, 3.0, 6.0), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, w as f32 / h as f32, 0.05, 100.0);
        let mut store = MeshStore::new();
        let cube = store.add(Mesh::color_cube(0.5));
        let floor = store.add(Mesh::grid(20.0, 20.0, 10, 10, Vec3::splat(0.5)));
        let models: Vec<Mat4> = (0..12)
            .map(|i| Mat4::from_trs(Vec3::new((i % 4) as f32 - 1.5, 0.5, (i / 4) as f32 - 1.0), Quat::from_axis_angle(Vec3::Y, i as f32), Vec3::ONE))
            .collect();

        // Direct.
        let mut fb = Framebuffer::new(w, h, 1);
        let mut r = Renderer::new(RendererConfig::default());
        r.begin_frame(&view, &proj, FrameParams { width: w, height: h, ..Default::default() });
        r.draw_mesh(store.get(floor).unwrap(), &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
        for m in &models {
            r.draw_mesh(store.get(cube).unwrap(), m, Vec3::ONE, Shading::Flat);
        }
        r.flush(&mut fb);

        // Through the trait (with a worker pool, to also cover that path).
        let mut be = SoftBackend::new(w, h, 2);
        let backend: &mut dyn RenderBackend = &mut be;
        let mut list = DrawList::with_capacity(64);
        list.mesh(floor, Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
        for m in &models {
            list.mesh(cube, *m, Vec3::ONE, Shading::Flat);
        }
        backend.render(&FrameDesc { view, proj, ..Default::default() }, &store, &list);
        assert!(backend.stats().tris_drawn > 0);

        let mut a = vec![0u32; w * h];
        let mut b = vec![0u32; w * h];
        let mut xm = vec![0u32; w];
        fb.blit_scaled(&mut a, w, h, &mut xm);
        assert!(backend.read_pixels(&mut b, w, h));
        assert_eq!(a, b);
    }

    #[test]
    fn mesh_store_versions_bump_on_mutation() {
        let mut s = MeshStore::new();
        let h = s.add(Mesh::color_cube(1.0));
        assert_eq!(s.version(h), 0);
        s.get_mut(h).unwrap().paint_vertices(Vec3::ZERO, 5.0, Vec3::ZERO, 1.0);
        assert_eq!(s.version(h), 1);
    }
}
