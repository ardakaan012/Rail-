//! Raid HUD: timer, loot, health, ammo, prompts, end screens.

use super::*;

impl GameScene {
    pub(super) fn draw_hud(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w as i32, c.h as i32);
        if self.dmg_flash > 0.0 {
            let k = (self.dmg_flash * 3.0).min(1.0);
            let col = ((0xa0 as f32 * k) as u32) << 16;
            let t = (10.0 * k) as i32 + 2;
            c.fill_rect(0, 0, w, t, col);
            c.fill_rect(0, h - t, w, t, col);
            c.fill_rect(0, 0, t, h, col);
            c.fill_rect(w - t, 0, t, h, col);
        }
        // Top bar.
        let secs = self.raid_time.max(0.0) as u32;
        self.text.clear();
        let mode = if self.rig.mode == CameraMode::TopDown { "TACTICAL" } else { "FPS" };
        let _ = write!(self.text, "RAID {:02}:{:02}  {}", secs / 60, secs % 60, mode);
        c.shade_rect(4, 4, 200, 16);
        c.text(8, 8, 2, 0xffffff, self.text.as_str());
        self.text.clear();
        let _ = write!(self.text, "LOOT ${} ({})", self.carried, self.carried_n);
        let tw = Canvas::text_width(self.text.as_str(), 2);
        c.shade_rect(w - tw - 12, 4, tw + 8, 16);
        c.text(w - tw - 8, 8, 2, 0xf2d48c, self.text.as_str());
        // Exfil distance/direction.
        let to = self.extract.center() - self.player.pos;
        let dirs = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
        let ang = to.x.atan2(-to.z).rem_euclid(rail_math::TAU);
        let di = ((ang / (rail_math::TAU / 8.0)).round() as usize) % 8;
        self.text.clear();
        let _ = write!(self.text, "EXFIL {:.0}M {}", to.xz().length(), dirs[di]);
        c.text_shadow(w - Canvas::text_width(self.text.as_str(), 1) - 8, 24, 1, 0x9fe8a0, self.text.as_str());
        // Health.
        c.shade_rect(4, h - 22, 124, 18);
        let hp_col = if self.hp > 50.0 { 0x58c060 } else if self.hp > 25.0 { 0xd8b040 } else { 0xd83a30 };
        c.fill_rect(8, h - 18, (self.hp * 1.16) as i32, 10, hp_col);
        self.text.clear();
        let _ = write!(self.text, "{:.0}", self.hp);
        c.text_shadow(10, h - 16, 1, 0xffffff, self.text.as_str());
        // Ammo.
        self.text.clear();
        if self.weapon.reload > 0.0 {
            let _ = write!(self.text, "RELOADING");
        } else {
            let _ = write!(self.text, "{} / {}", self.weapon.mag, self.weapon.reserve);
        }
        let tw = Canvas::text_width(self.text.as_str(), 2);
        c.shade_rect(w - tw - 12, h - 22, tw + 8, 18);
        c.text(w - tw - 8, h - 18, 2, 0xffffff, self.text.as_str());
        // Crosshair / hit marker.
        let (cx, cy) = (w / 2, h / 2);
        if self.rig.eased() > 0.5 && self.raid == Raid::Playing {
            let gap = 3 + (self.weapon.kick * 0.8) as i32;
            c.fill_rect(cx - gap - 5, cy, 5, 1, 0xffffff);
            c.fill_rect(cx + gap + 1, cy, 5, 1, 0xffffff);
            c.fill_rect(cx, cy - gap - 5, 1, 5, 0xffffff);
            c.fill_rect(cx, cy + gap + 1, 1, 5, 0xffffff);
        }
        if self.hit_marker > 0.0 {
            for k in 2..6 {
                for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    c.fill_rect(cx + sx * k, cy + sy * k, 1, 1, 0xff4040);
                }
            }
        }
        // Interaction / extraction prompts.
        if self.raid == Raid::Playing {
            let p = self.player.pos;
            if let Some(l) = self.loot.iter().find(|l| l.active && !l.taken && (l.pos - p).xz().length() < 1.6) {
                self.text.clear();
                if l.kind == 4 {
                    let _ = write!(self.text, "[E] MEDKIT +50 HP");
                } else {
                    let _ = write!(self.text, "[E] {} ${}", LOOT_NAMES[l.kind as usize], l.value);
                }
                let tw = Canvas::text_width(self.text.as_str(), 2);
                c.text_shadow(cx - tw / 2, cy + 30, 2, 0xffffff, self.text.as_str());
            }
            if self.extract_t > 0.0 {
                self.text.clear();
                let _ = write!(self.text, "EXTRACTING {:.1}", EXTRACT_TIME - self.extract_t);
                let tw = Canvas::text_width(self.text.as_str(), 3);
                c.text_shadow(cx - tw / 2, 60, 3, 0x7cf08a, self.text.as_str());
            }
        }
        // Feed.
        for (i, (m, t)) in self.feed.iter().enumerate() {
            if *t > 0.0 {
                c.text_shadow(8, 30 + i as i32 * 10, 1, if *t > 2.5 { 0xffffff } else { 0xb0b0b0 }, m.as_str());
            }
        }
        // End screens.
        match self.raid {
            Raid::Extracted(_) => {
                c.shade_rect(0, h / 2 - 40, w, 80);
                let s = "EXTRACTED";
                c.text_shadow(cx - Canvas::text_width(s, 5) / 2, h / 2 - 28, 5, 0x7cf08a, s);
                self.text.clear();
                let _ = write!(self.text, "BANKED ${}  KILLS {}", self.carried, self.stats.kills);
                c.text_shadow(cx - Canvas::text_width(self.text.as_str(), 2) / 2, h / 2 + 10, 2, 0xffffff, self.text.as_str());
            }
            Raid::Dead(_) => {
                c.shade_rect(0, h / 2 - 40, w, 80);
                let s = if self.raid_time <= 0.0 { "MISSING IN ACTION" } else { "KILLED IN ACTION" };
                c.text_shadow(cx - Canvas::text_width(s, 4) / 2, h / 2 - 24, 4, 0xe04040, s);
                self.text.clear();
                let _ = write!(self.text, "LOST ${}", self.carried);
                c.text_shadow(cx - Canvas::text_width(self.text.as_str(), 2) / 2, h / 2 + 10, 2, 0xffffff, self.text.as_str());
            }
            Raid::Playing => {}
        }
        if self.bot_on {
            c.text_shadow(8, h - 34, 1, 0x80c0ff, "AUTOPILOT");
        }
    }
}
