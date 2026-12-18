//! World rendering for the raid (both camera modes).

use super::*;

impl GameScene {
    pub(super) fn render_world(&mut self, eng: &mut Engine) {
        let a = self.alpha;
        let feet = self.player.render_pos(a);
        let mut pose = self.rig.pose(feet, self.intent.aim_point);
        if self.player.crouched {
            let k = self.rig.eased();
            pose.eye.y -= 0.6 * k;
            pose.target.y -= 0.6 * k;
        }
        self.view = pose.view();
        let q = eng.quality;
        self.gore_max = rail_fx::tier_quality_cap(q.tier);
        self.proj = pose.proj(eng.aspect(), 0.05, q.far);
        let params = FrameParams {
            width: eng.fb.width(),
            height: eng.fb.height(),
            fog_start: q.fog_start,
            fog_end: q.fog_end,
            visibility: if self.raid == Raid::Playing { self.rig.vision(feet, &self.cone).map(cone_to_mask) } else { None },
            dither: eng.r.palette.is_some(),
            ..Default::default()
        };
        let r = &mut eng.r;
        r.begin_frame(&self.view, &self.proj, params);
        for m in &self.level.floor {
            r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
        }
        for m in &self.level.chunks {
            r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Flat);
        }
        // Extraction zone.
        let (lo, hi) = (self.extract.min, self.extract.max);
        let pulse = 0.6 + 0.4 * (self.raid_time * 4.0).sin().abs();
        let g = Vec3::new(0.15, 0.55, 0.25) * pulse;
        r.draw_quad(
            [Vec3::new(lo.x, 0.03, lo.z), Vec3::new(lo.x, 0.03, hi.z), Vec3::new(hi.x, 0.03, hi.z), Vec3::new(hi.x, 0.03, lo.z)],
            g,
            false,
        );
        for (x, z) in [(lo.x, lo.z), (lo.x, hi.z), (hi.x, lo.z), (hi.x, hi.z)] {
            r.draw_mesh(&self.beacon, &Mat4::translation(Vec3::new(x, 1.5, z)), Vec3::splat(pulse * 1.5), Shading::Unlit);
        }
        // Props (crates); gibs are drawn with their part meshes below.
        for p in self.level.world.props().iter().filter(|p| p.alive && p.user == CRATE_USER) {
            let pos = p.prev_pos.lerp(p.pos, a);
            r.draw_mesh(&self.unit_cube, &Mat4::from_trs(pos, Quat::IDENTITY, p.half), Vec3::new(0.55, 0.42, 0.25), Shading::Flat);
        }
        // Loot.
        for l in self.loot.iter().filter(|l| l.active && !l.taken) {
            let bob = (self.raid_time * 2.0 + l.pos.x).sin() * 0.08;
            let q = Quat::from_axis_angle(Vec3::Y, self.raid_time * 1.5 + l.pos.z);
            r.draw_mesh(&self.loot_mesh[l.kind as usize], &Mat4::from_trs(l.pos + Vec3::new(0.0, bob, 0.0), q, Vec3::ONE), Vec3::ONE, Shading::Flat);
        }
        // Enemies.
        for e in self.enemies.iter().filter(|e| e.active) {
            if !e.visible && e.ai != Ai::Dead {
                continue;
            }
            let pos = e.ctrl.render_pos(a);
            let (body, _) = body_matrix(pos, e.yaw, e.fall);
            let sp = Vec3::new(e.ctrl.vel.x, 0.0, e.ctrl.vel.z).length();
            let swing = if e.ai == Ai::Dead { 0.0 } else { e.walk_phase.sin() * 0.55 * (sp / 3.0).min(1.0) };
            let tint = if e.ai == Ai::Engage { Vec3::new(1.1, 0.95, 0.95) } else { Vec3::ONE };
            draw_body(r, &self.enemy_mesh, &self.def, &e.body, &body, swing, tint);
        }
        // Gibs.
        let props = self.level.world.props();
        for gb in self.gore.gibs.iter() {
            let p = &props[gb.prop.index as usize];
            if p.user < GIB_USER {
                continue;
            }
            let pos = p.prev_pos.lerp(p.pos, a);
            let rot = p.prev_rot.slerp(p.rot, a);
            let c = self.def.parts[gb.mesh as usize].center;
            let m = Mat4::from_trs(pos, rot, Vec3::ONE) * Mat4::translation(-c);
            r.draw_mesh(&self.enemy_mesh.parts[gb.mesh as usize], &m, Vec3::new(1.0, 0.72, 0.72), Shading::Flat);
        }
        self.gore.render(r);
        // Tracers.
        for t in self.tracers.iter().filter(|t| t.t > 0.0) {
            let dir = (t.b - t.a).normalize_or_zero();
            let side = dir.cross(Vec3::Y).normalize_or_zero() * 0.015;
            let col = if t.enemy { Vec3::new(1.0, 0.5, 0.3) } else { Vec3::new(1.0, 0.92, 0.6) };
            r.draw_quad([t.a - side, t.b - side, t.b + side, t.a + side], col, true);
        }
        // Player: avatar in top-down, viewmodel in first person.
        let q = Quat::from_axis_angle(Vec3::Y, self.rig.yaw);
        if self.rig.eased() < 0.85 || self.raid != Raid::Playing {
            let (body, _) = body_matrix(feet, self.rig.yaw, self.player_fall);
            let sp = Vec3::new(self.player.vel.x, 0.0, self.player.vel.z).length();
            let crouch = if self.player.crouched { Mat4::translation(Vec3::new(0.0, -0.3, 0.0)) } else { Mat4::IDENTITY };
            draw_body(r, &self.player_mesh, &self.def, &self.player_body, &(crouch * body), (self.raid_time * 9.0).sin() * 0.5 * (sp / 4.0).min(1.0), Vec3::ONE);
            let gun = Mat4::from_trs(feet + q.rotate(Vec3::new(0.28, if self.player.crouched { 0.95 } else { 1.25 }, -0.45)), q, Vec3::ONE);
            r.draw_mesh(&self.gun, &gun, Vec3::ONE, Shading::Flat);
            // Aim laser on the floor (top-down readability).
            if self.rig.eased() < 0.3 && self.raid == Raid::Playing {
                let f = self.rig.facing();
                let s = Vec3::new(-f.z, 0.0, f.x) * 0.025;
                let a0 = feet + f * 0.6 + Vec3::new(0.0, 0.05, 0.0);
                let a1 = a0 + f * 9.0;
                r.draw_quad([a0 - s, a1 - s, a1 + s, a0 + s], Vec3::new(0.8, 0.15, 0.1), true);
            }
        } else {
            let qv = Quat::from_yaw_pitch(self.rig.yaw, self.rig.pitch);
            let reload_dip = if self.weapon.reload > 0.0 { -0.15 } else { 0.0 };
            let kick = self.weapon.kick * 0.012;
            let m = Mat4::from_trs(pose.eye + qv.rotate(Vec3::new(0.16, -0.15 + reload_dip, -0.42 + kick)), qv, Vec3::splat(0.5));
            r.draw_mesh(&self.gun, &m, Vec3::splat(2.6), Shading::Vertex);
        }
        if self.muzzle > 0.0 {
            let m = self.muzzle_pos();
            r.draw_point(m, 0.25, Vec3::new(1.0, 0.9, 0.5));
        }
    }
}

/// Camera view cone -> software rasterizer visibility mask.
fn cone_to_mask(c: rail_camera::ConeMask) -> rail_raster::VisibilityMask {
    rail_raster::VisibilityMask {
        origin: c.origin,
        dir: c.dir,
        cos_half_angle: c.cos_half_angle,
        range: c.range,
        near_radius: c.near_radius,
        dim: c.dim,
    }
}
