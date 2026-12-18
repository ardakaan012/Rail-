//! Stage 5: the extraction raid.
//!
//! Spawn, loot the map, survive the scavs, reach the extraction zone and hold
//! it for 5 s before the raid timer runs out. Dying loses the loot. Same
//! world and physics in both camera modes; V/Tab switches TopDown (limited
//! vision cone, enemies only drawn when seen) and FirstPerson (full precision).
//! `--bot` (default in headless runs) lets an autopilot play for benchmarks.

use crate::actors::{body_matrix, body_xf, draw_body, ray_vs_body, HumanoidMeshes};
use rail_app::Engine;
use rail_scene::Level;
use rail_scene::{NavGrid, Path};
use rail_app::Scene;
use rail_camera::{map_controls, CameraMode, CameraRig, ControlSettings, VisionCone};
use rail_core::FixedTimestep;
use rail_input::{Action, ActionState};
use rail_scene::GridMap;
use crate::actors::humanoid;
use rail_fx::{BodyDef, BodyState, GoreSettings, GoreSystem, GIB_USER};
use rail_math::{angle_diff, Mat4, Quat, Rng, Vec3};
use rail_physics::{
    ray_aabb, Aabb, CharacterController, HitKind, MoveInput, MoveSettings, PropDesc, QueryFilter,
};
use rail_audio::AudioStub;
use rail_raster::{FrameParams, Mesh, Shading};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::time::Instant;

mod ai;
mod bot;
pub mod controls;
mod hud;
mod render;
pub mod sfx;
mod weapon;

use ai::next_waypoint;
use controls::{GameActions, PlayerIntent};

pub const MAP_SRC: &str = include_str!("../../assets/raid.rscn");

/// Read the level grid from a scene file (`GridMap` custom node) or, for
/// older content, a plain `.map` text grid.
pub fn load_level_map(src: &str) -> Result<GridMap, String> {
    let body = src.lines().map(str::trim_start).find(|l| !l.is_empty() && !l.starts_with("//")).unwrap_or("");
    if !body.starts_with("Scene") {
        return GridMap::parse(src, b'#');
    }
    let mut lib = rail_scene::MeshLibrary::new(".");
    let mut store = rail_render::MeshStore::new();
    let mut res = lib.bind(&mut store);
    let doc = rail_scene::SceneDoc::parse(src, &mut res)?;
    let grid_id = rail_scene::SceneResources::custom_id(&mut res, "GridMap");
    let i = doc
        .prefab
        .nodes
        .iter()
        .position(|n| n.kind == rail_scene::NodeKind::Custom(grid_id))
        .ok_or("scene has no GridMap node")?;
    let data = doc.data(i).ok_or("GridMap node has no data")?;
    GridMap::from_value(&doc.name, data, b'#')
}

const MAX_ENEMIES: usize = 24;
const MAX_LOOT: usize = 40;
const MAX_TRACERS: usize = 24;
const RAID_TIME: f32 = 480.0;
const EXTRACT_TIME: f32 = 5.0;
const CRATE_USER: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ai {
    Patrol,
    Alert,
    Engage,
    Chase,
    Search,
    Dead,
}

#[derive(Clone, Copy)]
struct Enemy {
    active: bool,
    ctrl: CharacterController,
    yaw: f32,
    body: BodyState,
    hp: f32,
    ai: Ai,
    ai_t: f32,
    think: f32,
    sees: bool,
    last_seen: Vec3,
    reaction: f32,
    burst: u32,
    shot_cd: f32,
    path: Path,
    goal: Vec3,
    home: Vec3,
    repath: f32,
    fall: f32,
    visible: bool,
    walk_phase: f32,
    stuck_t: f32,
    last_pos: Vec3,
}

#[derive(Clone, Copy, Default)]
struct Loot {
    pos: Vec3,
    value: u32,
    kind: u8,
    taken: bool,
    active: bool,
}

