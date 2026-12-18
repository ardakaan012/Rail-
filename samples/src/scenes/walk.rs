//! Sample 3: a 3D walking scene made of data. The level is a scene file
//! (`assets/walk/main.rscn`) with built-in meshes, an imported OBJ (arch)
//! and glTF (trees), two Rail Scripts (windmill, beacon) and an `Area` goal.
//! Nodes under "Solid" become static colliders; the character controller
//! walks on them; reaching the goal trigger finishes the walk. Scene,
//! scripts and models hot-reload while it runs.

use rail_app::{Engine, Scene};
use rail_camera::{map_controls, CameraMode, CameraRig, ControlSettings, ViewIntent};
use rail_core::FixedTimestep;
use rail_input::{Action, ActionState};
use rail_math::{Mat4, Quat, Vec3};
use rail_physics::{Aabb, CharacterController, MoveInput, MoveSettings, PhysicsWorld, TriggerEvent, TriggerSet};
use rail_raster::{replay, FrameParams, Mesh, Shading};
use rail_render::DrawList;
use rail_runtime::SceneRunner;
use rail_scene::{collect_draws_lod, NodeId, NodeKind};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::path::PathBuf;

pub fn default_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/walk/main.rscn")
}

const WAYPOINTS: [(f32, f32); 6] = [(-12.0, 19.0), (-4.0, 13.0), (0.0, 1.0), (10.0, -9.0), (18.0, -18.0), (18.0, -18.0)];

pub struct WalkScene {
    runner: SceneRunner,
    world: PhysicsWorld,
    triggers: TriggerSet,
    goal: Option<u16>,
    spawn: Vec3,
    player: CharacterController,
    rig: CameraRig,
    controls: ControlSettings,
    intent: ViewIntent,
    step: FixedTimestep,
    alpha: f32,
    view: Mat4,
    proj: Mat4,
    list: DrawList,
    body: Mesh,
    head: Mesh,
    bot: bool,
    waypoint: usize,
    built_for: u32,
    colliders: usize,
    time: f32,
    reached_at: Option<f32>,
    text: TextBuf<96>,
}

fn collect_solids(runner: &SceneRunner, node: NodeId, out: &mut Vec<Aabb>) {
    for c in runner.tree.children(node) {
        if let (Some(n), Some(m)) = (runner.tree.get(c), runner.tree.global(c)) {
            if let NodeKind::MeshInstance { mesh, .. } = n.kind {
                if let Some(mesh) = runner.meshes.get(mesh) {
                    let mut lo = Vec3::splat(f32::MAX);
                    let mut hi = Vec3::splat(f32::MIN);
                    for v in &mesh.vertices {
                        let p = m.transform_point(v.pos);
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                    if lo.x <= hi.x {
                        out.push(Aabb::new(lo, hi));
                    }
                }
            }
        }
        collect_solids(runner, c, out);
    }
}

impl WalkScene {
    pub fn new(path: PathBuf, bot: bool) -> Result<Self, String> {
        let runner = SceneRunner::load(&path, |_| {})?;
        let mut s = Self {
            runner,
            world: PhysicsWorld::new(8),
            triggers: TriggerSet::new(8, 4, 16),
            goal: None,
            spawn: Vec3::ZERO,
            player: CharacterController::new(Vec3::ZERO, MoveSettings::default()),
            rig: CameraRig::new(CameraMode::FirstPerson),
            controls: ControlSettings::default(),
            intent: ViewIntent::default(),
            step: FixedTimestep::new(60.0, 5),
            alpha: 0.0,
            view: Mat4::IDENTITY,
            proj: Mat4::IDENTITY,
            list: DrawList::with_capacity(4096),
            body: Mesh::cuboid(Vec3::new(0.3, 0.55, 0.2), Vec3::new(0.25, 0.4, 0.6)),
            head: Mesh::cuboid(Vec3::splat(0.17), Vec3::new(0.85, 0.7, 0.55)),
            bot,
            waypoint: 0,
            built_for: 0,
            colliders: 0,
            time: 0.0,
            reached_at: None,
            text: TextBuf::new(),
        };
        s.build_world(true);
        Ok(s)
    }

    /// Colliders and triggers from the scene (again after a hot reload).
    fn build_world(&mut self, respawn: bool) {
        let r = &self.runner;
        let mut world = PhysicsWorld::new(8);
        world.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(60.0, 0.5, 60.0), 0);
        let mut boxes = Vec::new();
        if let Some(solid) = r.tree.find_path(&format!("{}/Solid", r.doc.name)) {
            collect_solids(r, solid, &mut boxes);
        }
        for b in &boxes {
            world.add_box(b.center(), b.half(), 1);
        }
        world.finalize_statics();
        self.colliders = boxes.len();
        self.world = world;
        self.triggers = TriggerSet::new(8, 4, 16);
        self.goal = None;
        for &id in r.tree.ordered() {
            let Some(n) = r.tree.get(id) else { continue };
            if let NodeKind::Area { half, mask } = n.kind {
                let c = r.tree.global(id).map(|m| m.transform_point(Vec3::ZERO)).unwrap_or(Vec3::ZERO);
                let t = self.triggers.add(Aabb::from_center_half(c, half), mask, 0);
                if n.name.as_str() == "Goal" {
                    self.goal = t;
                }
            }
        }
        if let Some(sp) = r.tree.find_path(&format!("{}/Spawn", r.doc.name)).and_then(|id| r.tree.global(id)) {
            self.spawn = sp.transform_point(Vec3::ZERO);
        }
        if respawn {
            self.player = CharacterController::new(self.spawn + Vec3::new(0.0, 0.1, 0.0), MoveSettings::default());
            self.waypoint = 0;
        }
        self.built_for = r.reloads;
    }

    fn bot_input(&mut self) -> MoveInput {
        let p = self.player.pos;
        let (wx, wz) = WAYPOINTS[self.waypoint.min(WAYPOINTS.len() - 1)];
        let d = Vec3::new(wx - p.x, 0.0, wz - p.z);
        if d.length() < 1.0 && self.waypoint + 1 < WAYPOINTS.len() {
            self.waypoint += 1;
        }
        let dir = d.normalize_or_zero();
        // Face where we walk (first-person view follows the path).
        self.rig.yaw = (-dir.x).atan2(-dir.z);
        MoveInput { wish_dir: dir, sprint: true, jump: false, crouch: false }
    }
}

