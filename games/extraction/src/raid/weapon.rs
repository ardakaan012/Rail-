//! Player rifle: firing, hitscan, damage to enemy body parts.

use super::*;

impl GameScene {
    // ------------------------------------------------------------ player weapon

    pub(super) fn player_fire(&mut self) {
        let w = &mut self.weapon;
        if w.reload > 0.0 || w.cooldown > 0.0 {
            return;
        }
        if w.mag == 0 {
            if w.reserve > 0 {
                w.reload = 2.0;
            }
            return;
        }
        w.mag -= 1;
        w.cooldown = 0.1;
        self.stats.shots += 1;
        self.muzzle = 0.05;
        let o = self.intent.aim_origin;
        let spread = self.intent.aim_spread + if self.rig.mode == CameraMode::FirstPerson { self.weapon.kick * 0.004 } else { 0.0 };
        let mut d = self.intent.aim_dir;
        if spread > 0.0 {
            d = (d + self.rng.in_unit_sphere() * spread.tan()).normalize();
        }
        if self.rig.mode == CameraMode::FirstPerson {
            self.weapon.kick = (self.weapon.kick + 1.0).min(6.0);
            self.rig.add_look(self.rng.range(-0.003, 0.003), 0.009);
        }
        self.audio.play(sfx::SHOT, [o.x, o.y, o.z], 1.0);
        // Gunfire alerts enemies in earshot.
        let pp = self.player.pos;
        for e in self.enemies.iter_mut().filter(|e| e.active && e.ai != Ai::Dead) {
            if (e.ctrl.pos - pp).length_sq() < 30.0 * 30.0 && matches!(e.ai, Ai::Patrol | Ai::Search) {
                e.ai = Ai::Chase;
                e.ai_t = 0.0;
                e.last_seen = pp;
                e.repath = 0.0;
            }
        }
        let max_t = 120.0;
        let world_hit = self.level.world.raycast(o, d, max_t, QueryFilter::ALL);
        let mut best_t = world_hit.map_or(max_t, |h| h.t);
        let mut best: Option<(usize, usize, Vec3)> = None;
        for (i, e) in self.enemies.iter().enumerate() {
            if !e.active {
                continue; // corpses stay shootable (more gore)
            }
            let (bo, bq) = body_xf(e.ctrl.pos, e.yaw, e.fall);
            if let Some((part, t, n)) = ray_vs_body(&self.def, &e.body, bo, bq, o, d, best_t) {
                best_t = t;
                best = Some((i, part, n));
            }
        }
        let end = o + d * best_t;
        let m = self.muzzle_pos();
        self.add_tracer(m, end, false);
        match best {
            Some((i, part, n)) => self.damage_enemy(i, part, end, n, d),
            None => {
                if let Some(h) = world_hit {
                    if let HitKind::Prop(id) = h.kind {
                        self.level.world.push_prop(id, d * 2.5, self.rng.in_unit_sphere() * 4.0);
                    }
                }
            }
        }
    }

    pub(super) fn damage_enemy(&mut self, i: usize, part: usize, at: Vec3, n: Vec3, d: Vec3) {
        self.stats.hits += 1;
        self.hit_marker = 0.15;
        self.audio.play(sfx::HIT, [at.x, at.y, at.z], 1.0);
        let def = self.def;
        let e = &mut self.enemies[i];
        let was_alive = e.ai != Ai::Dead;
        let r = e.body.damage(&def, part, 28.0);
        e.hp -= r.dealt;
        if was_alive && matches!(e.ai, Ai::Patrol | Ai::Search | Ai::Chase) {
            e.ai = Ai::Alert;
            e.reaction = 0.25;
            e.last_seen = self.player.pos;
        }
        let (bo, bq) = body_xf(e.ctrl.pos, e.yaw, e.fall);
        let vel = e.ctrl.vel;
        let dead_now = was_alive && (r.fatal || e.hp <= 0.0);
        if dead_now {
            e.ai = Ai::Dead;
            e.ai_t = 0.0;
        }
        self.gore.blood_burst(at, n * 0.5 + d, 0.9);
        self.gore.blood_burst(at + d * 0.3, d, 0.5);
        if r.severed != 0 {
            self.stats.severed += r.severed.count_ones();
            self.gore.sever(&mut self.level.world, &def, r.severed, bo, bq, vel, d * 4.5, 0);
            self.audio.play(sfx::GIB, [at.x, at.y, at.z], 1.0);
        }
        if dead_now {
            self.stats.kills += 1;
            let head = part == humanoid::HEAD;
            if head {
                self.stats.headshots += 1;
            }
            self.push_feed(if head { "HEADSHOT" } else { "ENEMY DOWN" });
            self.audio.play(sfx::DEATH, [at.x, at.y, at.z], 1.0);
            // Drop loot.
            let pos = self.enemies[i].ctrl.pos;
            if self.rng.f32() < 0.6 {
                if let Some(slot) = self.loot.iter().position(|l| !l.active) {
                    let kind = (self.rng.next_u32() % 4) as u8;
                    let value = 300 + self.rng.next_u32() % 900;
                    self.loot[slot] = Loot { pos: pos + Vec3::new(0.6, 0.35, 0.0), value, kind, taken: false, active: true };
                }
            }
        }
    }
}