#[derive(Clone, Copy, Default)]
struct Tracer {
    a: Vec3,
    b: Vec3,
    t: f32,
    enemy: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Raid {
    Playing,
    Extracted(f32),
    Dead(f32),
}

#[derive(Clone, Copy)]
struct Weapon {
    mag: u32,
    reserve: u32,
    cooldown: f32,
    reload: f32,
    kick: f32,
}

const MAG: u32 = 30;
const LOOT_NAMES: [&str; 5] = ["CASH", "GPU", "INTEL", "WATCH", "MEDKIT"];

#[derive(Default)]
struct BotState {
    path: Path,
    goal: Vec3,
    think: f32,
    toggle: f32,
    stuck_t: f32,
    last_pos: Vec3,
    side: f32,
    side_t: f32,
}

#[derive(Default, Clone, Copy)]
struct Stats {
    raids: u32,
    extracted: u32,
    deaths: u32,
    kills: u32,
    headshots: u32,
    severed: u32,
    shots: u32,
    hits: u32,
    banked: u32,
}

pub struct GameScene {
    map: GridMap,
    nav: NavGrid,
    level: Level,
    def: BodyDef,
    enemy_mesh: HumanoidMeshes,
    player_mesh: HumanoidMeshes,
    loot_mesh: [Mesh; 5],
    unit_cube: Mesh,
    gun: Mesh,
    beacon: Mesh,

    spawn: Vec3,
    enemy_spawns: Vec<Vec3>,
    loot_spawns: Vec<(Vec3, u8)>,
    crate_spawns: Vec<Vec3>,
    extract: Aabb,

    enemies: Vec<Enemy>,
    loot: Vec<Loot>,
    tracers: [Tracer; MAX_TRACERS],
    tracer_head: usize,
    gore: GoreSystem,

    rig: CameraRig,
    cone: VisionCone,
    controls: ControlSettings,
    intent: PlayerIntent,
    actions: GameActions,
    step: FixedTimestep,
    alpha: f32,
    view: Mat4,
    proj: Mat4,
    rng: Rng,

    player: CharacterController,
    hp: f32,
    weapon: Weapon,
    carried: u32,
    carried_n: u32,
    dmg_flash: f32,
    hit_marker: f32,
    muzzle: f32,
    raid: Raid,
    raid_time: f32,
    extract_t: f32,
    interact_latch: bool,
    player_body: BodyState,
    player_fall: f32,

