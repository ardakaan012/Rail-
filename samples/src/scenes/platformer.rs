//! Sample 2: a 2D platformer. Tile map + sprite batches + bitmap text
//! (rail-render 2D on the software rasterizer), rail-physics2d for solids,
//! pushable crates, coin / spike / flag sensors and the platformer
//! controller (coyote time, jump buffer, variable jump). An autopilot plays
//! it in headless runs.

use rail_app::{Engine, Scene};
use rail_core::FixedTimestep;
use rail_input::{Action, ActionState};
use rail_math::Vec2;
use rail_physics2d::{BodyDesc, BodyId, BodyKind, PlatformerController, PlatformerInput, PlatformerSettings, SensorEvent, Shape2D, World2D};
use rail_raster::{draw_sprites, FrameParams};
use rail_render::{BitmapFont, Camera2D, Frame2D, Image, Sprite, SpriteList, TextureHandle, TextureStore, TileMap};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;

/// `#` ground, `C` coin, `B` pushable crate, `^` spikes, `F` flag, `P` start.
const LEVEL: [&str; 14] = [
    "............................................................................",
    "............................................................................",
    "..................................C.C.C.....................................",
    "................................#######..........................C..........",
    "...........C.C...........................................#####..............",
    "........#######...............................C.............................",
    "......................C...............#####.................................",
    "..................#########.......................C.C..........#####........",
    "...................................B.........#########......................",
    "......C.....................................................................",
    ".P.......B...........C....##............................................F...",
    "#############...########^^^######..######..#########^##^##########..########",
    "#############...#################..######..######################..########",
    "#############...#################..######..######################..########",
];

const TILE: f32 = 1.0;
const SKY: u32 = 0x0068_a8e0;

fn atlas() -> Image {
    // 4 tiles of 8x8: 0 grass-top, 1 dirt, 2 spikes, 3 crate. Procedural pixels.
    let mut img = Image::new(32, 8, 0);
    for y in 0..8u32 {
        for x in 0..8u32 {
            let n = (x * 7 + y * 13) % 5;
            let dirt = 0xff00_0000 | (0x7a + n * 6) << 16 | (0x52 + n * 4) << 8 | 0x30;
            img.set(x, y, if y < 2 { 0xff3c_b043 + (n << 8) } else { dirt });
            img.set(8 + x, y, dirt);
            let spike = (x as i32 - 3).unsigned_abs() * 2 <= y && (x as i32 - 4).unsigned_abs() * 2 <= y + 1;
            img.set(16 + x, y, if spike { 0xffc8_ccd4 } else { 0 });
            let edge = x == 0 || y == 0 || x == 7 || y == 7 || x == y || x == 7 - y;
            img.set(24 + x, y, if edge { 0xff6b_4420 } else { 0xffa0_6a35 });
        }
    }
    img
}

pub struct PlatformerScene {
    world: World2D,
    ctl: PlatformerController,
    player_body: BodyId,
    map: TileMap,
    textures: TextureStore,
    font: BitmapFont,
    crate_tex: TextureHandle,
    list: SpriteList,
    camera: Camera2D,
    coins: Vec<(BodyId, Vec2, bool)>,
    crates: Vec<BodyId>,
    spikes: Vec<u32>,
    flag: Option<BodyId>,
    start: Vec2,
    step: FixedTimestep,
    alpha: f32,
    time: f32,
    collected: u32,
    deaths: u32,
    finished_at: Option<f32>,
    bot: bool,
    bot_jump_hold: u32,
    jump_latch: bool,
    text: TextBuf<64>,
}

