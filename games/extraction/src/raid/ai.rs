//! Enemy AI: perception, state machine, movement, burst fire.

use super::*;

impl GameScene {
    // ------------------------------------------------------------ enemies

    pub(super) fn update_enemies(&mut self, dt: f32) {
        let player_alive = self.raid == Raid::Playing;
        let p_chest = self.player.center() + Vec3::new(0.0, 0.3, 0.0);
        let p_pos = self.player.pos;
        let p_speed = Vec3::new(self.player.vel.x, 0.0, self.player.vel.z).length();
        for i in 0..self.enemies.len() {
            if !self.enemies[i].active {
                continue;
            }
            let mut e = self.enemies[i];
            if e.ai == Ai::Dead {
                e.fall = (e.fall + dt * 2.5).min(1.0);
                let (bo, bq) = body_xf(e.ctrl.pos, e.yaw, e.fall);
                self.gore.bleed_body(&self.def, &mut e.body, bo, bq, dt);
                self.enemies[i] = e;
                continue;
            }
            e.ai_t += dt;
            let eye = e.ctrl.pos + Vec3::new(0.0, 1.6, 0.0);
            // Perception (staggered).
            e.think -= dt;
            if e.think <= 0.0 {
                e.think = 0.15 + self.rng.range(0.0, 0.05);
                let to = p_chest - eye;
                let dist = to.length();
                let fwd = Vec3::new(-e.yaw.sin(), 0.0, -e.yaw.cos());
                let in_fov = to.normalize_or_zero().dot(fwd) > 0.5 || dist < 4.0;
                let aware = matches!(e.ai, Ai::Engage | Ai::Alert);
                e.sees = player_alive && dist < 40.0 && (in_fov || aware) && self.los(eye, p_chest);
                if e.sees {
                    e.last_seen = p_pos;
                    if !matches!(e.ai, Ai::Engage | Ai::Alert) {
                        e.ai = Ai::Alert;
                        e.ai_t = 0.0;
                        e.reaction = self.rng.range(0.5, 0.9);
                    }
                } else if e.ai == Ai::Engage {
                    e.ai = Ai::Chase;
                    e.ai_t = 0.0;
                    e.repath = 0.0;
                }
            }
            let mut wish = Vec3::ZERO;
            let mut sprint = false;
            let mut face: Option<Vec3> = None;
            match e.ai {
                Ai::Alert => {
                    face = Some(e.last_seen);
                    e.reaction -= dt;
                    if e.reaction <= 0.0 {
                        e.ai = if e.sees { Ai::Engage } else { Ai::Chase };
                        e.ai_t = 0.0;
                        e.shot_cd = self.rng.range(0.0, 0.25);
                    }
                }
                Ai::Engage => {
                    face = Some(p_pos);
                    let fwd = (p_pos - e.ctrl.pos).normalize_or_zero();
                    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                    wish = right * ((e.ai_t * 1.3 + i as f32).sin() * 0.6);
                    e.shot_cd -= dt;
                    if e.shot_cd <= 0.0 && e.sees && player_alive {
                        self.enemy_fire(&e, eye, p_chest, p_speed);
                        e.burst = e.burst.saturating_sub(1);
                        if e.burst == 0 {
                            e.burst = 3;
                            e.shot_cd = self.rng.range(1.0, 1.8);
                        } else {
                            e.shot_cd = 0.13;
                        }
                    }
                }
                Ai::Chase | Ai::Patrol => {
                    let chase = e.ai == Ai::Chase;
                    sprint = chase;
                    e.repath -= dt;
                    if e.repath <= 0.0 || (e.path.done() && !chase) {
                        e.repath = if chase { 1.0 } else { 4.0 };
                        e.goal = if chase {
                            e.last_seen
                        } else {
                            self.nav.random_near(e.home, 5, &mut self.rng).unwrap_or(e.home)
                        };
                        self.nav.find_path(e.ctrl.pos, e.goal, &mut e.path);
                    }
                    if let Some(wp) = next_waypoint(&self.nav, &mut e.path, e.ctrl.pos) {
                        wish = Vec3::new(wp.x - e.ctrl.pos.x, 0.0, wp.z - e.ctrl.pos.z).normalize_or_zero();
                        face = Some(wp);
                    } else if chase {
                        e.ai = Ai::Search;
                        e.ai_t = 0.0;
                    }
                }
                Ai::Search => {
                    e.yaw += dt * 1.5;
                    if e.ai_t > 3.0 {
                        e.ai = Ai::Patrol;
                        e.ai_t = 0.0;
                    }
                }
                Ai::Dead => {}
            }
            // Unstick: if trying to move but not moving, sidestep and repath.
            let moved = Vec3::new(e.ctrl.pos.x - e.last_pos.x, 0.0, e.ctrl.pos.z - e.last_pos.z).length();
            if wish.length_sq() > 0.1 && moved < 0.2 * dt {
                e.stuck_t += dt;
                if e.stuck_t > 0.6 {
                    e.stuck_t = 0.0;
                    e.repath = 0.0;
                    wish = Vec3::new(wish.z, 0.0, -wish.x);
                }
            } else {
                e.stuck_t = 0.0;
            }
            e.last_pos = e.ctrl.pos;
            if let Some(f) = face {
                let to = f - e.ctrl.pos;
                if to.xz().length() > 0.1 {
                    let want = (-to.x).atan2(-to.z);
                    let d = angle_diff(e.yaw, want);
                    e.yaw += d.clamp(-6.0 * dt, 6.0 * dt);
                }
            }
            e.ctrl.step(&mut self.level.world, &MoveInput { wish_dir: wish, sprint, ..Default::default() }, dt);
            let sp = Vec3::new(e.ctrl.vel.x, 0.0, e.ctrl.vel.z).length();
            e.walk_phase += sp * dt * 3.2;
            let (bo, bq) = body_xf(e.ctrl.pos, e.yaw, e.fall);
            self.gore.bleed_body(&self.def, &mut e.body, bo, bq, dt);
            self.enemies[i] = e;
        }
        // Soft separation between characters (enemies are not physics obstacles).
        for i in 0..self.enemies.len() {
            if !self.enemies[i].active || self.enemies[i].ai == Ai::Dead {
                continue;
            }
            let mut a = self.enemies[i].ctrl.pos;
            let d = Vec3::new(a.x - p_pos.x, 0.0, a.z - p_pos.z);
            let l = d.length();
            if l < 0.65 && l > 1e-4 {
                a += d * ((0.65 - l) / l);
            }
            for j in (i + 1)..self.enemies.len() {
                let b = &mut self.enemies[j];
                if !b.active || b.ai == Ai::Dead {
                    continue;
                }
                let d = Vec3::new(b.ctrl.pos.x - a.x, 0.0, b.ctrl.pos.z - a.z);
                let l = d.length();
                if l < 0.65 && l > 1e-4 {
                    let push = d * ((0.65 - l) * 0.5 / l);
                    b.ctrl.pos += push;
                    a -= push;
                }
            }
            self.enemies[i].ctrl.pos = a;
        }
    }