    feed: [(TextBuf<40>, f32); 4],
    text: TextBuf<96>,
    audio: AudioStub,
    bot_on: bool,
    bot: BotState,
    stats: Stats,
    budget_ms: f32,
    gore_max: f32,
    buckets: [(f64, u32); 3],
    sim_ms: (f64, u32),
    seed: u32,
    /// Hot reload: watcher + level file path (`--watch`).
    watch: Option<(rail_assets::FileWatcher, String)>,
}

fn walkable(t: u8) -> bool {
    b".PELMXdC".contains(&t)
}

impl GameScene {
    pub fn new(map_src: &str, bot: bool, budget_ms: f32, seed: u32) -> Result<Self, String> {
        let map = load_level_map(map_src)?;
        let cell = map.cell;
        let half_x = map.width as f32 * cell * 0.5;
        let half_z = map.height as f32 * cell * 0.5;
        let mut level = Level::new(half_x, half_z, 1.0, Vec3::new(0.34, 0.35, 0.32), 160, seed);
        let wall = Vec3::new(0.52, 0.5, 0.46);
        let run_box = |level: &mut Level, x0: usize, x1: usize, y: usize, h: f32, col: Vec3| {
            let (ax, az) = map.cell_center(x0, y);
            let (bx, _) = map.cell_center(x1, y);
            let c = Vec3::new((ax + bx) * 0.5, h * 0.5, az);
            level.add_box(c, Vec3::new((bx - ax) * 0.5 + cell * 0.5, h * 0.5, cell * 0.5), col);
        };
        for (x0, x1, y) in map.runs(b'#') {
            let shade = 0.92 + 0.08 * ((y * 7 + x0) % 5) as f32 / 4.0;
            run_box(&mut level, x0, x1, y, 3.0, wall * shade);
        }
        for (x0, x1, y) in map.runs(b'h') {
            run_box(&mut level, x0, x1, y, 1.1, Vec3::new(0.46, 0.48, 0.5));
        }
        for (x0, x1, y) in map.runs(b'T') {
            run_box(&mut level, x0, x1, y, 1.5, Vec3::new(0.42, 0.4, 0.36));
        }
        for (x0, x1, y) in map.runs(b'R') {
            let (ax, az) = map.cell_center(x0, y);
            let (bx, _) = map.cell_center(x1, y);
            let len = bx - ax + cell;
            level.add_ramp(Vec3::new((ax + bx) * 0.5, 0.0, az), 0.0, len, cell, 1.5, Vec3::new(0.5, 0.47, 0.4));
        }
        for (x, y) in map.find(b'c') {
            let (cx, cz) = map.cell_center(x, y);
            level.add_box(Vec3::new(cx, 0.6, cz), Vec3::new(0.85, 0.6, 0.85), Vec3::new(0.6, 0.44, 0.26));
        }
        for (x, y) in map.find(b'p') {
            let (cx, cz) = map.cell_center(x, y);
            level.add_box(Vec3::new(cx, 1.5, cz), Vec3::new(0.45, 1.5, 0.45), Vec3::new(0.44, 0.46, 0.5));
        }
        level.finish();

        let at = |(x, y): (usize, usize)| {
            let (cx, cz) = map.cell_center(x, y);
            Vec3::new(cx, 0.0, cz)
        };
        let spawn = map.find(b'P').next().map(at).ok_or("map has no P (player spawn)")?;
        let enemy_spawns: Vec<Vec3> = map.find(b'E').map(at).take(MAX_ENEMIES).collect();
        let mut loot_spawns: Vec<(Vec3, u8)> = map.find(b'L').map(|c| (at(c), 0)).collect();
        loot_spawns.extend(map.find(b'M').map(|c| (at(c), 4)));
        let crate_spawns: Vec<Vec3> = map.find(b'C').map(at).collect();
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for c in map.find(b'X') {
            let p = at(c);
            lo = lo.min(p - Vec3::new(cell * 0.5, 0.0, cell * 0.5));
            hi = hi.max(p + Vec3::new(cell * 0.5, 2.0, cell * 0.5));
        }
        if lo.x > hi.x {
            return Err("map has no X (extraction)".into());
        }
        let nav = NavGrid::new(&map, walkable);
        let def = crate::actors::humanoid_def();
        let enemy_mesh = HumanoidMeshes::new(&def, Vec3::new(0.8, 0.62, 0.48), Vec3::new(0.42, 0.4, 0.26), Vec3::new(0.3, 0.3, 0.25));
        let player_mesh = HumanoidMeshes::new(&def, Vec3::new(0.85, 0.66, 0.52), Vec3::new(0.2, 0.3, 0.42), Vec3::new(0.18, 0.2, 0.26));
        let loot_box = |h: Vec3, c: Vec3, stripe: Vec3| {
            let mut m = Mesh::new();
            m.push_box(-h, h, [c * 0.8, c * 0.8, c * 1.1, c * 0.5, c, c * 0.9]);
            let s = Vec3::new(h.x * 1.02, h.y * 0.3, h.z * 1.02);
            m.push_box(-s + Vec3::new(0.0, h.y * 0.2, 0.0), s + Vec3::new(0.0, h.y * 0.2, 0.0), [stripe; 6]);
            m.finish()
        };
        let loot_mesh = [
            loot_box(Vec3::new(0.18, 0.06, 0.1), Vec3::new(0.3, 0.6, 0.3), Vec3::new(0.2, 0.45, 0.2)),
            loot_box(Vec3::new(0.2, 0.05, 0.12), Vec3::new(0.15, 0.15, 0.17), Vec3::new(0.2, 0.9, 0.3)),
            loot_box(Vec3::new(0.15, 0.03, 0.2), Vec3::new(0.3, 0.4, 0.8), Vec3::new(0.85, 0.85, 0.85)),
            loot_box(Vec3::new(0.06, 0.03, 0.06), Vec3::new(0.95, 0.78, 0.25), Vec3::new(0.3, 0.25, 0.1)),
            loot_box(Vec3::new(0.15, 0.1, 0.1), Vec3::new(0.92, 0.92, 0.9), Vec3::new(0.85, 0.1, 0.1)),
        ];
        let dummy_enemy = Enemy {
            active: false,
            ctrl: CharacterController::new(Vec3::ZERO, MoveSettings::default()),
            yaw: 0.0,
            body: BodyState::new(&def),
            hp: 0.0,
            ai: Ai::Dead,
            ai_t: 0.0,
            think: 0.0,
            sees: false,
            last_seen: Vec3::ZERO,
            reaction: 0.0,
            burst: 0,
            shot_cd: 0.0,
            path: Path::default(),
            goal: Vec3::ZERO,
            home: Vec3::ZERO,
            repath: 0.0,
            fall: 0.0,
            visible: false,
            walk_phase: 0.0,
            stuck_t: 0.0,
            last_pos: Vec3::ZERO,
        };
        let mut s = Self {
            map,
            nav,
            level,
            enemy_mesh,
            player_mesh,
            loot_mesh,
            unit_cube: Mesh::cuboid(Vec3::ONE, Vec3::ONE),
            gun: Mesh::cuboid(Vec3::new(0.035, 0.05, 0.32), Vec3::new(0.14, 0.14, 0.15)),
            beacon: Mesh::cuboid(Vec3::new(0.08, 1.5, 0.08), Vec3::new(0.3, 1.0, 0.4)),
            spawn,
            enemy_spawns,
            loot_spawns,
            crate_spawns,
            extract: Aabb::new(lo, hi),
            enemies: vec![dummy_enemy; MAX_ENEMIES],
            loot: vec![Loot::default(); MAX_LOOT],
            tracers: [Tracer::default(); MAX_TRACERS],
            tracer_head: 0,
            gore: GoreSystem::new(GoreSettings { max_gibs: 36, ..Default::default() }, seed ^ 0x55),
            rig: CameraRig::new(CameraMode::TopDown),
            cone: VisionCone::default(),
            controls: ControlSettings::default(),
            intent: PlayerIntent::default(),
            actions: GameActions::default(),
            step: FixedTimestep::new(60.0, 5),
            alpha: 0.0,
            view: Mat4::IDENTITY,
            proj: Mat4::IDENTITY,
            rng: Rng::new(seed),
            player: CharacterController::new(spawn, MoveSettings::default()),
            hp: 100.0,
            weapon: Weapon { mag: MAG, reserve: 150, cooldown: 0.0, reload: 0.0, kick: 0.0 },
            carried: 0,
            carried_n: 0,
            dmg_flash: 0.0,
            hit_marker: 0.0,
            muzzle: 0.0,
            raid: Raid::Playing,
            raid_time: RAID_TIME,
            extract_t: 0.0,
            interact_latch: false,
            player_body: BodyState::new(&def),
            player_fall: 0.0,
            def,
            feed: Default::default(),
            text: TextBuf::new(),
            audio: AudioStub::default(),
            bot_on: bot,
            bot: BotState::default(),
            stats: Stats::default(),
            budget_ms,
            gore_max: 1.0,
            buckets: [(0.0, 0); 3],
            sim_ms: (0.0, 0),
            seed,
            watch: None,
        };
        s.start_raid();
        Ok(s)
    }