impl PlatformerScene {
    pub fn new(bot: bool) -> Self {
        let h = LEVEL.len();
        let w = LEVEL.iter().map(|r| r.len()).max().unwrap_or(0);
        let at = |x: usize, y: usize| LEVEL[y].as_bytes().get(x).copied().unwrap_or(b'.');
        let mut textures = TextureStore::new();
        let atlas_h = textures.add(atlas());
        let font_tex = textures.add(BitmapFont::atlas_from_3x5(rail_ui::glyph));
        let crate_tex = atlas_h;
        let mut tiles = vec![0u16; w * h];
        for y in 0..h {
            for x in 0..w {
                tiles[y * w + x] = match at(x, y) {
                    b'#' if y > 0 && at(x, y - 1) == b'#' => 2,
                    b'#' => 1,
                    b'^' => 3,
                    _ => 0,
                };
            }
        }
        let origin = Vec2::new(0.0, 0.0);
        let map = TileMap { w: w as u32, h: h as u32, tiles, tile_size: TILE, origin, atlas: atlas_h, atlas_cols: 4, tile_px: 8, layer: 0 };
        let mut world = World2D::new(512, 512, 8);
        let top_left = Vec2::new(origin.x, origin.y + h as f32 * TILE);
        world.add_grid_solids(w, h, TILE, top_left, |x, y| at(x, y) == b'#', 1);
        let mut coins = Vec::new();
        let mut crates = Vec::new();
        let mut spikes = Vec::new();
        let mut flag = None;
        let mut start = Vec2::new(2.0, 4.0);
        for y in 0..h {
            for x in 0..w {
                let c = map.tile_center(x as u32, y as u32);
                match at(x, y) {
                    b'C' => {
                        let id = world.add(&BodyDesc { kind: BodyKind::Static, sensor: true, shape: Shape2D::Circle { r: 0.3 }, pos: c, ..Default::default() }).expect("capacity");
                        coins.push((id, c, false));
                    }
                    b'B' => crates.push(world.add(&BodyDesc { shape: Shape2D::Box { half: Vec2::splat(0.45) }, pos: c, mass: 2.0, friction: 0.6, ..Default::default() }).expect("capacity")),
                    b'^' => {
                        let id = world.add(&BodyDesc { kind: BodyKind::Static, sensor: true, shape: Shape2D::Box { half: Vec2::new(0.45, 0.3) }, pos: c - Vec2::new(0.0, 0.2), ..Default::default() }).expect("capacity");
                        spikes.push(id.index);
                    }
                    b'F' => flag = world.add(&BodyDesc { kind: BodyKind::Static, sensor: true, shape: Shape2D::Box { half: Vec2::new(0.4, 1.0) }, pos: c, ..Default::default() }),
                    b'P' => start = c,
                    _ => {}
                }
            }
        }
        let half = Vec2::new(0.3, 0.45);
        let player_body = world.add(&BodyDesc { kind: BodyKind::Kinematic, shape: Shape2D::Box { half }, pos: start, layer: 2, ..Default::default() }).expect("capacity");
        let mut ctl = PlatformerController::new(start, half, PlatformerSettings { solid_mask: 1, ..Default::default() });
        ctl.body = Some(player_body);
        Self {
            world,
            ctl,
            player_body,
            map,
            textures,
            font: BitmapFont { tex: font_tex, glyph_w: 3, glyph_h: 5 },
            crate_tex,
            list: SpriteList::with_capacity(4096),
            camera: Camera2D { center: start, zoom: 16.0 },
            coins,
            crates,
            spikes,
            flag,
            start,
            step: FixedTimestep::new(60.0, 5),
            alpha: 0.0,
            time: 0.0,
            collected: 0,
            deaths: 0,
            finished_at: None,
            bot,
            bot_jump_hold: 0,
            jump_latch: false,
            text: TextBuf::new(),
        }
    }

    fn solid_at(&self, p: Vec2) -> bool {
        !self.world.box_free(p, Vec2::splat(0.2), 1, Some(self.player_body))
    }

    fn hazard_at(&self, x: f32) -> bool {
        let tx = (x / TILE).floor() as i32;
        (0..LEVEL.len() as i32).any(|y| self.map.get(tx, y) == 3)
    }

    /// Autopilot: run right; jump late (at the edge) over gaps and spikes,
    /// and at walls.
    fn bot_input(&mut self) -> PlatformerInput {
        let p = self.ctl.pos;
        let front = p.x + self.ctl.half.x;
        let wall = self.solid_at(Vec2::new(front + 0.6, p.y)) || self.solid_at(Vec2::new(front + 0.6, p.y + 0.6));
        let next = front + 0.25;
        let gap = !self.solid_at(Vec2::new(next, p.y - 0.9)) && !self.solid_at(Vec2::new(next, p.y - 2.0));
        let danger = self.hazard_at(next) || self.hazard_at(next + 0.5);
        let want = self.ctl.on_ground && (wall || gap || danger);
        if want {
            self.bot_jump_hold = 26;
        }
        let held = self.bot_jump_hold > 0;
        self.bot_jump_hold = self.bot_jump_hold.saturating_sub(1);
        PlatformerInput { move_x: 1.0, jump_pressed: want, jump_held: held }
    }

    fn respawn(&mut self) {
        self.deaths += 1;
        self.ctl.pos = self.start;
        self.ctl.prev_pos = self.start;
        self.ctl.vel = Vec2::ZERO;
    }
}