    pub(super) fn enemy_fire(&mut self, e: &Enemy, eye: Vec3, target: Vec3, target_speed: f32) {
        let muzzle = eye + Vec3::new(0.0, -0.3, 0.0);
        let to = target - muzzle;
        let dist = to.length();
        let spread = 0.07 + dist * 0.0022 + if target_speed > 1.0 { 0.04 } else { 0.0 } - if self.player.crouched { 0.015 } else { 0.0 };
        let d = (to * (1.0 / dist) + self.rng.in_unit_sphere() * spread).normalize();
        let wall = self.level.world.raycast(muzzle, d, 80.0, QueryFilter::ALL).map_or(80.0, |h| h.t);
        let pb = Aabb::from_center_half(self.player.center(), self.player.half());
        let hit = ray_aabb(muzzle, d, &pb, wall).map(|h| h.t);
        let end = muzzle + d * hit.unwrap_or(wall);
        self.add_tracer(muzzle, end, true);
        self.audio.play(sfx::SHOT, [muzzle.x, muzzle.y, muzzle.z], 0.6);
        let _ = e;
        if hit.is_some() && self.raid == Raid::Playing {
            self.hp -= 6.0;
            self.dmg_flash = 0.35;
            self.gore.blood_burst(end, d, 0.5);
            self.audio.play(sfx::HIT, [end.x, end.y, end.z], 1.0);
            if self.hp <= 0.0 {
                self.hp = 0.0;
                self.raid = Raid::Dead(0.0);
                self.stats.deaths += 1;
                self.push_feed("KILLED IN ACTION");
            }
        }
    }
}

pub(super) fn next_waypoint(nav: &NavGrid, path: &mut Path, pos: Vec3) -> Option<Vec3> {
    while !path.done() {
        let wp = nav.center(path.cells[path.idx]);
        let last = path.idx + 1 == path.len;
        if (wp - pos).xz().length() < if last { 0.35 } else { 0.8 } {
            path.idx += 1;
        } else {
            return Some(wp);
        }
    }
    None
}
