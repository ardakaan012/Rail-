//! Step 2 sample: scene tree, transforms, signals and prefabs together.
//!
//! A sun with planet systems instanced from one prefab (pivot -> planet ->
//! moon pivot -> moon). Pivots rotate; a full orbit emits `orbit_completed`;
//! the handler spawns a comet prefab (oldest removed past a cap). Rendering
//! goes scene tree -> DrawList -> renderer, with the scene's Camera node.

use rail_app::{Engine, Scene};
use rail_input::ActionState;
use rail_math::{Quat, Vec3, TAU};
use rail_raster::{replay, FrameParams, Mesh, Shading};
use rail_render::{DrawList, MeshStore};
use rail_scene::{collect_draws, current_camera, NodeId, NodeKind, Prefab, SceneTree, SignalArg, SignalId, Transform};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::time::Instant;

const PLANETS: usize = 7;
const MAX_COMETS: usize = 8;
const ON_ORBIT: u16 = 1;

pub struct OrbitsScene {
    tree: SceneTree,
    meshes: MeshStore,
    list: DrawList,
    pivots: [(NodeId, f32, f32); PLANETS], // (pivot, angle, speed)
    moon_pivots: [(NodeId, f32); PLANETS],
    comet: Prefab,
    comets: [Option<NodeId>; MAX_COMETS],
    comet_head: usize,
    orbit_signal: SignalId,
    sun: NodeId,
    orbits: u32,
    spawned: u32,
    recomputed: usize,
    update_us: (f64, u32),
    text: TextBuf<96>,
}

