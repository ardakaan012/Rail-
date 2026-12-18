//! Autopilot used for headless benchmarks and `--bot`.

use super::*;

impl GameScene {
    // ------------------------------------------------------------ bot

    pub(super) fn bot_intent(&mut self, dt: f32) -> (PlayerIntent, bool) {
        let mut toggle = false;
        self.bot.toggle -= dt;
        if self.bot.toggle <= 0.0 {
            self.bot.toggle = 9.0;
            toggle = true;
        }
        let empty = ActionState::default();
        let pos = self.player.pos;
        let mut it = PlayerIntent::from_view(map_controls(&mut self.rig, &empty, pos, &self.view, &self.proj, dt, &self.controls));
        if self.raid != Raid::Playing {
            return (it, false);
        }
        // Target: nearest visible live enemy.
        let eye = self.eye();
        let mut target: Option<(f32, Vec3)> = None;
        for e in self.enemies.iter().filter(|e| e.active && e.ai != Ai::Dead) {
            let aim = e.ctrl.pos + Vec3::new(0.0, 1.25, 0.0);
            let d = (aim - eye).length();
            if d < 30.0 && target.is_none_or(|t| d < t.0) && self.los(eye, aim) {
                target = Some((d, aim));
            }
        }
        if let Some((_, aim)) = target {
            let to = aim - eye;
            let want_yaw = (-to.x).atan2(-to.z);
            let want_pitch = to.y.atan2(to.xz().length());
            let dy = angle_diff(self.rig.yaw, want_yaw);
            let dp = want_pitch - self.rig.pitch;
            let turn = 9.0 * dt;
            self.rig.add_look(dy.clamp(-turn, turn), if self.rig.mode == CameraMode::FirstPerson { dp.clamp(-turn, turn) } else { 0.0 });
            it = PlayerIntent::from_view(map_controls(&mut self.rig, &empty, pos, &self.view, &self.proj, dt, &self.controls));
            let pitch_ok = self.rig.mode == CameraMode::TopDown || dp.abs() < 0.03;
            it.fire = dy.abs() < 0.025 && pitch_ok;
            it.crouch = true;
            return (it, toggle);
        }
        // Goal selection.
        self.bot.think -= dt;
        if self.bot.think <= 0.0 || self.bot.path.done() {
            self.bot.think = 1.0;
            let mut goal = None;
            let want_med = self.hp < 50.0;
            if (self.carried_n < 4 && self.hp > 35.0) || want_med {
                let mut best = f32::MAX;
                for l in self.loot.iter().filter(|l| l.active && !l.taken && ((l.kind == 4) == want_med || !want_med && l.kind != 4)) {
                    let d = (l.pos - pos).length_sq();
                    if d < best {
                        best = d;
                        goal = Some(l.pos);
                    }
                }
            }
            let goal = goal.unwrap_or_else(|| self.extract.center());
            if (goal - self.bot.goal).length_sq() > 0.25 || self.bot.path.done() {
                self.bot.goal = goal;
                self.nav.find_path(pos, goal, &mut self.bot.path);
            }
        }
        let mut wish = Vec3::ZERO;
        if let Some(wp) = next_waypoint(&self.nav, &mut self.bot.path, pos) {
            wish = Vec3::new(wp.x - pos.x, 0.0, wp.z - pos.z).normalize_or_zero();
        } else {
            let to = Vec3::new(self.bot.goal.x - pos.x, 0.0, self.bot.goal.z - pos.z);
            if to.length() > 0.4 {
                wish = to.normalize_or_zero();
            }
        }
        // Stuck handling.
        let moved = (pos - self.bot.last_pos).xz().length();
        self.bot.last_pos = pos;
        if self.bot.side_t > 0.0 {
            self.bot.side_t -= dt;
            wish = Vec3::new(-wish.z, 0.0, wish.x) * self.bot.side;
        } else if wish.length_sq() > 0.1 && moved < 0.5 * dt {
            self.bot.stuck_t += dt;
            if self.bot.stuck_t > 0.5 {
                self.bot.stuck_t = 0.0;
                self.bot.side_t = 0.4;
                self.bot.side = if self.rng.f32() < 0.5 { -1.0 } else { 1.0 };
                self.bot.think = 0.0;
            }
        }
        if wish.length_sq() > 0.0 {
            let want = (-wish.x).atan2(-wish.z);
            let d = angle_diff(self.rig.yaw, want);
            self.rig.add_look(d.clamp(-6.0 * dt, 6.0 * dt), -self.rig.pitch * (4.0 * dt).min(1.0));
            it = PlayerIntent::from_view(map_controls(&mut self.rig, &empty, pos, &self.view, &self.proj, dt, &self.controls));
        }
        it.move_dir = wish;
        it.sprint = true;
        it.interact = true;
        (it, toggle)
    }
}