    /// Reset everything for a new raid. Reuses all storage.
    fn start_raid(&mut self) {
        self.stats.raids += 1;
        self.gore.clear(&mut self.level.world);
        self.level.reset_floor();
        // Crates back to their spawns.
        let ids: [Option<rail_physics::PropId>; 160] = {
            let mut a = [None; 160];
            for (i, p) in self.level.world.props().iter().enumerate().take(160) {
                if p.alive {
                    a[i] = Some(rail_physics::PropId { index: i as u32, gen: p.gen });
                }
            }
            a
        };
        for id in ids.into_iter().flatten() {
            self.level.world.remove_prop(id);
        }
        for i in 0..self.crate_spawns.len() {
            let p = self.crate_spawns[i];
            self.level.world.spawn_prop(
                &PropDesc {
                    pos: p + Vec3::new(0.0, 0.5, 0.0),
                    half: Vec3::splat(0.5),
                    lock_rotation: true,
                    solid_to_characters: true,
                    mass: 30.0,
                    friction: 0.7,
                    user: CRATE_USER,
                    ..Default::default()
                },
                false,
            );
        }
        self.player.teleport(self.spawn);
        self.player.crouched = false;
        self.hp = 100.0;
        self.weapon = Weapon { mag: MAG, reserve: 150, cooldown: 0.0, reload: 0.0, kick: 0.0 };
        self.carried = 0;
        self.carried_n = 0;
        self.raid = Raid::Playing;
        self.raid_time = RAID_TIME;
        self.extract_t = 0.0;
        self.player_body = BodyState::new(&self.def);
        self.player_fall = 0.0;
        self.rig.yaw = 0.0;
        for e in self.enemies.iter_mut() {
            e.active = false;
        }
        for i in 0..self.enemy_spawns.len() {
            let p = self.enemy_spawns[i];
            let yaw = self.rng.range(-3.1, 3.1);
            let e = &mut self.enemies[i];
            e.active = true;
            e.ctrl = CharacterController::new(p, MoveSettings { walk_speed: 2.2, sprint_speed: 4.6, ..Default::default() });
            e.yaw = yaw;
            e.body = BodyState::new(&self.def);
            e.hp = 100.0;
            e.ai = Ai::Patrol;
            e.ai_t = 0.0;
            e.think = self.rng.range(0.0, 0.3);
            e.sees = false;
            e.reaction = 0.0;
            e.burst = 3;
            e.shot_cd = 0.0;
            e.path.clear();
            e.home = p;
            e.goal = p;
            e.repath = self.rng.range(0.0, 2.0);
            e.fall = 0.0;
            e.visible = false;
            e.stuck_t = 0.0;
            e.last_pos = p;
        }
        for l in self.loot.iter_mut() {
            l.active = false;
        }
        for i in 0..self.loot_spawns.len().min(MAX_LOOT) {
            let (p, kind) = self.loot_spawns[i];
            let kind = if kind == 4 { 4 } else { (self.rng.next_u32() % 4) as u8 };
            let value = match kind {
                0 => 400 + self.rng.next_u32() % 400,
                1 => 2200 + self.rng.next_u32() % 800,
                2 => 1000 + self.rng.next_u32() % 500,
                3 => 700 + self.rng.next_u32() % 400,
                _ => 0,
            };
            self.loot[i] = Loot { pos: p + Vec3::new(0.0, 0.35, 0.0), value, kind, taken: false, active: true };
        }
        self.bot = BotState { toggle: 6.0, ..Default::default() };
    }