impl OrbitsScene {
    pub fn new() -> Self {
        let mut meshes = MeshStore::new();
        let sun_m = meshes.add(Mesh::sphere(1.6, 10, 16, Vec3::new(1.0, 0.85, 0.3)));
        let planet_m = meshes.add(Mesh::sphere(0.45, 8, 12, Vec3::ONE));
        let moon_m = meshes.add(Mesh::sphere(0.15, 6, 8, Vec3::new(0.75, 0.75, 0.8)));
        let comet_m = meshes.add(Mesh::color_cube(0.12));
        let mut tree = SceneTree::new(256);
        let root = tree.root();
        let mi = |mesh, tint, shading| NodeKind::MeshInstance { mesh, tint, shading };

        let sun = tree.add(root, "sun", mi(sun_m, Vec3::splat(1.6), Shading::Unlit), Transform::IDENTITY).unwrap();
        let cam_rot = Quat::from_yaw_pitch(0.0, -0.45);
        tree.add(root, "camera", NodeKind::Camera { fov: 0.9, near: 0.1, far: 200.0, current: true }, Transform::new(Vec3::new(0.0, 10.0, 21.0), cam_rot, Vec3::ONE)).unwrap();

        // Planet-system template -> prefab -> remove template.
        let tpl = tree.add(root, "system", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let planet = tree.add(tpl, "planet", mi(planet_m, Vec3::ONE, Shading::Vertex), Transform::from_pos(Vec3::new(4.0, 0.0, 0.0))).unwrap();
        let mpiv = tree.add(planet, "moon_pivot", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        tree.add(mpiv, "moon", mi(moon_m, Vec3::ONE, Shading::Vertex), Transform::from_pos(Vec3::new(0.8, 0.0, 0.0))).unwrap();
        let system = Prefab::from_subtree(&mut tree, tpl);
        tree.remove(tpl);
        let ctpl = tree.add(root, "comet", mi(comet_m, Vec3::new(0.6, 0.9, 1.4), Shading::Unlit), Transform::IDENTITY).unwrap();
        let comet = Prefab::from_subtree(&mut tree, ctpl);
        tree.remove(ctpl);

        let orbit_signal = tree.signals.register("orbit_completed");
        let colors = [
            Vec3::new(0.7, 0.5, 0.4),
            Vec3::new(0.9, 0.7, 0.4),
            Vec3::new(0.3, 0.5, 0.9),
            Vec3::new(0.8, 0.35, 0.25),
            Vec3::new(0.8, 0.7, 0.55),
            Vec3::new(0.6, 0.75, 0.8),
            Vec3::new(0.35, 0.45, 0.85),
        ];
        let mut pivots = [(root, 0.0, 0.0); PLANETS];
        let mut moon_pivots = [(root, 0.0); PLANETS];
        for i in 0..PLANETS {
            let pv = tree.instantiate(&system, sun, Some(Transform::IDENTITY)).unwrap();
            let p = tree.find_child(pv, "planet").unwrap();
            let r = 3.0 + i as f32 * 1.4;
            let s = 0.6 + (i % 3) as f32 * 0.35;
            tree.set_local(p, Transform::new(Vec3::new(r, 0.0, 0.0), Quat::IDENTITY, Vec3::splat(s)));
            if let Some(n) = tree.get_mut(p) {
                n.kind = mi(planet_m, colors[i], Shading::Vertex);
            }
            pivots[i] = (pv, i as f32 * 0.9, 1.6 / (1.0 + i as f32 * 0.55));
            moon_pivots[i] = (tree.find_child(p, "moon_pivot").unwrap(), 0.0);
            tree.signals.connect(pv, orbit_signal, sun, ON_ORBIT);
        }
        Self {
            tree,
            meshes,
            list: DrawList::with_capacity(256),
            pivots,
            moon_pivots,
            comet,
            comets: [None; MAX_COMETS],
            comet_head: 0,
            orbit_signal,
            sun,
            orbits: 0,
            spawned: 0,
            recomputed: 0,
            update_us: (0.0, 0),
            text: TextBuf::new(),
        }
    }
}

impl Scene for OrbitsScene {
    fn name(&self) -> &'static str {
        "orbits"
    }

    fn update(&mut self, dt: f32, _input: &mut ActionState) {
        let t0 = Instant::now();
        for i in 0..PLANETS {
            let (pv, a, sp) = self.pivots[i];
            let mut na = a + sp * dt;
            if na >= TAU {
                na -= TAU;
                self.tree.signals.emit(pv, self.orbit_signal, SignalArg::Int(i as i64));
            }
            self.pivots[i].1 = na;
            self.tree.set_local(pv, Transform::new(Vec3::ZERO, Quat::from_axis_angle(Vec3::Y, na), Vec3::ONE));
            let (mp, ma) = self.moon_pivots[i];
            let nm = (ma + dt * 3.0) % TAU;
            self.moon_pivots[i].1 = nm;
            self.tree.set_local(mp, Transform::new(Vec3::ZERO, Quat::from_axis_angle(Vec3::Y, nm), Vec3::ONE));
        }
        for c in self.comets.iter().flatten() {
            if let Some(t) = self.tree.local(*c) {
                let p = Quat::from_axis_angle(Vec3::new(0.3, 1.0, 0.0), dt * 0.7).rotate(t.pos);
                self.tree.set_local(*c, Transform::from_pos(p));
            }
        }
        // Signals: each completed orbit spawns a comet from a prefab.
        let (comet, sun) = (&self.comet, self.sun);
        let mut spawn: [Option<i64>; PLANETS] = [None; PLANETS];
        let mut n_spawn = 0;
        self.orbits += self.tree.dispatch_signals(|_, c, e| {
            if c.method == ON_ORBIT {
                if let SignalArg::Int(i) = e.arg {
                    if n_spawn < PLANETS {
                        spawn[n_spawn] = Some(i);
                        n_spawn += 1;
                    }
                }
            }
        }) as u32;
        for s in spawn.iter().take(n_spawn).flatten() {
            let slot = self.comet_head;
            if let Some(old) = self.comets[slot].take() {
                self.tree.remove(old);
            }
            let r = 4.0 + *s as f32 * 1.4;
            self.comets[slot] = self.tree.instantiate(comet, sun, Some(Transform::from_pos(Vec3::new(0.0, 2.5, r))));
            self.comet_head = (slot + 1) % MAX_COMETS;
            self.spawned += 1;
        }
        self.recomputed = self.tree.update_transforms();
        self.update_us.0 += t0.elapsed().as_secs_f64() * 1e6;
        self.update_us.1 += 1;
    }

    fn render(&mut self, eng: &mut Engine) {
        let cam = current_camera(&self.tree).expect("scene has a camera");
        let params = FrameParams {
            width: eng.fb.width(),
            height: eng.fb.height(),
            clear_color: 0x0005_0710,
            fog_start: 60.0,
            fog_end: 120.0,
            ..Default::default()
        };
        eng.r.begin_frame(&cam.view, &cam.proj(eng.aspect()), params);
        self.list.clear();
        collect_draws(&self.tree, &mut self.list);
        replay(&mut eng.r, &self.meshes, &self.list);
    }

    fn hud(&mut self, c: &mut Canvas) {
        self.text.clear();
        let _ = write!(self.text, "SCENE TREE  NODES {}  RECOMPUTED {}", self.tree.len(), self.recomputed);
        c.text_shadow(8, 8, 2, 0xffffff, self.text.as_str());
        self.text.clear();
        let _ = write!(self.text, "ORBITS {}  COMETS SPAWNED {} (PREFAB VIA SIGNAL)", self.orbits, self.spawned);
        c.text_shadow(8, 22, 1, 0xc0c0c0, self.text.as_str());
    }

    fn report(&self) -> Option<String> {
        let avg = if self.update_us.1 > 0 { self.update_us.0 / self.update_us.1 as f64 } else { 0.0 };
        Some(format!(
            "scene tree: {} nodes, {} draws/frame, update (anim + signals + transforms) {:.2} us/frame | orbits {} -> comets spawned {}",
            self.tree.len(),
            self.list.len(),
            avg,
            self.orbits,
            self.spawned
        ))
    }
}