impl Scene for WalkScene {
    fn name(&self) -> &'static str {
        "walk"
    }

    /// First-person look captures the mouse so it cannot leave the window.
    fn wants_cursor_grab(&self) -> bool {
        self.rig.mode == CameraMode::FirstPerson && !self.bot
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        self.time += dt;
        // Scripts + hot reload of scene / scripts / models.
        Scene::update(&mut self.runner, dt, input);
        if self.runner.reloads != self.built_for {
            self.build_world(false);
        }
        if input.take_pressed(Action::TOGGLE_CAMERA) {
            self.rig.toggle();
        }
        self.rig.update(dt);
        let feet = self.player.render_pos(self.alpha);
        self.intent = map_controls(&mut self.rig, input, feet, &self.view, &self.proj, dt, &self.controls);
        let mi = if self.bot {
            self.bot_input()
        } else {
            MoveInput { wish_dir: self.intent.move_dir, sprint: self.intent.sprint, jump: self.intent.jump, crouch: self.intent.crouch }
        };
        for _ in 0..self.step.advance(dt) {
            self.player.step(&mut self.world, &mi, self.step.dt);
            self.world.step(self.step.dt);
            let p = self.player.pos;
            let bb = Aabb::from_center_half(p + Vec3::new(0.0, 0.9, 0.0), Vec3::new(0.3, 0.9, 0.3));
            self.triggers.update(std::iter::once((0u32, bb, 1u32)));
            for e in self.triggers.events() {
                if let TriggerEvent::Enter { trigger, .. } = *e {
                    if Some(trigger) == self.goal && self.reached_at.is_none() {
                        self.reached_at = Some(self.time);
                    }
                }
            }
        }
        self.alpha = self.step.alpha();
    }

    fn render(&mut self, eng: &mut Engine) {
        let feet = self.player.render_pos(self.alpha);
        let pose = self.rig.pose(feet, self.intent.aim_point);
        self.view = pose.view();
        self.proj = pose.proj(eng.aspect(), 0.05, 150.0);
        let params = FrameParams { width: eng.fb.width(), height: eng.fb.height(), clear_color: 0x0087_a8c8, fog_color: Vec3::new(0.53, 0.66, 0.78), fog_start: 35.0, fog_end: 90.0, ..Default::default() };
        eng.r.begin_frame(&self.view, &self.proj, params);
        self.list.clear();
        collect_draws_lod(&self.runner.tree, &self.runner.meshes, pose.eye, &mut self.list);
        replay(&mut eng.r, &self.runner.meshes, &self.list);
        if self.rig.eased() < 0.85 {
            let q = Quat::from_axis_angle(Vec3::Y, self.rig.yaw);
            let at = |off: Vec3| Mat4::from_trs(feet + q.rotate(off), q, Vec3::ONE);
            eng.r.draw_mesh(&self.body, &at(Vec3::new(0.0, 0.95, 0.0)), Vec3::ONE, Shading::Flat);
            eng.r.draw_mesh(&self.head, &at(Vec3::new(0.0, 1.68, 0.0)), Vec3::ONE, Shading::Flat);
        }
    }

    fn hud(&mut self, c: &mut Canvas) {
        self.text.clear();
        let _ = write!(self.text, "WALK  {} COLLIDERS  SCRIPTS {}  RELOADS {}", self.colliders, self.runner.scripts.len(), self.runner.reloads);
        c.text_shadow(8, 8, 1, 0xffffff, self.text.as_str());
        self.text.clear();
        match self.reached_at {
            Some(t) => {
                let _ = write!(self.text, "GOAL REACHED IN {t:.1} S");
            }
            None => {
                let _ = write!(self.text, "WALK TO THE BEACON  V/TAB CAMERA  WASD  SPACE JUMP");
            }
        }
        c.text_shadow(8, 18, 1, 0xffd060, self.text.as_str());
        if let Some(e) = &self.runner.last_error {
            self.text.clear();
            let _ = write!(self.text, "ERROR {e}");
            c.text_shadow(8, 28, 1, 0xff6060, self.text.as_str());
        }
    }

    fn report(&self) -> Option<String> {
        let p = self.player.pos;
        Some(format!(
            "walk: {} colliders from the scene, {} scripts, {} log lines | goal {} | player at ({:.1}, {:.1}, {:.1}){}",
            self.colliders,
            self.runner.scripts.len(),
            self.runner.scripts.log.len(),
            match self.reached_at {
                Some(t) => format!("reached in {t:.1} s"),
                None => "not reached".into(),
            },
            p.x,
            p.y,
            p.z,
            self.runner.last_error.as_ref().map(|e| format!(" | error: {e}")).unwrap_or_default()
        ))
    }
}