    fn push_feed(&mut self, msg: &str) {
        self.feed.rotate_right(1);
        self.feed[0].0.clear();
        let _ = self.feed[0].0.write_str(msg);
        self.feed[0].1 = 3.0;
    }

    fn add_tracer(&mut self, a: Vec3, b: Vec3, enemy: bool) {
        self.tracers[self.tracer_head] = Tracer { a, b, t: 0.06, enemy };
        self.tracer_head = (self.tracer_head + 1) % MAX_TRACERS;
    }

    fn eye(&self) -> Vec3 {
        self.player.pos + Vec3::new(0.0, if self.player.crouched { 1.0 } else { self.rig.settings.eye_height }, 0.0)
    }

    fn muzzle_pos(&self) -> Vec3 {
        let q = Quat::from_yaw_pitch(self.rig.yaw, if self.rig.mode == CameraMode::FirstPerson { self.rig.pitch } else { 0.0 });
        if self.rig.eased() > 0.5 {
            self.eye() + q.rotate(Vec3::new(0.2, -0.18, -0.75))
        } else {
            self.player.pos + q.rotate(Vec3::new(0.28, 1.25, -0.75))
        }
    }

    /// Line of sight between two points against static geometry and solid props.
    fn los(&self, a: Vec3, b: Vec3) -> bool {
        let d = b - a;
        let len = d.length();
        if len < 1e-3 {
            return true;
        }
        self.level.world.raycast(a, d * (1.0 / len), len, QueryFilter::CHARACTER).is_none_or(|h| h.t >= len - 0.25)
    }

    // ------------------------------------------------------------ fixed step

