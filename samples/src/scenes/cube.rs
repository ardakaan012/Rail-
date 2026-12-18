//! Stage 1 scene: spinning cube(s).

use rail_app::Engine;
use rail_app::Scene;
use rail_input::ActionState;
use rail_math::{Mat4, Quat, Vec3};
use rail_raster::{FrameParams, Mesh, Shading};
use rail_ui::Canvas;

pub struct CubeScene {
    cube: Mesh,
    rot: Quat,
    time: f32,
    count: usize,
}

impl CubeScene {
    /// `count == 1`: the classic spinning cube. Larger counts: a stress grid.
    pub fn new(count: usize) -> Self {
        Self { cube: Mesh::color_cube(0.5), rot: Quat::IDENTITY, time: 0.0, count }
    }
}

impl Scene for CubeScene {
    fn name(&self) -> &'static str {
        if self.count == 1 {
            "cube"
        } else {
            "cubes"
        }
    }

    fn update(&mut self, dt: f32, _input: &mut ActionState) {
        self.time += dt;
        self.rot = self.rot.integrate(Vec3::new(0.7, 1.1, 0.3), dt);
    }

    fn render(&mut self, eng: &mut Engine) {
        let (w, h) = (eng.fb.width(), eng.fb.height());
        let dist = if self.count == 1 { 3.0 } else { 22.0 };
        let eye = Vec3::new(0.0, dist * 0.35, dist);
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, eng.aspect(), 0.05, 200.0);
        let params = FrameParams { width: w, height: h, fog_start: 30.0, fog_end: 60.0, ..Default::default() };
        eng.r.begin_frame(&view, &proj, params);
        if self.count == 1 {
            let m = Mat4::from_trs(Vec3::ZERO, self.rot, Vec3::ONE);
            eng.r.draw_mesh(&self.cube, &m, Vec3::ONE, Shading::Flat);
            return;
        }
        let side = (self.count as f32).sqrt().ceil() as usize;
        for i in 0..self.count {
            let (gx, gz) = ((i % side) as f32, (i / side) as f32);
            let p = Vec3::new((gx - side as f32 * 0.5) * 1.6, ((gx + gz + self.time * 2.0).sin()) * 0.6, (gz - side as f32 * 0.5) * 1.6);
            let q = Quat::from_axis_angle(Vec3::new(gx + 1.0, 1.0, gz + 0.5), self.time * (0.5 + (i % 7) as f32 * 0.2));
            eng.r.draw_mesh(&self.cube, &Mat4::from_trs(p, q, Vec3::splat(1.0)), Vec3::ONE, Shading::Flat);
        }
    }

    fn hud(&mut self, c: &mut Canvas) {
        c.text_shadow(8, 8, 2, 0xffffff, "RAIL ENGINE - STAGE 1");
    }
}