impl Scene for PlatformerScene {
    fn name(&self) -> &'static str {
        "platformer"
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        self.time += dt;
        let jump_now = input.held(Action::JUMP);
        let human = PlatformerInput {
            move_x: (input.held(Action::MOVE_RIGHT) as i32 - input.held(Action::MOVE_LEFT) as i32) as f32,
            jump_pressed: jump_now && !self.jump_latch,
            jump_held: jump_now,
        };
        self.jump_latch = jump_now;
        for _ in 0..self.step.advance(dt) {
            let inp = if self.bot { self.bot_input() } else { human };
            if self.finished_at.is_some() {
                break;
            }
            self.ctl.step(&self.world, inp, self.step.dt);
            if let Some(b) = self.world.get_mut(self.player_body) {
                b.prev_pos = b.pos;
                b.pos = self.ctl.pos;
                b.vel = self.ctl.vel;
            }
            self.world.step(self.step.dt);
            // Kinematic bodies integrate their velocity in step(); pin it back.
            if let Some(b) = self.world.get_mut(self.player_body) {
                b.pos = self.ctl.pos;
            }
            let mut died = self.ctl.pos.y < -3.0;
            for e in self.world.sensor_events() {
                if let SensorEvent::Enter { sensor, body } = *e {
                    if body != self.player_body.index {
                        continue;
                    }
                    if let Some(c) = self.coins.iter_mut().find(|c| c.0.index == sensor && !c.2) {
                        c.2 = true;
                        self.collected += 1;
                    } else if self.spikes.contains(&sensor) {
                        died = true;
                    } else if self.flag.is_some_and(|f| f.index == sensor) {
                        self.finished_at = Some(self.time);
                    }
                }
            }
            if died {
                self.respawn();
            }
        }
        self.alpha = self.step.alpha();
        let target = self.ctl.render_pos(self.alpha) + Vec2::new(3.0, 1.0);
        self.camera.center = self.camera.center.lerp(target, (dt * 6.0).min(1.0));
    }

    fn render(&mut self, eng: &mut Engine) {
        // No 3D content: clear only (the 2D pass draws everything).
        let params = FrameParams { width: eng.fb.width(), height: eng.fb.height(), clear_color: SKY, ..Default::default() };
        eng.r.begin_frame(&rail_math::Mat4::IDENTITY, &rail_math::Mat4::IDENTITY, params);
    }

    fn render_2d(&mut self, eng: &mut Engine) {
        let (w, h) = (eng.fb.width(), eng.fb.height());
        self.camera.zoom = h as f32 / 13.0;
        self.list.clear();
        // Parallax hills (solid sprites).
        for k in 0..8 {
            let x = (k as f32 * 14.0) + self.camera.center.x * 0.5 - 30.0;
            self.list.push(Sprite::solid(Vec2::new(x, 4.0), Vec2::new(10.0, 6.0), 0xff5a_96c8, -10));
        }
        self.map.emit(&self.camera, w, h, &mut self.list);
        for (_, p, taken) in &self.coins {
            if !taken {
                let bob = (self.time * 4.0 + p.x).sin() * 0.08;
                self.list.push(Sprite::solid(*p + Vec2::new(0.0, bob), Vec2::new(0.45, 0.45), 0xfff0_c030, 2));
            }
        }
        for id in &self.crates {
            if let Some(b) = self.world.get(*id) {
                let mut s = Sprite::textured(self.crate_tex, b.render_pos(self.alpha), Vec2::splat(0.9), 3);
                s.src = [24, 0, 8, 8];
                self.list.push(s);
            }
        }
        if let Some(f) = self.flag.and_then(|f| self.world.get(f)) {
            self.list.push(Sprite::solid(f.pos - Vec2::new(0.3, 0.0), Vec2::new(0.1, 2.0), 0xffe0_e0e0, 2));
            self.list.push(Sprite::solid(f.pos + Vec2::new(0.05, 0.7), Vec2::new(0.6, 0.4), 0xffe0_3030, 2));
        }
        let p = self.ctl.render_pos(self.alpha);
        let mut body = Sprite::solid(p, self.ctl.half * 2.0, 0xff30_50d0, 5);
        body.flip_x = self.ctl.facing < 0.0;
        self.list.push(body);
        self.list.push(Sprite::solid(p + Vec2::new(0.1 * self.ctl.facing, 0.2), Vec2::new(0.15, 0.12), 0xffff_ffff, 6));
        self.text.clear();
        let _ = write!(self.text, "COINS {}/{}  DEATHS {}", self.collected, self.coins.len(), self.deaths);
        let (lo, hi) = self.camera.view_rect(w, h);
        self.list.text(&self.font, self.text.as_str(), Vec2::new(lo.x + 0.5, hi.y - 0.8), 0.12, 0xffff_ffff, 20);
        if let Some(t) = self.finished_at {
            self.text.clear();
            let _ = write!(self.text, "LEVEL CLEAR {t:.1} S");
            self.list.text(&self.font, self.text.as_str(), Vec2::new(self.camera.center.x - 3.0, self.camera.center.y + 2.0), 0.18, 0xffff_e080, 20);
        }
        let frame = Frame2D { camera: self.camera, clear: Some(SKY) };
        self.list.sort();
        draw_sprites(&mut eng.fb, &frame, &self.textures, &self.list);
    }

    fn hud(&mut self, c: &mut Canvas) {
        c.text_shadow(8, c.h as i32 - 20, 1, 0xffffff, "A/D MOVE  SPACE JUMP (HOLD = HIGHER)  F3 STATS");
    }

    fn report(&self) -> Option<String> {
        let s = self.world.stats;
        Some(format!(
            "platformer: coins {}/{} | deaths {} | flag {} | {} bodies, {} contacts | {} sprites/frame, {} batches",
            self.collected,
            self.coins.len(),
            self.deaths,
            match self.finished_at {
                Some(t) => format!("reached in {t:.1} s"),
                None => format!("not reached (x = {:.1})", self.ctl.pos.x),
            },
            s.bodies,
            s.contacts,
            self.list.len(),
            self.list.batches()
        ))
    }
}