    fn tick(&mut self, h: f32) {
        // Timers.
        self.dmg_flash = (self.dmg_flash - h).max(0.0);
        self.hit_marker = (self.hit_marker - h).max(0.0);
        self.muzzle = (self.muzzle - h).max(0.0);
        for f in self.feed.iter_mut() {
            f.1 -= h;
        }
        for t in self.tracers.iter_mut() {
            t.t -= h;
        }
        match self.raid {
            Raid::Playing => {
                self.raid_time -= h;
                if self.raid_time <= 0.0 {
                    self.raid = Raid::Dead(0.0);
                    self.stats.deaths += 1;
                    self.push_feed("MISSING IN ACTION");
                }
            }
            Raid::Extracted(t) => {
                self.raid = Raid::Extracted(t + h);
                if t > 4.0 {
                    self.start_raid();
                }
            }
            Raid::Dead(t) => {
                self.raid = Raid::Dead(t + h);
                self.player_fall = (self.player_fall + h * 2.5).min(1.0);
                if t > 4.0 {
                    self.start_raid();
                }
            }
        }
        let playing = self.raid == Raid::Playing;
        // Player movement.
        let mi = if playing {
            MoveInput { wish_dir: self.intent.move_dir, sprint: self.intent.sprint, jump: self.intent.jump, crouch: self.intent.crouch }
        } else {
            MoveInput::default()
        };
        self.player.step(&mut self.level.world, &mi, h);
        // Weapon.
        let w = &mut self.weapon;
        w.cooldown = (w.cooldown - h).max(0.0);
        w.kick = (w.kick - h * 12.0).max(0.0);
        if w.reload > 0.0 {
            w.reload -= h;
            if w.reload <= 0.0 {
                let take = (MAG - w.mag).min(w.reserve);
                w.mag += take;
                w.reserve -= take;
                w.reload = 0.0;
            }
        }
        if playing {
            if self.intent.reload && w.reload <= 0.0 && w.mag < MAG && w.reserve > 0 {
                w.reload = 2.0;
            }
            if self.intent.fire {
                self.player_fire();
            }
        }
        self.update_enemies(h);
        self.level.world.step(h);
        self.gore.update(h, &mut self.level.world);
        let level = &mut self.level;
        self.gore.drain_splats(|s| {
            if s.normal.y > 0.7 && s.pos.y < 0.1 {
                level.paint_floor(s.pos, s.radius.min(1.0), rail_fx::BLOOD_COLOR, 0.3);
            }
        });
        if !playing {
            return;
        }
        // Loot pickup.
        if self.intent.interact && !self.interact_latch {
            let p = self.player.pos;
            if let Some(i) = (0..self.loot.len())
                .filter(|&i| self.loot[i].active && !self.loot[i].taken)
                .find(|&i| (self.loot[i].pos - p).xz().length() < 1.6)
            {
                let l = &mut self.loot[i];
                l.taken = true;
                if l.kind == 4 {
                    self.hp = (self.hp + 50.0).min(100.0);
                } else {
                    self.carried += l.value;
                    self.carried_n += 1;
                }
                let (name, value) = (LOOT_NAMES[l.kind as usize], l.value);
                let mut msg = TextBuf::<40>::new();
                let _ = write!(msg, "+{} ${}", name, value);
                self.push_feed(msg.as_str());
                self.audio.play(sfx::PICKUP, [p.x, p.y, p.z], 1.0);
            }
        }
        self.interact_latch = self.intent.interact && !self.bot_on;
        // Extraction.
        let p = self.player.pos;
        let inside = p.x > self.extract.min.x && p.x < self.extract.max.x && p.z > self.extract.min.z && p.z < self.extract.max.z;
        if inside {
            self.extract_t += h;
            if self.extract_t >= EXTRACT_TIME {
                self.raid = Raid::Extracted(0.0);
                self.stats.extracted += 1;
                self.stats.banked += self.carried;
                self.push_feed("EXTRACTED");
                self.audio.play(sfx::EXTRACT, [p.x, p.y, p.z], 1.0);
            }
        } else {
            self.extract_t = 0.0;
        }
    }

    fn mode_bucket(&self) -> usize {
        if self.rig.is_blending() {
            1
        } else if self.rig.mode == CameraMode::FirstPerson {
            2
        } else {
            0
        }
    }
}

impl GameScene {
    /// Watch the level file and rebuild the raid when it changes.
    pub fn enable_hot_reload(&mut self, path: &str) {
        let mut w = rail_assets::FileWatcher::new(0.5);
        w.watch(path);
        self.watch = Some((w, path.to_string()));
    }

    fn poll_hot_reload(&mut self, dt: f32) {
        let Some((w, path)) = self.watch.as_mut() else { return };
        if w.poll(dt as f64).is_empty() {
            return;
        }
        let path = path.clone();
        let res = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|src| GameScene::new(&src, self.bot_on, self.budget_ms, self.seed));
        match res {
            Ok(mut fresh) => {
                fresh.actions = self.actions;
                fresh.watch = self.watch.take();
                *self = fresh;
                eprintln!("hot reload: {path} reloaded");
            }
            Err(e) => eprintln!("hot reload: {path}: {e} (keeping the current level)"),
        }
    }
}

impl Scene for GameScene {
    fn name(&self) -> &'static str {
        "game"
    }

    /// First-person look captures the mouse so it cannot leave the window.
    fn wants_cursor_grab(&self) -> bool {
        self.rig.mode == CameraMode::FirstPerson && !self.bot_on
    }

    fn configure_input(&mut self, map: &mut rail_input::InputMap) {
        self.actions = GameActions::register(map);
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        self.poll_hot_reload(dt);
        let t0 = Instant::now();
        let mut toggle = input.take_pressed(Action::TOGGLE_CAMERA);
        if self.bot_on {
            let (it, tg) = self.bot_intent(dt);
            self.intent = it;
            toggle |= tg;
        } else {
            let feet = self.player.render_pos(self.alpha);
            let view = map_controls(&mut self.rig, input, feet, &self.view, &self.proj, dt, &self.controls);
            self.intent = PlayerIntent::from_view(view).with_buttons(input, &self.actions);
        }
        if toggle {
            self.rig.toggle();
        }
        self.rig.update(dt);
        for _ in 0..self.step.advance(dt) {
            self.tick(self.step.dt);
        }
        self.alpha = self.step.alpha();
        // Top-down visibility: cone + line of sight. FPS: everything (z-buffer occludes).
        let eye = self.eye();
        let facing = self.rig.facing();
        let fps = self.rig.eased() > 0.5;
        for i in 0..self.enemies.len() {
            let e = self.enemies[i];
            if !e.active {
                continue;
            }
            let chest = e.ctrl.pos + Vec3::new(0.0, 1.2, 0.0);
            let vis = fps || (self.cone.contains(self.player.pos, facing, e.ctrl.pos) && self.los(eye, chest));
            self.enemies[i].visible = vis;
        }
        self.sim_ms.0 += t0.elapsed().as_secs_f64() * 1000.0;
        self.sim_ms.1 += 1;
    }

    fn render(&mut self, eng: &mut Engine) {
        self.render_world(eng);
    }

    fn hud(&mut self, c: &mut Canvas) {
        self.draw_hud(c);
    }

    fn observe_frame(&mut self, total_ms: f32) {
        self.gore.auto_adjust(total_ms, self.budget_ms);
        self.gore.lod.quality = self.gore.lod.quality.min(self.gore_max);
        let b = self.mode_bucket();
        self.buckets[b].0 += total_ms as f64;
        self.buckets[b].1 += 1;
    }

    fn report(&self) -> Option<String> {
        let s = self.stats;
        let avg = |(a, n): (f64, u32)| if n > 0 { a / n as f64 } else { 0.0 };
        let gs = self.gore.stats();
        Some(format!(
            "map '{}' {}x{} cells, {} enemies, {} loot spawns\n\
             raids {} | extracted {} (banked ${}) | died {} | kills {} (headshots {}) | limbs severed {} | accuracy {}/{}\n\
             sim (input+AI+physics+gore) {:.3} ms/frame | gore q {:.2}, {} particles, {} decals, {} gibs\n\
             frame by camera: top-down {:.3} ms ({} fr) | blending {:.3} ms ({} fr) | first-person {:.3} ms ({} fr)",
            self.map.name,
            self.map.width,
            self.map.height,
            self.enemy_spawns.len(),
            self.loot_spawns.len(),
            s.raids,
            s.extracted,
            s.banked,
            s.deaths,
            s.kills,
            s.headshots,
            s.severed,
            s.hits,
            s.shots,
            avg(self.sim_ms),
            gs.quality,
            gs.particles,
            gs.decals,
            gs.gibs,
            avg(self.buckets[0]),
            self.buckets[0].1,
            avg(self.buckets[1]),
            self.buckets[1].1,
            avg(self.buckets[2]),
            self.buckets[2].1,
        ))
    }
}
