//! rail-legacy-editor: the Rail scene editor, built on the engine's own UI (`rail-ui`
//! widgets on the software canvas), so it runs anywhere the engine runs,
//! including weak PCs, with no GPU or extra UI library.
//!
//! Panels: toolbar (play / pause / stop, save, undo / redo, gizmo mode),
//! scene tree, inspector, viewport with a move / rotate / scale gizmo,
//! asset browser, console and profiler.
//!
//! Controls: left click selects (tree or viewport), drag gizmo handles to
//! move / rotate / scale along an axis, right drag orbits the camera,
//! Q / E zoom, 1 / 2 / 3 pick the gizmo mode, drag number fields left/right.
//! Play runs the scene's scripts on a copy; Stop restores the edited scene.
#![forbid(unsafe_code)]

use rail_app::{Engine, Scene, OUT_H, OUT_W};
use rail_assets::Value;
use rail_input::{ActionState, Key, RawInput};
use rail_math::{Mat4, Quat, Vec3, Vec4};
use rail_raster::{replay, FrameParams};
use rail_render::{DrawList, MeshHandle, MeshStore, Shading};
use rail_scene::{collect_draws, MeshLibrary, NodeId, NodeKind, Prefab, SceneDoc, SceneTree, Transform};
use rail_script::ScriptHost;
use rail_ui::widgets::{Rect, THEME_BG, THEME_DIM, THEME_TEXT};
use rail_ui::{Canvas, TextBuf, Ui, UiInput};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

mod project_ops;
mod scene_ops;
mod script_ops;
mod tools2d;
pub use project_ops::ProjectSettings;
pub use script_ops::CodeEdit;
pub use tools2d::Brush;

/// Panel rectangles for a logical canvas size (the app scales the canvas so
/// it is at least 640x360 logical pixels; at 1920x1080 it is 640x360 x3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub toolbar: Rect,
    pub tree: Rect,
    pub assets: Rect,
    pub inspector: Rect,
    pub bottom: Rect,
    pub viewport: Rect,
}

impl Layout {
    pub const fn new(w: i32, h: i32) -> Layout {
        let side = 140;
        Layout {
            w,
            h,
            toolbar: Rect::new(0, 0, w, 12),
            tree: Rect::new(0, 12, side, h - 12 - 110),
            assets: Rect::new(0, h - 110, side, 110),
            inspector: Rect::new(w - side, 12, side, h - 12),
            bottom: Rect::new(side, h - 70, w - 2 * side, 70),
            viewport: Rect::new(side, 12, w - 2 * side, h - 12 - 70),
        }
    }
}

/// Layout at the default 640x360.
pub const DEFAULT_LAYOUT: Layout = Layout::new(OUT_W as i32, OUT_H as i32);
const ROW_H: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    Edit,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gizmo {
    Move,
    Rotate,
    Scale,
}

/// Editable state, for undo / redo and play / stop.
#[derive(Clone, Debug)]
pub struct Snapshot {
    prefab: Prefab,
    data: Vec<(usize, Value)>,
    selected: Option<usize>,
}

pub struct Editor {
    pub path: PathBuf,
    pub base: PathBuf,
    pub tree: SceneTree,
    pub meshes: MeshStore,
    pub lib: MeshLibrary,
    pub name: String,
    pub scene_root: NodeId,
    /// Per-node game data (`data:` in the file), kept by node id.
    pub data: Vec<(NodeId, Value)>,
    pub selected: Option<NodeId>,
    pub play: PlayState,
    play_snapshot: Option<Snapshot>,
    scripts: ScriptHost,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Orbit camera: yaw, pitch, distance, target.
    pub cam: (f32, f32, f32, Vec3),
    pub gizmo: Gizmo,
    /// Current panel layout (follows the canvas size).
    pub lay: Layout,
    /// Axis being dragged and the start transforms of every moved node.
    axis_drag: Option<(usize, Vec<(NodeId, Transform)>)>,
    /// Extra selected nodes (Ctrl+click); `selected` is the primary one.
    pub extra: Vec<NodeId>,
    /// Copied subtrees (Ctrl+C), each with its node data.
    clipboard: Vec<Snapshot>,
    /// Scene tree filter (name contains, case-insensitive).
    pub search: String,
    /// Tree row being dragged for re-parenting: (node, moved enough).
    tree_drag: Option<(NodeId, bool)>,
    /// Held-frame counters for key repeat: backspace, delete, left, right, up, down.
    repeat: [u32; 6],
    /// Gizmo axes follow the selected node's rotation.
    pub local: bool,
    /// Right mouse fly camera active (keeps flying if the pointer leaves).
    flying: bool,
    /// Open script in the code editor.
    pub code: Option<CodeEdit>,
    code_up: bool,
    code_down: bool,
    code_tab: bool,
    code_save: bool,
    code_close_armed: bool,
    /// While playing, look through the scene's current Camera.
    pub game_cam: bool,
    step_once: bool,
    /// 2D view (XY plane, near-orthographic) instead of the 3D orbit view.
    pub view2d: bool,
    /// GridMap node open in the tile painter.
    pub paint_node: Option<NodeId>,
    pub brush: Brush,
    pub brush_char: u8,
    paint_zoom: f32,
    paint_pan: (f32, f32),
    painting: bool,
    /// Other open scenes (tabs).
    tabs: Vec<project_ops::Parked>,
    close_armed: bool,
    pub project: Option<ProjectSettings>,
    project_dirty: bool,
    tool_out: project_ops::Output,
    input_map: rail_input::InputMap,
    pub ui: Ui,
    raw: RawInput,
    prev_raw: RawInput,
    pub console: Vec<String>,
    frame_ms: [f32; 120],
    frame_i: usize,
    pub dirty: bool,
    list: DrawList,
    view_proj: Mat4,
    tab: u8,
    files: Vec<String>,
    tree_scroll: i32,
    text: TextBuf<96>,
}

const UNDO_LIMIT: usize = 100;

/// Screen position in output pixels.
type Px = (f32, f32);

fn euler_of(q: Quat) -> [f32; 3] {
    let m = q.to_mat4();
    let x = (-m.at(1, 2)).clamp(-1.0, 1.0).asin();
    let y = m.at(0, 2).atan2(m.at(2, 2));
    let z = m.at(1, 0).atan2(m.at(1, 1));
    [y.to_degrees(), x.to_degrees(), z.to_degrees()]
}

fn quat_of(e: [f32; 3]) -> Quat {
    Quat::from_axis_angle(Vec3::Y, e[0].to_radians()) * Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), e[1].to_radians()) * Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), e[2].to_radians())
}

/// Rotation from orthonormal basis vectors (columns of a rotation matrix).
fn quat_from_axes(x: Vec3, y: Vec3, z: Vec3) -> Quat {
    // m[row][col]: column 0 = x, 1 = y, 2 = z.
    let (m00, m11, m22) = (x.x, y.y, z.z);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        Quat::new((y.z - z.y) / s, (z.x - x.z) / s, (x.y - y.x) / s, 0.25 * s)
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        Quat::new(0.25 * s, (y.x + x.y) / s, (z.x + x.z) / s, (y.z - z.y) / s)
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        Quat::new((y.x + x.y) / s, 0.25 * s, (z.y + y.z) / s, (z.x - x.z) / s)
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        Quat::new((z.x + x.z) / s, (z.y + y.z) / s, 0.25 * s, (x.y - y.x) / s)
    };
    q.normalize()
}

fn kind_name(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Node => "NODE",
        NodeKind::Node3D => "NODE3D",
        NodeKind::Node2D => "NODE2D",
        NodeKind::MeshInstance { .. } => "MESH",
        NodeKind::Camera { .. } => "CAMERA",
        NodeKind::Light { .. } => "LIGHT",
        NodeKind::StaticBody { .. } => "STATICBODY",
        NodeKind::RigidBody { .. } => "RIGIDBODY",
        NodeKind::CharacterBody { .. } => "CHARACTER",
        NodeKind::Area { .. } => "AREA",
        NodeKind::Sprite2D { .. } => "SPRITE2D",
        NodeKind::AudioSource { .. } => "AUDIO",
        NodeKind::Custom(_) => "CUSTOM",
    }
}

impl Editor {
    /// Open a scene file. Resource / script paths resolve against `base`.
    pub fn open(path: impl AsRef<Path>, base: impl AsRef<Path>) -> Result<Editor, String> {
        let path = path.as_ref().to_path_buf();
        let base = base.as_ref().to_path_buf();
        let mut lib = MeshLibrary::new(&base);
        let mut meshes = MeshStore::new();
        let doc = SceneDoc::load(&path.to_string_lossy(), &mut lib.bind(&mut meshes))?;
        let mut files = Vec::new();
        collect_files(&base, &base, &mut files, 0);
        let tree = SceneTree::new(4096);
        let root = tree.root();
        let mut ed = Editor {
            path,
            base,
            tree,
            meshes,
            lib,
            name: doc.name.clone(),
            scene_root: root,
            data: Vec::new(),
            selected: None,
            play: PlayState::Edit,
            play_snapshot: None,
            scripts: ScriptHost::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            cam: (0.7, -0.45, 16.0, Vec3::ZERO),
            gizmo: Gizmo::Move,
            lay: DEFAULT_LAYOUT,
            axis_drag: None,
            extra: Vec::new(),
            clipboard: Vec::new(),
            search: String::new(),
            tree_drag: None,
            repeat: [0; 6],
            local: false,
            flying: false,
            code: None,
            code_up: false,
            code_down: false,
            code_tab: false,
            code_save: false,
            code_close_armed: false,
            game_cam: true,
            step_once: false,
            view2d: false,
            paint_node: None,
            brush: Brush::Pen,
            brush_char: b'#',
            paint_zoom: 1.0,
            paint_pan: (0.0, 0.0),
            painting: false,
            tabs: Vec::new(),
            close_armed: false,
            project: None,
            project_dirty: false,
            tool_out: Default::default(),
            input_map: rail_input::InputMap::default_pc(),
            ui: Ui::new(),
            raw: RawInput::default(),
            prev_raw: RawInput::default(),
            console: vec![format!("opened {}", doc.name)],
            frame_ms: [0.0; 120],
            frame_i: 0,
            dirty: false,
            list: DrawList::with_capacity(4096),
            view_proj: Mat4::IDENTITY,
            tab: 0,
            files,
            tree_scroll: 0,
            text: TextBuf::new(),
        };
        ed.restore(&Snapshot { prefab: doc.prefab.clone(), data: doc.data.clone(), selected: None });
        ed.load_project_settings();
        Ok(ed)
    }

    pub fn snapshot(&mut self) -> Snapshot {
        let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, self.scene_root);
        let data = self.data.iter().filter_map(|(n, v)| ids.iter().position(|i| i == n).map(|i| (i, v.clone()))).collect();
        let selected = self.selected.and_then(|s| ids.iter().position(|i| *i == s));
        Snapshot { prefab, data, selected }
    }

    pub fn restore(&mut self, s: &Snapshot) {
        let mut tree = SceneTree::new(4096);
        let root = tree.root();
        let doc = SceneDoc { name: self.name.clone(), prefab: s.prefab.clone(), data: Vec::new() };
        let ids = doc.instantiate(&mut tree, root).unwrap_or_default();
        tree.update_transforms();
        self.tree = tree;
        self.scene_root = ids.first().copied().unwrap_or(root);
        self.data = s.data.iter().filter_map(|(i, v)| ids.get(*i).map(|n| (*n, v.clone()))).collect();
        self.selected = s.selected.and_then(|i| ids.get(i).copied());
        self.extra.clear();
    }

    /// Record the current state before an edit.
    pub fn push_undo(&mut self) {
        let s = self.snapshot();
        self.undo.push(s);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        let cur = self.snapshot();
        self.redo.push(cur);
        self.restore(&s);
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        let cur = self.snapshot();
        self.undo.push(cur);
        self.restore(&s);
        self.dirty = true;
        true
    }

    /// Current tree as a scene document (node data re-indexed).
    pub fn to_doc(&mut self) -> (SceneDoc, Vec<NodeId>) {
        let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, self.scene_root);
        let data = self.data.iter().filter_map(|(n, v)| ids.iter().position(|i| i == n).map(|i| (i, v.clone()))).collect();
        (SceneDoc { name: self.name.clone(), prefab, data }, ids)
    }

    pub fn save(&mut self) -> Result<(), String> {
        if self.play != PlayState::Edit {
            return Err("stop the game before saving".into());
        }
        let (doc, _) = self.to_doc();
        let text = format!("// Saved by the Rail editor.\n{}", doc.to_ron(&self.lib.bind(&mut self.meshes)));
        std::fs::write(&self.path, text).map_err(|e| format!("{}: {e}", self.path.display()))?;
        self.dirty = false;
        self.console.push(format!("saved {}", self.path.display()));
        Ok(())
    }

    pub fn play(&mut self) {
        match self.play {
            PlayState::Edit => {
                self.play_snapshot = Some(self.snapshot());
                let (doc, ids) = self.to_doc();
                let mut host = ScriptHost::new();
                let base = self.base.clone();
                match host.attach_from_scene(&doc, &ids, &mut |f| std::fs::read_to_string(base.join(f)).map_err(|e| format!("{f}: {e}"))) {
                    Ok(n) => self.console.push(format!("play: {n} script(s)")),
                    Err(e) => self.console.push(format!("ERROR {e}")),
                }
                self.scripts = host;
                self.play = PlayState::Playing;
            }
            PlayState::Paused => self.play = PlayState::Playing,
            PlayState::Playing => self.play = PlayState::Paused,
        }
    }

    pub fn stop(&mut self) {
        if let Some(s) = self.play_snapshot.take() {
            self.restore(&s);
        }
        self.scripts = ScriptHost::new();
        self.play = PlayState::Edit;
        self.console.push("stopped (scene restored)".into());
    }

    pub fn add_node(&mut self, name: &str, kind: NodeKind) -> Option<NodeId> {
        self.push_undo();
        let parent = self.selected.unwrap_or(self.scene_root);
        let id = self.tree.add(parent, name, kind, Transform::IDENTITY)?;
        self.tree.update_transforms();
        self.selected = Some(id);
        Some(id)
    }

    /// Every selected node (primary first).
    pub fn selection(&self) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self.selected.into_iter().collect();
        for &e in &self.extra {
            if !v.contains(&e) && self.tree.contains(e) {
                v.push(e);
            }
        }
        v
    }

    fn is_selected(&self, id: NodeId) -> bool {
        self.selected == Some(id) || self.extra.contains(&id)
    }

    fn is_ancestor(&self, a: NodeId, mut n: NodeId) -> bool {
        while let Some(p) = self.tree.get(n).and_then(|x| x.parent()) {
            if p == a {
                return true;
            }
            n = p;
        }
        false
    }

    /// Selected nodes without the ones whose ancestor is also selected
    /// (moving / deleting / copying a parent already covers its children).
    pub fn selection_roots(&self) -> Vec<NodeId> {
        let sel = self.selection();
        sel.iter().copied().filter(|&n| n != self.scene_root && !sel.iter().any(|&o| o != n && self.is_ancestor(o, n))).collect()
    }

    /// Click selection: replace, or toggle with Ctrl.
    pub fn select(&mut self, id: Option<NodeId>, toggle: bool) {
        match (id, toggle) {
            (Some(id), true) => {
                if self.selected == Some(id) {
                    self.selected = self.extra.pop();
                } else if let Some(i) = self.extra.iter().position(|&e| e == id) {
                    self.extra.remove(i);
                } else {
                    if let Some(p) = self.selected {
                        self.extra.push(p);
                    }
                    self.selected = Some(id);
                }
            }
            (None, true) => {}
            (id, false) => {
                self.selected = id;
                self.extra.clear();
            }
        }
    }

    pub fn delete_selected(&mut self) -> bool {
        let roots = self.selection_roots();
        if roots.is_empty() {
            return false;
        }
        self.push_undo();
        for n in roots {
            self.tree.remove(n);
        }
        self.data.retain(|(n, _)| self.tree.contains(*n));
        self.selected = None;
        self.extra.clear();
        self.tree.update_transforms();
        true
    }

    /// Copy the selected subtrees (with their node data).
    pub fn copy(&mut self) -> usize {
        let roots = self.selection_roots();
        self.clipboard.clear();
        for r in roots {
            let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, r);
            let data = self.data.iter().filter_map(|(n, v)| ids.iter().position(|i| i == n).map(|i| (i, v.clone()))).collect();
            self.clipboard.push(Snapshot { prefab, data, selected: None });
        }
        self.clipboard.len()
    }

    /// Paste the clipboard next to the selection (or under the scene root),
    /// offset a little so copies are visible. Selects the pasted nodes.
    pub fn paste(&mut self) -> usize {
        if self.clipboard.is_empty() {
            return 0;
        }
        self.push_undo();
        let parent = self.selected.and_then(|s| self.tree.get(s)).and_then(|n| n.parent()).filter(|&p| p != self.tree.root()).unwrap_or(self.scene_root);
        let clips = std::mem::take(&mut self.clipboard);
        let mut pasted = Vec::new();
        for c in &clips {
            let mut prefab = c.prefab.clone();
            if let Some(root) = prefab.nodes.first_mut() {
                root.local.pos += Vec3::new(1.0, 0.0, 1.0);
            }
            let doc = SceneDoc { name: String::new(), prefab, data: Vec::new() };
            if let Some(ids) = doc.instantiate(&mut self.tree, parent) {
                for (i, v) in &c.data {
                    if let Some(n) = ids.get(*i) {
                        self.data.push((*n, v.clone()));
                    }
                }
                pasted.push(ids[0]);
            }
        }
        self.clipboard = clips;
        self.tree.update_transforms();
        self.selected = pasted.first().copied();
        self.extra = pasted.iter().skip(1).copied().collect();
        pasted.len()
    }

    /// Ctrl+D: copy + paste, keeping the previous clipboard.
    pub fn duplicate(&mut self) -> usize {
        let saved = std::mem::take(&mut self.clipboard);
        self.copy();
        let n = self.paste();
        self.clipboard = saved;
        n
    }

    pub fn rename(&mut self, id: NodeId, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || name.contains('/') || !self.tree.contains(id) {
            return false;
        }
        self.push_undo();
        if let Some(n) = self.tree.get_mut(id) {
            n.name = rail_scene::Name::new(name);
        }
        true
    }

    /// Move `id` under `parent`, keeping its world position.
    pub fn reparent(&mut self, id: NodeId, parent: NodeId) -> bool {
        if id == self.scene_root || id == parent || self.is_ancestor(id, parent) || self.tree.get(id).and_then(|n| n.parent()) == Some(parent) {
            return false;
        }
        let world = self.tree.global(id).unwrap_or(Mat4::IDENTITY);
        let pinv = self.tree.global(parent).map(|m| m.inverse()).unwrap_or(Mat4::IDENTITY);
        self.push_undo();
        if !self.tree.reparent(id, parent) {
            self.undo.pop();
            return false;
        }
        // New local = parent^-1 * world (position, rotation, scale).
        let m = pinv * world;
        let pos = m.transform_point(Vec3::ZERO);
        let ax = |i: usize| {
            let mut v = Vec3::ZERO;
            v.set(i, 1.0);
            m.transform_vector(v)
        };
        let scale = Vec3::new(ax(0).length(), ax(1).length(), ax(2).length());
        let mut t = self.tree.local(id).unwrap_or_default();
        t.pos = pos;
        t.rot = quat_from_axes(ax(0) * (1.0 / scale.x.max(1e-6)), ax(1) * (1.0 / scale.y.max(1e-6)), ax(2) * (1.0 / scale.z.max(1e-6)));
        t.scale = scale;
        self.tree.set_local(id, t);
        self.tree.update_transforms();
        true
    }

    fn camera(&self, aspect: f32) -> (Mat4, Mat4) {
        if self.view2d {
            return self.camera_2d(aspect);
        }
        let (yaw, pitch, dist, target) = self.cam;
        let eye = target + Vec3::new(yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()) * dist;
        (Mat4::look_at_rh(eye, target, Vec3::Y), Mat4::perspective_rh(1.0, aspect, 0.05, 500.0))
    }

    /// World point → output pixel (None behind the camera).
    pub fn project(&self, p: Vec3) -> Option<(f32, f32)> {
        let c = self.view_proj * Vec4::new(p.x, p.y, p.z, 1.0);
        if c.w <= 1e-4 {
            return None;
        }
        Some(((c.x / c.w * 0.5 + 0.5) * self.lay.w as f32, (0.5 - c.y / c.w * 0.5) * self.lay.h as f32))
    }

    fn node_origin(&self, id: NodeId) -> Vec3 {
        self.tree.global(id).map(|m| m.transform_point(Vec3::ZERO)).unwrap_or(Vec3::ZERO)
    }

    /// Nearest visible node to a screen point (within 14 px of its origin).
    pub fn pick(&self, mx: f32, my: f32) -> Option<NodeId> {
        let mut best: Option<(f32, NodeId)> = None;
        for &id in self.tree.ordered() {
            if id == self.tree.root() {
                continue;
            }
            let Some((sx, sy)) = self.project(self.node_origin(id)) else { continue };
            let d = ((sx - mx).powi(2) + (sy - my).powi(2)).sqrt();
            if d < 14.0 && best.is_none_or(|b| d < b.0) {
                best = Some((d, id));
            }
        }
        best.map(|b| b.1)
    }

    /// Screen-space handle of gizmo axis `a` for the selection.
    fn handle(&self, a: usize) -> Option<(Px, Px, f32)> {
        let id = self.selected?;
        let o = self.node_origin(id);
        let len = self.cam.2 * 0.12;
        let dir = self.axis_dir(a);
        let p0 = self.project(o)?;
        let p1 = self.project(o + dir * len)?;
        Some((p0, p1, len))
    }

    fn begin_axis_drag(&mut self) -> bool {
        let (mx, my) = (self.ui.input.mx as f32, self.ui.input.my as f32);
        for a in 0..3 {
            if let Some((_, p1, _)) = self.handle(a) {
                if (p1.0 - mx).abs() < 5.0 && (p1.1 - my).abs() < 5.0 {
                    let starts: Vec<(NodeId, Transform)> = self.selection_roots().into_iter().filter_map(|n| self.tree.local(n).map(|t| (n, t))).collect();
                    self.push_undo();
                    self.axis_drag = Some((a, starts));
                    return true;
                }
            }
        }
        false
    }

    fn update_axis_drag(&mut self) {
        let Some((a, starts)) = self.axis_drag.clone() else { return };
        let Some((p0, p1, len)) = self.handle(a) else { return };
        let (dx, dy) = self.ui.drag_delta();
        let sd = (p1.0 - p0.0, p1.1 - p0.1);
        let l2 = (sd.0 * sd.0 + sd.1 * sd.1).max(1.0);
        // Mouse travel projected on the axis' screen direction, in world units.
        let along = (dx as f32 * sd.0 + dy as f32 * sd.1) / l2 * len;
        let snap = self.raw.is_down(Key::Ctrl);
        for (id, start) in starts {
            let mut t = start;
            match self.gizmo {
                Gizmo::Move => {
                    // Along the world axis, converted into the parent's space.
                    let step = if snap { (along / 0.5).round() * 0.5 } else { along };
                    let w = self.axis_dir(a) * step;
                    let parent_inv = self.tree.get(id).and_then(|n| n.parent()).and_then(|p| self.tree.global(p)).map(|m| m.inverse()).unwrap_or(Mat4::IDENTITY);
                    t.pos = start.pos + parent_inv.transform_vector(w);
                }
                Gizmo::Rotate => {
                    let mut axis = Vec3::ZERO;
                    axis.set(a, 1.0);
                    let mut ang = dx as f32 * 0.02;
                    if snap {
                        let st = 15f32.to_radians();
                        ang = (ang / st).round() * st;
                    }
                    // Local: about the node's own axis; world: about the world axis.
                    t.rot = if self.local { start.rot * Quat::from_axis_angle(axis, ang) } else { Quat::from_axis_angle(axis, ang) * start.rot };
                }
                Gizmo::Scale => {
                    let mut f = (1.0 + along / len).max(0.01);
                    if snap {
                        f = ((f * 10.0).round() / 10.0).max(0.1);
                    }
                    let mut sc = start.scale;
                    sc.set(a, start.scale.get(a) * f);
                    t.scale = sc;
                }
            }
            self.tree.set_local(id, t);
        }
        self.tree.update_transforms();
    }

    fn key_pressed(&self, k: Key) -> bool {
        self.raw.is_down(k) && !self.prev_raw.is_down(k)
    }

    /// Keyboard shortcuts (not while typing in a field).
    fn shortcuts(&mut self) {
        let ctrl = self.raw.is_down(Key::Ctrl);
        let shift = self.raw.is_down(Key::Shift);
        let k = |s: &Self, key: Key| s.key_pressed(key);
        let redo = ctrl && (k(self, Key::Y) || (shift && k(self, Key::Z)));
        let undo = ctrl && !redo && k(self, Key::Z);
        if redo && self.redo() {
            self.console.push("redo".into());
        }
        if undo && self.undo() {
            self.console.push("undo".into());
        }
        if self.play != PlayState::Edit {
            return;
        }
        if ctrl && k(self, Key::S) {
            if let Err(e) = self.save() {
                self.console.push(format!("ERROR {e}"));
            }
        }
        if ctrl && k(self, Key::C) {
            let n = self.copy();
            self.console.push(format!("copied {n} node(s)"));
        }
        if ctrl && k(self, Key::V) {
            let n = self.paste();
            self.console.push(format!("pasted {n} node(s)"));
        }
        if ctrl && k(self, Key::D) {
            let n = self.duplicate();
            self.console.push(format!("duplicated {n} node(s)"));
        }
        if k(self, Key::Delete) && self.delete_selected() {
            self.console.push("deleted".into());
        }
        if k(self, Key::Escape) {
            self.select(None, false);
        }
    }

    // ------------------------------------------------------------ panels

    fn toolbar(&mut self, c: &mut Canvas) {
        self.ui.panel(c, self.lay.toolbar, "");
        let mut x = 2;
        let btn = |ui: &mut Ui, c: &mut Canvas, x: &mut i32, id: u32, w: i32, label: &str, on: bool| {
            let r = Rect::new(*x, 1, w, 10);
            *x += w + 2;
            ui.button(c, id, r, label, on)
        };
        let playing = self.play == PlayState::Playing;
        let play_label = if playing { "PAUSE" } else { "PLAY" };
        if btn(&mut self.ui, c, &mut x, 1, 28, play_label, playing) {
            self.play();
        }
        if btn(&mut self.ui, c, &mut x, 2, 26, "STOP", false) && self.play != PlayState::Edit {
            self.stop();
        }
        if btn(&mut self.ui, c, &mut x, 3, 26, "SAVE", false) {
            if let Err(e) = self.save() {
                self.console.push(format!("ERROR {e}"));
            }
        }
        if btn(&mut self.ui, c, &mut x, 4, 26, "UNDO", false) {
            self.undo();
        }
        if btn(&mut self.ui, c, &mut x, 5, 26, "REDO", false) {
            self.redo();
        }
        x += 8;
        for (i, (g, l)) in [(Gizmo::Move, "MOVE"), (Gizmo::Rotate, "ROT"), (Gizmo::Scale, "SCALE")].iter().enumerate() {
            if btn(&mut self.ui, c, &mut x, 10 + i as u32, 26, l, self.gizmo == *g) {
                self.gizmo = *g;
            }
        }
        if btn(&mut self.ui, c, &mut x, 16, 16, "2D", self.view2d) {
            self.view2d = !self.view2d;
            if self.view2d {
                self.cam.3.z = 0.0;
            }
        }
        let local_label = if self.local { "LOCAL" } else { "WORLD" };
        if btn(&mut self.ui, c, &mut x, 13, 28, local_label, self.local) {
            self.local = !self.local;
        }
        x += 8;
        if btn(&mut self.ui, c, &mut x, 14, 40, "GAME CAM", self.game_cam) {
            self.game_cam = !self.game_cam;
        }
        if btn(&mut self.ui, c, &mut x, 15, 26, "STEP", false) && self.play != PlayState::Edit {
            self.play = PlayState::Paused;
            self.step_once = true;
        }
        self.text.clear();
        let state = match self.play {
            PlayState::Edit => "EDIT",
            PlayState::Playing => "PLAYING",
            PlayState::Paused => "PAUSED",
        };
        let _ = write!(self.text, "{}{}  {}", self.name, if self.dirty { "*" } else { "" }, state);
        c.text(x + 6, 4, 1, THEME_TEXT, self.text.as_str());
    }

    fn tree_panel(&mut self, c: &mut Canvas) {
        let tr = self.lay.tree;
        self.ui.panel(c, tr, "SCENE");
        // Search box.
        let sr = Rect::new(tr.x + 2, tr.y + 11, tr.w - 4, 9);
        let cur = self.search.clone();
        if let Some(t) = self.ui.text_field(c, 999, sr, &cur) {
            self.search = t.trim().to_string();
        }
        if self.search.is_empty() && !self.ui.focused(999) {
            c.text(sr.x + 2, sr.y + 2, 1, THEME_DIM, "SEARCH...");
        }
        let needle = self.search.to_lowercase();
        let top = tr.y + 22;
        let mut y = top - self.tree_scroll;
        let mut pressed = None;
        let mut hovered: Option<(NodeId, Rect)> = None;
        let (mx, my) = self.ui.mouse();
        let mut i = 0u32;
        let ctrl = self.raw.is_down(Key::Ctrl);
        // Depth-first walk with depth (ordered() is parent-first).
        let order: Vec<NodeId> = self.tree.ordered().to_vec();
        for id in order {
            if id == self.tree.root() {
                continue;
            }
            let Some(n) = self.tree.get(id) else { continue };
            if !needle.is_empty() && !n.name.as_str().to_lowercase().contains(&needle) {
                continue;
            }
            let mut depth = 0;
            let mut p = n.parent();
            while let Some(pp) = p {
                if pp == self.tree.root() {
                    break;
                }
                depth += 1;
                p = self.tree.get(pp).and_then(|n| n.parent());
            }
            if y >= top && y + ROW_H <= tr.y + tr.h {
                self.text.clear();
                let _ = write!(self.text, "{} {}", n.name.as_str(), kind_name(&n.kind));
                let label = self.text.as_str().to_string();
                let r = Rect::new(tr.x + 1, y, tr.w - 2, ROW_H);
                let sel = self.is_selected(id);
                if self.ui.row(c, 1000 + i, r, depth * 6, &label, sel) {
                    pressed = Some(id);
                }
                if r.contains(mx, my) {
                    hovered = Some((id, r));
                }
                if self.selected == Some(id) && sel {
                    c.fill_rect(r.x, r.y, 2, r.h, 0xffd040);
                }
            }
            y += ROW_H;
            i += 1;
        }
        // Scroll with arrow keys while the pointer is over the tree.
        let over_tree = tr.contains(mx, my);
        if over_tree && !self.ui.typing() {
            let rows = i as i32;
            let page = (tr.h - 24) / ROW_H;
            if self.key_pressed(Key::Down) {
                self.tree_scroll = (self.tree_scroll + ROW_H * 3).min(((rows - page).max(0)) * ROW_H);
            }
            if self.key_pressed(Key::Up) {
                self.tree_scroll = (self.tree_scroll - ROW_H * 3).max(0);
            }
        }
        if let Some(id) = pressed {
            self.select(Some(id), ctrl);
            self.tree_drag = Some((id, false));
        }
        // Drag a row onto another row to re-parent (onto empty space: scene root).
        if let Some((id, moved)) = self.tree_drag {
            if self.ui.input.down {
                let (dx, dy) = self.ui.drag_delta();
                let moved = moved || dx.abs() + dy.abs() > 4;
                self.tree_drag = Some((id, moved));
                if moved {
                    let name = self.tree.get(id).map(|n| n.name.as_str().to_string()).unwrap_or_default();
                    c.fill_rect(mx + 6, my - 3, Canvas::text_width(&name, 1) + 4, 8, rail_ui::widgets::THEME_ACTIVE);
                    c.text(mx + 8, my - 2, 1, THEME_TEXT, &name);
                    if let Some((_, hr)) = hovered {
                        c.rect_outline(hr.x, hr.y, hr.w, hr.h, 0xffd040);
                    }
                }
            } else {
                self.tree_drag = None;
                if moved && over_tree {
                    let target = hovered.map(|h| h.0).unwrap_or(self.scene_root);
                    if target != id && self.reparent(id, target) {
                        self.console.push("re-parented".into());
                    }
                }
            }
        }
    }

    fn assets_panel(&mut self, c: &mut Canvas) {
        self.ui.panel(c, self.lay.assets, "ASSETS");
        let a = self.lay.assets;
        let q = (a.w - 10) / 4;
        for (i, (k, l)) in [("cube", "CUBE"), ("sphere", "SPHERE"), ("ramp", "RAMP"), ("plane", "PLANE")].iter().enumerate() {
            if self.ui.button(c, 3950 + i as u32, Rect::new(a.x + 2 + i as i32 * (q + 2), a.y + 11, q, 9), l, false) {
                self.add_primitive(k);
            }
        }
        let mut y = a.y + 22;
        let r = |y: i32| Rect::new(a.x + 2, y, a.w - 4, ROW_H);
        let names: Vec<(String, MeshHandle)> = self.lib.names().map(|(n, h)| (n.to_string(), h)).collect();
        for (i, (name, h)) in names.iter().enumerate() {
            if y + ROW_H > self.lay.assets.y + self.lay.assets.h - 22 {
                break;
            }
            self.text.clear();
            let _ = write!(self.text, "+ MESH {name}");
            let label = self.text.as_str().to_string();
            if self.ui.button(c, 3000 + i as u32, r(y), &label, false) {
                self.add_node(name, NodeKind::MeshInstance { mesh: *h, tint: Vec3::ONE, shading: Shading::Flat });
            }
            y += ROW_H + 1;
        }
        let by = self.lay.assets.y + self.lay.assets.h - 21;
        let third = (self.lay.assets.w - 8) / 3;
        let ax = self.lay.assets.x + 2;
        let buttons: [(&str, u32, NodeKind); 6] = [
            ("+ NODE3D", 3900, NodeKind::Node3D),
            ("+ LIGHT", 3901, NodeKind::Light { color: Vec3::ONE, intensity: 1.0, range: 10.0 }),
            ("+ CAMERA", 3902, NodeKind::Camera { fov: 1.0, near: 0.1, far: 200.0, current: false }),
            ("+ AREA", 3903, NodeKind::Area { half: Vec3::splat(0.5), mask: u32::MAX }),
            ("+ SPRITE", 3904, NodeKind::Sprite2D { texture: u32::MAX, size: rail_math::Vec2::new(1.0, 1.0), color: Vec3::new(0.9, 0.5, 0.3) }),
            ("+ NODE2D", 3905, NodeKind::Node2D),
        ];
        for (i, (label, id, kind)) in buttons.into_iter().enumerate() {
            let r = Rect::new(ax + (i as i32 % 3) * (third + 2), by + (i as i32 / 3) * 10, third, 9);
            if self.ui.button(c, id, r, label, false) {
                let name = label.trim_start_matches("+ ").to_lowercase();
                let name = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
                self.add_node(&name, kind);
            }
        }
    }

    fn field(&mut self, c: &mut Canvas, id: u32, y: i32, label: &str, v: &mut f32, speed: f32) -> bool {
        let r = Rect::new(self.lay.inspector.x + 4, y, self.lay.inspector.w - 8, ROW_H);
        self.ui.drag_f32(c, id, r, label, v, speed)
    }

    fn inspector(&mut self, c: &mut Canvas) {
        self.ui.panel(c, self.lay.inspector, "INSPECTOR");
        let Some(id) = self.selected else {
            c.text(self.lay.inspector.x + 4, self.lay.inspector.y + 14, 1, THEME_DIM, "NOTHING SELECTED");
            return;
        };
        let Some(node) = self.tree.get(id).copied() else { return };
        let mut t = *node.local();
        let mut y = self.lay.inspector.y + 12;
        // Name (click to rename) + kind.
        let ir = self.lay.inspector;
        let kind = kind_name(&node.kind);
        let kw = Canvas::text_width(kind, 1);
        let name_now = node.name.as_str().to_string();
        if let Some(new_name) = self.ui.text_field(c, 2200, Rect::new(ir.x + 4, y - 1, ir.w - 12 - kw, 8), &name_now) {
            if new_name != name_now && !self.rename(id, &new_name) {
                self.console.push("ERROR names must not be empty or contain '/'".into());
            }
        }
        c.text(ir.x + ir.w - 4 - kw, y, 1, THEME_DIM, kind);
        let n_sel = self.selection().len();
        if n_sel > 1 {
            self.text.clear();
            let _ = write!(self.text, "+{} MORE SELECTED", n_sel - 1);
            let t2 = self.text.as_str().to_string();
            c.text(ir.x + 60, y + 9, 1, 0xffd040, &t2);
        }
        y += 10;
        let mut changed = false;
        c.text(self.lay.inspector.x + 4, y, 1, THEME_DIM, "POSITION");
        y += 8;
        for (a, l) in ["X", "Y", "Z"].iter().enumerate() {
            let mut v = t.pos.get(a);
            if self.field(c, 2000 + a as u32, y, l, &mut v, 0.02) {
                t.pos.set(a, v);
                changed = true;
            }
            y += ROW_H + 1;
        }
        c.text(self.lay.inspector.x + 4, y, 1, THEME_DIM, "ROTATION (DEG)");
        y += 8;
        let mut e = euler_of(t.rot);
        let mut rot_changed = false;
        for (a, l) in ["YAW", "PITCH", "ROLL"].iter().enumerate() {
            if self.field(c, 2003 + a as u32, y, l, &mut e[a], 0.5) {
                rot_changed = true;
            }
            y += ROW_H + 1;
        }
        if rot_changed {
            t.rot = quat_of(e);
            changed = true;
        }
        c.text(self.lay.inspector.x + 4, y, 1, THEME_DIM, "SCALE");
        y += 8;
        for (a, l) in ["X", "Y", "Z"].iter().enumerate() {
            let mut v = t.scale.get(a);
            if self.field(c, 2006 + a as u32, y, l, &mut v, 0.01) {
                t.scale.set(a, v);
                changed = true;
            }
            y += ROW_H + 1;
        }
        if changed {
            self.tree.set_local(id, t);
        }
        let mut vis = node.visible;
        if self.ui.checkbox(c, 2010, Rect::new(self.lay.inspector.x + 4, y, 60, ROW_H), "VISIBLE", &mut vis) {
            self.push_undo();
            self.tree.set_visible(id, vis);
        }
        y += ROW_H + 4;
        // Kind-specific properties.
        let mut kind = node.kind;
        let mut kchanged = false;
        match &mut kind {
            NodeKind::MeshInstance { tint, shading, .. } => {
                c.text(self.lay.inspector.x + 4, y, 1, THEME_DIM, "TINT");
                y += 8;
                for (a, l) in ["R", "G", "B"].iter().enumerate() {
                    let mut v = tint.get(a);
                    if self.field(c, 2020 + a as u32, y, l, &mut v, 0.01) {
                        tint.set(a, v.max(0.0));
                        kchanged = true;
                    }
                    y += ROW_H + 1;
                }
                let names = [(Shading::Flat, "FLAT"), (Shading::Vertex, "VERTEX"), (Shading::Unlit, "UNLIT")];
                for (i, (s, l)) in names.iter().enumerate() {
                    if self.ui.button(c, 2030 + i as u32, Rect::new(self.lay.inspector.x + 4 + i as i32 * 44, y, 42, ROW_H), l, *shading == *s) {
                        self.push_undo();
                        *shading = *s;
                        kchanged = true;
                    }
                }
                y += ROW_H + 2;
                // Mesh resource parameters (built-in shapes): edits every user.
                if let NodeKind::MeshInstance { mesh, .. } = node.kind {
                    if let Some(desc) = self.lib.name_of(mesh).and_then(|n| self.lib.desc(n)).cloned() {
                        let rname = self.lib.name_of(mesh).unwrap_or("").to_uppercase();
                        c.text(self.lay.inspector.x + 4, y, 1, THEME_DIM, &format!("MESH {rname}"));
                        y += 8;
                        let mut fid = 2300u32;
                        for &(f, n, labels) in scene_ops::mesh_params(&desc) {
                            for (i, l) in labels.iter().enumerate() {
                                let mut v = scene_ops::param_get(&desc, f, i);
                                if self.field(c, fid, y, l, &mut v, 0.02) {
                                    self.set_mesh_param(mesh, f, n, i, v);
                                }
                                fid += 1;
                                y += ROW_H + 1;
                            }
                        }
                        if scene_ops::mesh_params(&desc).is_empty() {
                            let src: String = rail_assets::to_ron(&desc).chars().take(30).collect();
                            c.text(self.lay.inspector.x + 4, y, 1, THEME_TEXT, src.trim());
                            y += 9;
                        }
                    }
                }
            }
            NodeKind::Camera { fov, current, .. } => {
                let mut deg = fov.to_degrees();
                if self.field(c, 2040, y, "FOV", &mut deg, 0.25) {
                    *fov = deg.clamp(10.0, 170.0).to_radians();
                    kchanged = true;
                }
                y += ROW_H + 1;
                if self.ui.checkbox(c, 2041, Rect::new(self.lay.inspector.x + 4, y, 60, ROW_H), "CURRENT", current) {
                    self.push_undo();
                    kchanged = true;
                }
                y += ROW_H + 1;
            }
            NodeKind::Light { intensity, range, .. } => {
                if self.field(c, 2050, y, "INTENSITY", intensity, 0.01) {
                    kchanged = true;
                }
                y += ROW_H + 1;
                if self.field(c, 2051, y, "RANGE", range, 0.05) {
                    *range = range.max(0.0);
                    kchanged = true;
                }
                y += ROW_H + 1;
            }
            NodeKind::Sprite2D { size, color, .. } => {
                let mut w = size.x;
                let mut h = size.y;
                if self.field(c, 2070, y, "W", &mut w, 0.02) {
                    size.x = w.max(0.01);
                    kchanged = true;
                }
                y += ROW_H + 1;
                if self.field(c, 2071, y, "H", &mut h, 0.02) {
                    size.y = h.max(0.01);
                    kchanged = true;
                }
                y += ROW_H + 1;
                for (a, l) in ["R", "G", "B"].iter().enumerate() {
                    let mut v = color.get(a);
                    if self.field(c, 2072 + a as u32, y, l, &mut v, 0.01) {
                        color.set(a, v.clamp(0.0, 1.0));
                        kchanged = true;
                    }
                    y += ROW_H + 1;
                }
            }
            NodeKind::Area { half, .. } => {
                for (a, l) in ["HX", "HY", "HZ"].iter().enumerate() {
                    let mut v = half.get(a);
                    if self.field(c, 2060 + a as u32, y, l, &mut v, 0.02) {
                        half.set(a, v.max(0.01));
                        kchanged = true;
                    }
                    y += ROW_H + 1;
                }
            }
            _ => {}
        }
        if kchanged {
            if let Some(n) = self.tree.get_mut(id) {
                n.kind = kind;
            }
        }
        // Script: attach / new / edit / detach.
        let ir = self.lay.inspector;
        y += 2;
        c.text(ir.x + 4, y, 1, THEME_DIM, "SCRIPT");
        y += 8;
        match self.script_of(id) {
            Some((is_file, what)) => {
                let s: String = what.chars().take(30).collect();
                c.text(ir.x + 4, y, 1, if is_file { THEME_TEXT } else { 0x90c0ff }, &s);
                y += 9;
                let bw = (ir.w - 12) / 2;
                if is_file && self.ui.button(c, 2400, Rect::new(ir.x + 4, y, bw, ROW_H), "EDIT", false) {
                    self.open_script(&what);
                }
                if self.ui.button(c, 2401, Rect::new(ir.x + 8 + bw, y, bw, ROW_H), "DETACH", false) {
                    self.detach_script(id);
                }
                y += ROW_H + 2;
            }
            None => {
                if let Some(d) = self.data.iter().find(|(n, _)| *n == id).map(|(_, v)| v.clone()) {
                    let s: String = rail_assets::to_ron(&d).chars().take(30).collect();
                    c.text(ir.x + 4, y, 1, THEME_TEXT, s.lines().next().unwrap_or(""));
                    y += 9;
                } else {
                    let bw = (ir.w - 12) / 2;
                    if self.ui.button(c, 2402, Rect::new(ir.x + 4, y, bw, ROW_H), "NEW SCRIPT", false) {
                        self.new_script(id);
                    }
                    y += ROW_H + 2;
                    c.text(ir.x + 4, y, 1, THEME_DIM, "ATTACH FILE.RAIL / PLUGIN:");
                    y += 8;
                    if let Some(t) = self.ui.text_field(c, 2403, Rect::new(ir.x + 4, y, ir.w - 8, ROW_H), "") {
                        if !self.attach_script(id, &t) {
                            self.console.push("ERROR type a path like scripts/door.rail or a Rust plugin name".into());
                        }
                    }
                    y += ROW_H + 2;
                }
            }
        }
        if let Some(rows) = self.grid_rows(id) {
            let (w, h) = (rows.iter().map(Vec::len).max().unwrap_or(0), rows.len());
            c.text(ir.x + 4, y, 1, THEME_DIM, &format!("TILE MAP {w}x{h}"));
            y += 8;
            if self.ui.button(c, 2500, Rect::new(ir.x + 4, y, ir.w - 8, ROW_H), "PAINT TILES", self.paint_node == Some(id)) {
                self.paint_node = if self.paint_node == Some(id) { None } else { Some(id) };
            }
            y += ROW_H + 2;
        }
        let _ = self.live_vars(c, id, y);
        let by = self.lay.inspector.y + self.lay.inspector.h - 12;
        if id != self.scene_root && self.ui.button(c, 2099, Rect::new(self.lay.inspector.x + 4, by, 50, 10), "DELETE", false) {
            self.delete_selected();
        }
        if self.ui.button(c, 2098, Rect::new(self.lay.inspector.x + 58, by, 70, 10), "SAVE PREFAB", false) {
            if let Err(e) = self.save_prefab() {
                self.console.push(format!("ERROR {e}"));
            }
        }
        if changed || kchanged {
            self.tree.update_transforms();
        }
        // A drag on any number field is one undo step. Taken on the frame
        // the drag starts, when the value has not moved yet.
        let a = self.ui.activated();
        if (2000..=2008).contains(&a) || (2020..=2022).contains(&a) || [2040, 2050, 2051].contains(&a) || (2060..=2062).contains(&a) || (2070..=2074).contains(&a) {
            self.push_undo();
        }
    }

    fn bottom_panel(&mut self, c: &mut Canvas) {
        self.ui.panel(c, self.lay.bottom, "");
        if self.ui.button(c, 4000, Rect::new(self.lay.bottom.x + 2, self.lay.bottom.y + 1, 40, 8), "CONSOLE", self.tab == 0) {
            self.tab = 0;
        }
        if self.ui.button(c, 4001, Rect::new(self.lay.bottom.x + 44, self.lay.bottom.y + 1, 44, 8), "PROFILER", self.tab == 1) {
            self.tab = 1;
        }
        if self.ui.button(c, 4002, Rect::new(self.lay.bottom.x + 90, self.lay.bottom.y + 1, 30, 8), "FILES", self.tab == 2) {
            self.tab = 2;
        }
        if self.ui.button(c, 4003, Rect::new(self.lay.bottom.x + 122, self.lay.bottom.y + 1, 40, 8), "PROJECT", self.tab == 3) {
            self.tab = 3;
            self.load_project_settings();
            self.project_dirty = false;
        }
        if self.tab == 3 {
            self.project_tab(c);
        } else if self.tab == 2 {
            // Click: models are imported, scenes / prefabs instanced, scripts opened.
            let b = self.lay.bottom;
            let colw = 178;
            let per_col = 7;
            let cols = (b.w / colw).max(1) as usize;
            let mut clicked = None;
            for (k, f) in self.files.iter().take(per_col * cols).enumerate() {
                let s: String = f.chars().take(43).collect();
                let r = Rect::new(b.x + 2 + (k / per_col) as i32 * colw, b.y + 11 + (k % per_col) as i32 * 8, colw - 4, 8);
                if self.ui.row(c, 4100 + k as u32, r, 0, &s, false) {
                    clicked = Some(f.clone());
                }
            }
            if let Some(f) = clicked {
                self.open_file(&f);
            }
        } else if self.tab == 0 {
            let lines: Vec<&String> = self.console.iter().chain(self.scripts.log.iter()).collect();
            let n = lines.len();
            for (k, l) in lines.iter().skip(n.saturating_sub(8)).enumerate() {
                let col = if l.starts_with("ERROR") { 0xff7070 } else { THEME_TEXT };
                let s: String = l.chars().take(88).collect();
                c.text(self.lay.bottom.x + 3, self.lay.bottom.y + 12 + k as i32 * 7, 1, col, &s);
            }
        } else {
            let (mut sum, mut max) = (0.0f32, 0.0f32);
            for (k, i) in (0..120).enumerate() {
                let v = self.frame_ms[(self.frame_i + i) % 120];
                sum += v;
                max = max.max(v);
                let h = (v * 3.0).min(50.0) as i32;
                c.fill_rect(self.lay.bottom.x + 4 + k as i32 * 2, self.lay.bottom.y + 66 - h, 2, h, if v > 16.6 { 0xe05050 } else { 0x60c060 });
            }
            self.text.clear();
            let _ = write!(self.text, "FRAME AVG {:.2} MS  MAX {:.2} MS  NODES {}  DRAWS {}", sum / 120.0, max, self.tree.len(), self.list.len());
            c.text(self.lay.bottom.x + 3, self.lay.bottom.y + 12, 1, THEME_TEXT, self.text.as_str());
        }
    }

    fn viewport(&mut self, c: &mut Canvas) {
        let vp = self.lay.viewport;
        c.set_clip(Some((vp.x, vp.y, vp.w, vp.h)));
        self.viewport_inner(c);
        c.set_clip(None);
    }

    fn viewport_inner(&mut self, c: &mut Canvas) {
        if self.view2d {
            let t = self.cam.3;
            let n = (self.cam.2 * 0.8).clamp(8.0, 80.0) as i32;
            for i in -n..=n {
                let (x, y) = (t.x.round() + i as f32, t.y.round() + i as f32);
                let cx = if x as i32 == 0 { 0x5070c0 } else { 0x30353c };
                let cy = if y as i32 == 0 { 0xc05050 } else { 0x30353c };
                self.line3(c, Vec3::new(x, t.y - n as f32, 0.0), Vec3::new(x, t.y + n as f32, 0.0), cx);
                self.line3(c, Vec3::new(t.x - n as f32, y, 0.0), Vec3::new(t.x + n as f32, y, 0.0), cy);
            }
            self.draw_sprites_2d(c);
        } else {
            self.draw_grid(c);
        }
        self.draw_helpers(c);
        // Markers for extra selections, then the gizmo on the primary one.
        let axis_col = [0xe05050, 0x60d060, 0x5080ff];
        for e in self.extra.clone() {
            if let Some(p) = self.project(self.node_origin(e)) {
                c.rect_outline(p.0 as i32 - 3, p.1 as i32 - 3, 7, 7, 0xffa020);
            }
        }
        if let Some(id) = self.selected {
            if let Some(p0) = self.project(self.node_origin(id)) {
                for (a, col) in axis_col.iter().enumerate() {
                    if let Some((_, p1, _)) = self.handle(a) {
                        c.line(p0.0 as i32, p0.1 as i32, p1.0 as i32, p1.1 as i32, *col);
                        let s = if self.gizmo == Gizmo::Scale { 4 } else { 3 };
                        c.fill_rect(p1.0 as i32 - s, p1.1 as i32 - s, s * 2 + 1, s * 2 + 1, *col);
                    }
                }
                c.rect_outline(p0.0 as i32 - 4, p0.1 as i32 - 4, 9, 9, 0xffd040);
            }
        }
        // The tile painter and code editor sit on top of the viewport.
        let covered = self.paint_node.is_some() || self.code.as_ref().is_some_and(|c| c.focused);
        let over = !covered && !self.ui.over_ui && self.lay.viewport.contains(self.ui.input.mx, self.ui.input.my);
        if over && self.ui.pressed() && self.ui.active == 0 {
            if !self.begin_axis_drag() {
                let (mx, my) = (self.ui.input.mx as f32, self.ui.input.my as f32);
                let hit = self.pick(mx, my);
                let ctrl = self.raw.is_down(Key::Ctrl);
                self.select(hit, ctrl);
            }
            self.ui.area(9000, self.lay.viewport);
        }
        if self.axis_drag.is_some() {
            if self.ui.active == 9000 {
                self.update_axis_drag();
            } else {
                self.axis_drag = None;
            }
        }
        c.text(self.lay.viewport.x + 3, self.lay.viewport.y + self.lay.viewport.h - 8, 1, THEME_DIM, if self.view2d { "2D VIEW: RMB PAN  WHEEL ZOOM  1/2/3 GIZMO  CTRL SNAP" } else { "RMB+WASD FLY  ALT+RMB ORBIT  WHEEL ZOOM  1/2/3 GIZMO  CTRL SNAP  F FOCUS" });
    }
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>, depth: u32) {
    if depth > 4 || out.len() > 256 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    v.sort();
    for p in v {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "target" || name == "dist" {
            continue;
        }
        if p.is_dir() {
            collect_files(root, &p, out, depth + 1);
        } else if ["obj", "gltf", "glb", "png", "wav", "rail", "rscn", "ron"].iter().any(|e| name.ends_with(e)) {
            out.push(p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/"));
        }
    }
}

impl Scene for Editor {
    fn name(&self) -> &'static str {
        "editor"
    }

    fn raw_input(&mut self, raw: &RawInput) {
        self.prev_raw = self.raw;
        self.raw = *raw;
        // Edge + auto-repeat (after ~0.4 s, every 3 frames) for editing keys.
        let mut rep = [false; 6];
        for (i, k) in [Key::Backspace, Key::Delete, Key::Left, Key::Right, Key::Up, Key::Down].into_iter().enumerate() {
            if raw.is_down(k) {
                self.repeat[i] += 1;
                let n = self.repeat[i];
                rep[i] = n == 1 || (n > 24 && n % 3 == 0);
            } else {
                self.repeat[i] = 0;
            }
        }
        let input = UiInput {
            mx: (raw.mouse_x * self.lay.w as f32) as i32,
            my: (raw.mouse_y * self.lay.h as f32) as i32,
            down: raw.is_down(Key::MouseLeft),
            right_down: raw.is_down(Key::MouseRight),
            backspace: rep[0],
            delete: rep[1],
            left: rep[2],
            right: rep[3],
            enter: self.key_pressed(Key::Enter),
            escape: self.key_pressed(Key::Escape),
            home: self.key_pressed(Key::Home),
            end: self.key_pressed(Key::End),
            ..Default::default()
        }
        .with_text(raw.text());
        self.code_up = rep[4];
        self.code_down = rep[5];
        self.code_tab = self.key_pressed(Key::Tab);
        self.code_save = raw.is_down(Key::Ctrl) && self.key_pressed(Key::S);
        self.ui.begin(input);
    }

    fn configure_input(&mut self, map: &mut rail_input::InputMap) {
        // Escape cancels text editing / clears the selection here; it must
        // not quit the editor (close the window for that).
        map.unbind(rail_input::Action::PAUSE);
        self.input_map = *map;
    }

    fn ui_scale(&self, _w: usize, h: usize) -> Option<i32> {
        // Denser than games: 2x at 1080p gives a 960x540 workspace.
        Some((h / 540).max(1) as i32)
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        let code_focus = self.code.as_ref().is_some_and(|c| c.focused);
        if !self.ui.typing() && !code_focus {
            self.shortcuts();
        }
        self.drain_tool_output();
        if self.paint_node.is_some() || code_focus {
            // The painter / code editor own the mouse and keys.
        } else if self.view2d {
            self.controls_2d();
        } else {
            self.camera_controls(dt);
        }
        if self.ui.typing() || code_focus || self.flying {
            // Keys belong to the text field.
        } else if self.key_pressed(Key::Num1) {
            self.gizmo = Gizmo::Move;
        }
        if self.key_pressed(Key::Num2) {
            self.gizmo = Gizmo::Rotate;
        }
        if self.key_pressed(Key::Num3) {
            self.gizmo = Gizmo::Scale;
        }
        if self.raw.is_down(Key::Q) && !self.ui.typing() && !code_focus && !self.flying {
            self.cam.2 = (self.cam.2 * (1.0 - dt * 1.5)).max(1.0);
        }
        if self.raw.is_down(Key::E) && !self.ui.typing() && !code_focus && !self.flying {
            self.cam.2 = (self.cam.2 * (1.0 + dt * 1.5)).min(400.0);
        }
        if self.key_pressed(Key::F) && !self.ui.typing() && !code_focus && !self.flying && !self.raw.is_down(Key::Ctrl) {
            if let Some(s) = self.selected {
                self.cam.3 = self.node_origin(s);
                self.cam.2 = self.cam.2.min(12.0);
            }
        }
        let stepping = std::mem::take(&mut self.step_once);
        if self.play == PlayState::Playing || (self.play == PlayState::Paused && stepping) {
            let map = self.input_map;
            let dt = if stepping { 1.0 / 60.0 } else { dt };
            self.scripts.update(&mut self.tree, dt, Some((&map, &*input)));
            for e in self.scripts.errors.drain(..) {
                self.console.push(format!("ERROR {e}"));
            }
            self.tree.update_transforms();
            if !self.selected.is_some_and(|s| self.tree.contains(s)) {
                self.selected = None;
            }
            let tree = &self.tree;
            self.extra.retain(|e| tree.contains(*e));
        }
    }

    fn render(&mut self, eng: &mut Engine) {
        let (mut view, mut proj) = self.camera(eng.aspect());
        if self.play != PlayState::Edit && self.game_cam {
            if let Some(cv) = rail_scene::current_camera(&self.tree) {
                view = cv.view;
                proj = cv.proj(eng.aspect());
            }
        }
        self.view_proj = proj * view;
        let params = FrameParams { width: eng.fb.width(), height: eng.fb.height(), clear_color: THEME_BG, fog_start: 200.0, fog_end: 400.0, ..Default::default() };
        eng.r.begin_frame(&view, &proj, params);
        self.list.clear();
        collect_draws(&self.tree, &mut self.list);
        replay(&mut eng.r, &self.meshes, &self.list);
    }

    fn hud(&mut self, c: &mut Canvas) {
        if (self.lay.w, self.lay.h) != (c.w as i32, c.h as i32) {
            self.lay = Layout::new(c.w as i32, c.h as i32);
        }
        // Panels first so `over_ui` is known when the viewport handles input.
        self.toolbar(c);
        self.tree_panel(c);
        self.assets_panel(c);
        self.inspector(c);
        self.bottom_panel(c);
        self.viewport(c);
        if self.paint_node.is_some() {
            self.paint_panel(c);
        }
        self.tab_bar(c);
        if self.code.is_some() {
            self.code_panel(c);
        }
    }

    fn observe_frame(&mut self, total_ms: f32) {
        self.frame_ms[self.frame_i] = total_ms;
        self.frame_i = (self.frame_i + 1) % 120;
    }

    fn report(&self) -> Option<String> {
        Some(format!("editor: '{}' {} nodes, {} undo steps, state {:?}", self.name, self.tree.len(), self.undo.len(), self.play))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_core::QualityTier;

    fn setup() -> (PathBuf, Editor) {
        let dir = std::env::temp_dir().join(format!("rail-legacy-editor-{}-{}", std::process::id(), rand_suffix()));
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(
            dir.join("main.rscn"),
            r#"Scene(name: "test", resources: {"box": Cuboid(half: (0.5, 0.5, 0.5), color: (0.8, 0.4, 0.2))},
            nodes: [
                (name: "root", kind: Node3D),
                (name: "a", kind: MeshInstance(mesh: "box"), data: Script(file: "scripts/up.rail")),
                (name: "b", kind: MeshInstance(mesh: "box"), pos: (3, 0, 0)),
            ])"#,
        )
        .unwrap();
        std::fs::write(dir.join("scripts/up.rail"), "fn process(dt) { set_pos(pos() + vec3(0, 1, 0) * dt) }").unwrap();
        let ed = Editor::open(dir.join("main.rscn"), &dir).unwrap();
        (dir, ed)
    }

    fn rand_suffix() -> u32 {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }

    /// Run one editor frame with the mouse at (x, y) px.
    fn frame(ed: &mut Editor, eng: &mut Engine, x: i32, y: i32, left: bool) {
        // (x, y) are logical pixels; the window reports normalized positions.
        let s = ed.ui_scale(eng.out_w, eng.out_h).unwrap_or(1);
        let (lw, lh) = (eng.out_w as i32 / s, eng.out_h as i32 / s);
        let mut raw = RawInput::default();
        raw.mouse_x = x as f32 / lw as f32;
        raw.mouse_y = y as f32 / lh as f32;
        raw.set(Key::MouseLeft, left);
        ed.raw_input(&raw);
        let mut act = ActionState::default();
        ed.update(1.0 / 60.0, &mut act);
        ed.render(eng);
        eng.flush();
        eng.resolve();
        let mut c = Canvas::scaled(&mut eng.out, eng.out_w, eng.out_h, s);
        ed.hud(&mut c);
    }

    fn click(ed: &mut Editor, eng: &mut Engine, x: i32, y: i32) {
        frame(ed, eng, x, y, false);
        frame(ed, eng, x, y, true);
        frame(ed, eng, x, y, false);
    }

    fn node(ed: &Editor, name: &str) -> NodeId {
        ed.tree.find_path(&format!("root/{name}")).unwrap()
    }

    #[test]
    fn select_edit_undo_redo_save() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        // Tree rows (below the search box): root at y=34, a at y=42, b at y=50.
        click(&mut ed, &mut eng, 40, 45);
        let a = node(&ed, "a");
        assert_eq!(ed.selected, Some(a));
        // Drag POSITION X field (first field: y = 12 + 10 + 8) right by 50 px.
        let (fx, fy) = (DEFAULT_LAYOUT.inspector.x + 60, DEFAULT_LAYOUT.inspector.y + 31);
        frame(&mut ed, &mut eng, fx, fy, false);
        frame(&mut ed, &mut eng, fx, fy, true);
        frame(&mut ed, &mut eng, fx + 25, fy, true);
        frame(&mut ed, &mut eng, fx + 50, fy, true);
        frame(&mut ed, &mut eng, fx + 50, fy, false);
        let x = ed.tree.local(a).unwrap().pos.x;
        assert!((x - 1.0).abs() < 1e-4, "dragged x = {x}");
        assert!(ed.dirty);
        assert!(ed.undo());
        assert_eq!(ed.tree.local(node(&ed, "a")).unwrap().pos.x, 0.0, "undo restores");
        assert!(ed.redo());
        assert!((ed.tree.local(node(&ed, "a")).unwrap().pos.x - 1.0).abs() < 1e-4, "redo reapplies");
        // Add a node from the asset browser (first mesh button) and save.
        click(&mut ed, &mut eng, DEFAULT_LAYOUT.assets.x + 20, DEFAULT_LAYOUT.assets.y + 13);
        assert_eq!(ed.tree.len(), 1 + 4);
        ed.save().unwrap();
        let text = std::fs::read_to_string(dir.join("main.rscn")).unwrap();
        assert!(text.contains("Script(file: \"scripts/up.rail\")"), "node data survives save:\n{text}");
        let again = Editor::open(dir.join("main.rscn"), &dir).unwrap();
        assert_eq!(again.tree.len(), ed.tree.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn play_runs_scripts_and_stop_restores() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        click(&mut ed, &mut eng, 15, 5); // PLAY
        assert_eq!(ed.play, PlayState::Playing);
        for _ in 0..60 {
            frame(&mut ed, &mut eng, 300, 100, false);
        }
        assert!(ed.tree.local(node(&ed, "a")).unwrap().pos.y > 0.9, "script ran");
        click(&mut ed, &mut eng, 45, 5); // STOP
        assert_eq!(ed.play, PlayState::Edit);
        assert_eq!(ed.tree.local(node(&ed, "a")).unwrap().pos.y, 0.0, "stop restores the edited scene");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn viewport_pick_and_gizmo_drag() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        frame(&mut ed, &mut eng, 0, 0, false);
        let b = node(&ed, "b");
        let (sx, sy) = ed.project(ed.node_origin(b)).unwrap();
        click(&mut ed, &mut eng, sx as i32, sy as i32);
        assert_eq!(ed.selected, Some(b), "picked in the viewport");
        // Drag the X handle 30 px along its screen direction.
        frame(&mut ed, &mut eng, 0, 0, false);
        let (p0, p1, _) = ed.handle(0).unwrap();
        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
        let l = (dx * dx + dy * dy).sqrt();
        let (hx, hy) = (p1.0 as i32, p1.1 as i32);
        let (tx, ty) = ((p1.0 + dx / l * 30.0) as i32, (p1.1 + dy / l * 30.0) as i32);
        frame(&mut ed, &mut eng, hx, hy, false);
        frame(&mut ed, &mut eng, hx, hy, true);
        frame(&mut ed, &mut eng, tx, ty, true);
        frame(&mut ed, &mut eng, tx, ty, false);
        let p = ed.tree.local(b).unwrap().pos;
        assert!(p.x > 3.3 && p.y.abs() < 1e-4 && p.z.abs() < 1e-4, "moved along X only: {p:?}");
        assert!(ed.undo());
        assert_eq!(ed.tree.local(node(&ed, "b")).unwrap().pos.x, 3.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn works_at_1080p_and_on_wide_layouts() {
        let (dir, mut ed) = setup();
        // 1920x1080: editor UI scale 2 -> a 960x540 workspace.
        let mut eng = Engine::with_output(QualityTier::Low, Some(0), Some((480, 270)), (1920, 1080));
        frame(&mut ed, &mut eng, 0, 0, false);
        assert_eq!((ed.lay.w, ed.lay.h), (960, 540));
        assert_eq!(ed.lay.inspector.x, 820);
        click(&mut ed, &mut eng, 40, 45);
        assert_eq!(ed.selected, Some(node(&ed, "a")));
        // Inspector text is drawn 2x: some physical pixel inside the panel is lit.
        let lit = (40 * 2..60 * 2).any(|y| (1650..1900).any(|x| eng.out[y * 1920 + x] == rail_ui::widgets::THEME_TEXT));
        assert!(lit);
        // 1600x900: scale 1 -> logical 1600x900, panels follow the edges.
        let mut eng = Engine::with_output(QualityTier::Low, Some(0), Some((400, 225)), (1600, 900));
        frame(&mut ed, &mut eng, 0, 0, false);
        assert_eq!((ed.lay.w, ed.lay.h), (1600, 900));
        assert_eq!(ed.lay.inspector.x, 1460);
        let b = node(&ed, "b");
        frame(&mut ed, &mut eng, 0, 0, false);
        let (sx, sy) = ed.project(ed.node_origin(b)).unwrap();
        click(&mut ed, &mut eng, sx as i32, sy as i32);
        assert_eq!(ed.selected, Some(b), "picking uses logical coordinates");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One frame with keys held and typed text.
    fn keys(ed: &mut Editor, eng: &mut Engine, held: &[Key], text: &str) {
        let mut raw = RawInput::default();
        raw.mouse_x = 0.5;
        raw.mouse_y = 0.5;
        for k in held {
            raw.set(*k, true);
        }
        for ch in text.chars() {
            raw.push_text(ch);
        }
        ed.raw_input(&raw);
        let mut act = ActionState::default();
        ed.update(1.0 / 60.0, &mut act);
        ed.render(eng);
        eng.flush();
        eng.resolve();
        let mut c = Canvas::new(&mut eng.out, OUT_W, OUT_H);
        ed.hud(&mut c);
    }

    fn press(ed: &mut Editor, eng: &mut Engine, held: &[Key]) {
        keys(ed, eng, &[], "");
        keys(ed, eng, held, "");
        keys(ed, eng, &[], "");
    }

    #[test]
    fn rename_by_typing_and_search_filter() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        click(&mut ed, &mut eng, 40, 45); // select a
        let a = node(&ed, "a");
        // Click the name field, select-all is not needed: End, 1 backspace, type.
        click(&mut ed, &mut eng, DEFAULT_LAYOUT.inspector.x + 20, DEFAULT_LAYOUT.inspector.y + 13);
        assert!(ed.ui.typing());
        // Shortcuts are off while typing: Delete edits text instead of deleting the node.
        press(&mut ed, &mut eng, &[Key::Backspace]);
        keys(&mut ed, &mut eng, &[], "lpha");
        press(&mut ed, &mut eng, &[Key::Enter]);
        assert!(!ed.ui.typing());
        assert_eq!(ed.tree.get(a).unwrap().name.as_str(), "lpha");
        assert!(ed.tree.contains(a));
        assert!(ed.undo());
        assert!(ed.tree.find_path("root/a").is_some(), "rename is undoable");
        // Search: type into the box, only matching rows remain.
        click(&mut ed, &mut eng, 40, 27);
        keys(&mut ed, &mut eng, &[], "b");
        press(&mut ed, &mut eng, &[Key::Enter]);
        assert_eq!(ed.search, "b");
        // First visible row is now "b".
        click(&mut ed, &mut eng, 40, 37);
        assert_eq!(ed.selected, Some(node(&ed, "b")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_select_copy_paste_duplicate_delete() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        click(&mut ed, &mut eng, 40, 45); // a
        keys(&mut ed, &mut eng, &[Key::Ctrl], "");
        frame_ctrl(&mut ed, &mut eng, 40, 53); // ctrl+click b
        assert_eq!(ed.selection().len(), 2);
        let before = ed.tree.len();
        // Ctrl+D duplicates both, keeps their script data, selects the copies.
        press(&mut ed, &mut eng, &[Key::Ctrl, Key::D]);
        assert_eq!(ed.tree.len(), before + 2);
        assert_eq!(ed.selection().len(), 2);
        assert!(ed.data.len() >= 2, "script data copied with the node");
        // The primary selection was b (x = 3): its copy sits at x = 4.
        let copy = ed.selected.unwrap();
        assert!((ed.tree.local(copy).unwrap().pos.x - 4.0).abs() < 1e-5, "pasted with an offset");
        // Ctrl+C / Ctrl+V.
        press(&mut ed, &mut eng, &[Key::Ctrl, Key::C]);
        press(&mut ed, &mut eng, &[Key::Ctrl, Key::V]);
        assert_eq!(ed.tree.len(), before + 4);
        // Delete removes the selection; Ctrl+Z brings it back.
        press(&mut ed, &mut eng, &[Key::Delete]);
        assert_eq!(ed.tree.len(), before + 2);
        press(&mut ed, &mut eng, &[Key::Ctrl, Key::Z]);
        assert_eq!(ed.tree.len(), before + 4);
        press(&mut ed, &mut eng, &[Key::Ctrl, Key::Y]);
        assert_eq!(ed.tree.len(), before + 2);
        // Escape clears the selection.
        press(&mut ed, &mut eng, &[Key::Escape]);
        assert!(ed.selection().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn frame_ctrl(ed: &mut Editor, eng: &mut Engine, x: i32, y: i32) {
        for down in [false, true, false] {
            let mut raw = RawInput::default();
            raw.mouse_x = x as f32 / OUT_W as f32;
            raw.mouse_y = y as f32 / OUT_H as f32;
            raw.set(Key::MouseLeft, down);
            raw.set(Key::Ctrl, true);
            ed.raw_input(&raw);
            let mut act = ActionState::default();
            ed.update(1.0 / 60.0, &mut act);
            ed.render(eng);
            eng.flush();
            eng.resolve();
            let mut c = Canvas::new(&mut eng.out, OUT_W, OUT_H);
            ed.hud(&mut c);
        }
    }

    #[test]
    fn drag_reparent_keeps_world_position_and_gizmo_moves_all() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        let (a, b) = (node(&ed, "a"), node(&ed, "b"));
        // Drag row b (y=50) onto row a (y=42).
        frame(&mut ed, &mut eng, 40, 53, false);
        frame(&mut ed, &mut eng, 40, 53, true);
        frame(&mut ed, &mut eng, 40, 48, true);
        frame(&mut ed, &mut eng, 40, 45, true);
        frame(&mut ed, &mut eng, 40, 45, false);
        assert_eq!(ed.tree.get(b).unwrap().parent(), Some(a), "b is now a child of a");
        let w = ed.node_origin(b);
        assert!((w - Vec3::new(3.0, 0.0, 0.0)).length() < 1e-4, "world position kept: {w:?}");
        // A node cannot be dropped into its own child.
        assert!(!ed.reparent(a, b));
        // Gizmo moves every selected root by the same world offset.
        ed.select(Some(a), false);
        let root_b = ed.tree.find_path("root").unwrap();
        ed.reparent(b, root_b);
        ed.select(Some(b), true); // a + b
        frame(&mut ed, &mut eng, 0, 0, false);
        let (pa, pb) = (ed.node_origin(a), ed.node_origin(b));
        let (p0, p1, _) = ed.handle(0).unwrap();
        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
        let l = (dx * dx + dy * dy).sqrt();
        let (hx, hy) = (p1.0 as i32, p1.1 as i32);
        let (tx, ty) = ((p1.0 + dx / l * 30.0) as i32, (p1.1 + dy / l * 30.0) as i32);
        frame(&mut ed, &mut eng, hx, hy, false);
        frame(&mut ed, &mut eng, hx, hy, true);
        frame(&mut ed, &mut eng, tx, ty, true);
        frame(&mut ed, &mut eng, tx, ty, false);
        let (da, db) = (ed.node_origin(a) - pa, ed.node_origin(b) - pb);
        assert!(da.x > 0.3 && (da - db).length() < 1e-4, "both moved by {da:?} / {db:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn primitives_params_import_and_prefabs() {
        let (dir, mut ed) = setup();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/tri.obj"), "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        // CUBE button in the asset panel.
        click(&mut ed, &mut eng, DEFAULT_LAYOUT.assets.x + 10, DEFAULT_LAYOUT.assets.y + 14);
        let cube = ed.selected.unwrap();
        let NodeKind::MeshInstance { mesh, .. } = ed.tree.get(cube).unwrap().kind else { panic!() };
        assert_eq!(ed.lib.name_of(mesh), Some("cube"));
        // Edit the resource: half.x 0.5 -> 2.0 rebuilds the mesh in place.
        assert!(ed.set_mesh_param(mesh, "half", 3, 0, 2.0));
        assert!(ed.meshes.get(mesh).unwrap().bounds_radius > 2.0);
        // Import a model through the FILES list logic and save a prefab.
        let m = ed.import_model("models/tri.obj").unwrap();
        assert_eq!(ed.tree.get(m).unwrap().name.as_str(), "tri");
        ed.select(Some(cube), false);
        let rel = ed.save_prefab().unwrap();
        assert_eq!(rel, "prefabs/cube.rscn");
        let inst = ed.instance_scene(&rel).unwrap();
        assert!(ed.tree.contains(inst));
        // Saving writes the new resources; reopening rebuilds them.
        ed.save().unwrap();
        let text = std::fs::read_to_string(dir.join("main.rscn")).unwrap();
        assert!(text.contains("Cuboid(half: (2, 0.5, 0.5)") && text.contains("Obj(\"models/tri.obj\")"), "{text}");
        let again = Editor::open(dir.join("main.rscn"), &dir).unwrap();
        assert_eq!(again.tree.len(), ed.tree.len());
        assert!(ed.instance_scene("main.rscn").is_err(), "no self-instancing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fly_camera_and_local_gizmo() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        frame(&mut ed, &mut eng, 300, 150, false);
        let eye0 = ed.eye();
        // Hold right mouse + W over the viewport: the eye moves forward.
        for _ in 0..30 {
            let mut raw = RawInput::default();
            raw.mouse_x = 300.0 / OUT_W as f32;
            raw.mouse_y = 150.0 / OUT_H as f32;
            raw.set(Key::MouseRight, true);
            raw.set(Key::W, true);
            ed.raw_input(&raw);
            let mut act = ActionState::default();
            ed.update(1.0 / 60.0, &mut act);
            ed.render(&mut eng);
            let mut c = Canvas::new(&mut eng.out, OUT_W, OUT_H);
            ed.hud(&mut c);
        }
        let fwd = (ed.cam.3 - eye0).normalize_or_zero();
        let moved = ed.eye() - eye0;
        assert!(moved.length() > 1.0 && moved.dot(fwd) > 0.9 * moved.length(), "flew forward: {moved:?}");
        // Local axes follow the node rotation.
        let a = node(&ed, "a");
        let mut t = ed.tree.local(a).unwrap();
        t.rot = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
        ed.tree.set_local(a, t);
        ed.tree.update_transforms();
        ed.select(Some(a), false);
        ed.local = true;
        let x = ed.axis_dir(0);
        assert!((x - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-4, "{x:?}");
        ed.local = false;
        assert_eq!(ed.axis_dir(0), Vec3::new(1.0, 0.0, 0.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripts_new_edit_errors_live_vars_and_step() {
        let (dir, mut ed) = setup();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        let b = node(&ed, "b");
        let rel = ed.new_script(b).unwrap();
        assert_eq!(rel, "scripts/b.rail");
        assert_eq!(ed.script_of(b), Some((true, rel.clone())));
        assert!(ed.code.as_ref().unwrap().error.is_none());
        // Type a syntax error at the end and save: error line is marked, file still written.
        {
            let ce = ed.code.as_mut().unwrap();
            ce.row = ce.lines.len() - 1;
            ce.col = 0;
            for ch in "fn broken( {".chars() {
                ce.insert(ch);
            }
        }
        assert!(ed.save_script());
        let ce = ed.code.as_ref().unwrap();
        assert!(ce.error.is_some());
        assert!(std::fs::read_to_string(dir.join(&rel)).unwrap().contains("fn broken"));
        // Fix it through the editor: delete the bad line.
        {
            let ce = ed.code.as_mut().unwrap();
            ce.lines.pop();
        }
        ed.save_script();
        assert!(ed.code.as_ref().unwrap().error.is_none());
        // Play: the template's `speed` var is visible and editable live.
        ed.play();
        frame(&mut ed, &mut eng, 300, 100, false);
        ed.select(Some(b), false);
        frame(&mut ed, &mut eng, 300, 100, false);
        let vars = ed.scripts.script_vars(b);
        assert_eq!(vars.first().map(|v| v.0.as_str()), Some("speed"));
        assert!(ed.scripts.set_script_var(b, "speed", rail_script::Value::Num(0.0)));
        // Pause + STEP advances exactly one frame of scripts.
        ed.play(); // pause
        let ya = ed.tree.local(node(&ed, "a")).unwrap().pos.y;
        frame(&mut ed, &mut eng, 300, 100, false);
        assert_eq!(ed.tree.local(node(&ed, "a")).unwrap().pos.y, ya, "paused");
        ed.step_once = true;
        frame(&mut ed, &mut eng, 300, 100, false);
        assert!(ed.tree.local(node(&ed, "a")).unwrap().pos.y > ya, "stepped");
        ed.stop();
        assert!(ed.detach_script(b));
        assert_eq!(ed.script_of(b), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tile_painter_pen_fill_erase_resize_undo() {
        let (dir, _) = setup();
        std::fs::write(
            dir.join("level.rscn"),
            r######"Scene(name: "lvl", nodes: [(name: "root", kind: Node3D), (name: "Grid", kind: Custom("GridMap"), data: GridMap(cell: 2, rows: ["#####", "#...#", "#...#", "#####"]))])"######,
        )
        .unwrap();
        let mut ed = Editor::open(dir.join("level.rscn"), &dir).unwrap();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        let g = ed.tree.find_path("root/Grid").unwrap();
        ed.select(Some(g), false);
        // PAINT TILES button opens the painter.
        ed.paint_node = Some(g);
        frame(&mut ed, &mut eng, 300, 150, false);
        ed.brush = Brush::Pen;
        ed.brush_char = b'P';
        assert!(ed.paint_cell(g, 1, 1));
        ed.brush = Brush::Fill;
        ed.brush_char = b'L';
        assert!(ed.paint_cell(g, 2, 2));
        let rows = ed.grid_rows(g).unwrap();
        assert_eq!(rows[1], b"#PLL#");
        assert_eq!(rows[2], b"#LLL#");
        ed.brush = Brush::Erase;
        assert!(ed.paint_cell(g, 3, 2));
        assert_eq!(ed.grid_rows(g).unwrap()[2], b"#LL.#");
        assert!(ed.resize_grid(g, 2, 1));
        let rows = ed.grid_rows(g).unwrap();
        assert_eq!((rows[0].len(), rows.len()), (7, 5));
        assert!(ed.undo(), "resize is undoable");
        assert_eq!(ed.grid_rows(g).unwrap().len(), 4);
        // Painting with the mouse in the painter view: one stroke.
        let vp = DEFAULT_LAYOUT.viewport;
        ed.brush = Brush::Pen;
        ed.brush_char = b'#';
        frame(&mut ed, &mut eng, vp.x + vp.w / 2, vp.y + vp.h / 2, false);
        frame(&mut ed, &mut eng, vp.x + vp.w / 2, vp.y + vp.h / 2, true);
        frame(&mut ed, &mut eng, vp.x + vp.w / 2, vp.y + vp.h / 2, false);
        let n_hash: usize = ed.grid_rows(g).unwrap().iter().map(|r| r.iter().filter(|&&c| c == b'#').count()).sum();
        assert!(n_hash > 14, "painted by mouse");
        // Saved data round-trips into a GridMap.
        ed.save().unwrap();
        let text = std::fs::read_to_string(dir.join("level.rscn")).unwrap();
        assert!(text.contains("GridMap(") && text.contains("\"#PL"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_2d_sprites_and_scene_tabs_and_project() {
        let (dir, mut ed) = setup();
        std::fs::write(dir.join("project.rail"), "Project(name: \"t\", main_scene: \"main.rscn\", window: (1920, 1080))").unwrap();
        std::fs::write(dir.join("other.rscn"), r#"Scene(name: "other", nodes: [(name: "o", kind: Node2D)])"#).unwrap();
        let mut ed2 = Editor::open(dir.join("main.rscn"), &dir).unwrap();
        assert_eq!(ed2.project.as_ref().unwrap().window, (1920.0, 1080.0));
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
        // 2D: add a sprite, it is picked and moved with the gizmo on X.
        ed.view2d = true;
        ed.cam = (0.0, 0.0, 10.0, Vec3::ZERO);
        let s = ed.add_node("Sprite", NodeKind::Sprite2D { texture: u32::MAX, size: rail_math::Vec2::new(1.0, 1.0), color: Vec3::ONE }).unwrap();
        ed.select(None, false);
        frame(&mut ed, &mut eng, 0, 0, false);
        let (sx, sy) = ed.project(ed.node_origin(s)).unwrap();
        assert!((sx - 320.0).abs() < 2.0 && (sy - 180.0).abs() < 2.0, "sprite at the view centre: {sx},{sy}");
        click(&mut ed, &mut eng, sx as i32, sy as i32);
        assert!(ed.selected.is_some());
        // Tabs: edit main, open other, switch back: edits are kept.
        let a = node(&ed, "a");
        ed.rename(a, "edited");
        ed.view2d = false;
        ed.open_scene("other.rscn").unwrap();
        assert_eq!(ed.name, "other");
        assert!(ed.tree.find_path("o").is_some());
        ed.switch_tab(0);
        assert_eq!(ed.name, "test");
        assert!(ed.tree.find_path("root/edited").is_some(), "edits survive tab switches");
        assert!(ed.undo(), "undo history is per tab");
        // Project settings save.
        ed2.project.as_mut().unwrap().window = (1280.0, 720.0);
        ed2.save_project_settings().unwrap();
        let t = std::fs::read_to_string(dir.join("project.rail")).unwrap();
        assert!(t.contains("window: (1280, 720)"), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn euler_round_trip() {
        for e in [[30.0f32, 20.0, 10.0], [-120.0, -45.0, 5.0], [0.0, 0.0, 90.0]] {
            let back = euler_of(quat_of(e));
            for k in 0..3 {
                assert!((back[k] - e[k]).abs() < 0.01, "{e:?} -> {back:?}");
            }
        }
    }
}
/// Developer tool: `RAIL_SCENE=.. RAIL_BASE=.. RAIL_OUT=shot.png cargo test -p
/// rail-legacy-editor --no-default-features editor_screenshot -- --ignored`.
#[cfg(test)]
mod shot {
    use super::*;
    #[test]
    #[ignore]
    fn editor_screenshot() {
        let path = std::env::var("RAIL_SCENE").unwrap();
        let base = std::env::var("RAIL_BASE").unwrap();
        let mut ed = Editor::open(&path, &base).unwrap();
        let mut eng = Engine::with_output(rail_core::QualityTier::High, Some(0), None, (1920, 1080));
        let mut act = ActionState::default();
        let mut run = |ed: &mut Editor, eng: &mut Engine, x: i32, y: i32, down: bool| {
            let mut raw = RawInput::default();
            raw.mouse_x = x as f32 / 960.0;
            raw.mouse_y = y as f32 / 540.0;
            raw.set(Key::MouseLeft, down);
            ed.raw_input(&raw);
            ed.update(1.0 / 60.0, &mut act);
            ed.render(eng);
            eng.flush();
            eng.resolve();
            let mut c = Canvas::scaled(&mut eng.out, 1920, 1080, 2);
            ed.hud(&mut c);
        };
        if let Ok(n) = std::env::var("RAIL_PAINT") {
            let id = ed.tree.ordered().iter().copied().find(|&i| ed.tree.get(i).is_some_and(|x| x.name.as_str() == n));
            ed.select(id, false);
            ed.paint_node = id;
        }
        if let Ok(f) = std::env::var("RAIL_CODE") {
            ed.open_script(&f);
        }
        for (x, y, d) in [(0, 0, false), (40, 61, false), (40, 61, true), (40, 61, false), (40, 69, false), (500, 300, false)] {
            run(&mut ed, &mut eng, x, y, d);
        }
        rail_assets::png::write(&std::env::var("RAIL_OUT").unwrap(), &eng.out, 1920, 1080).unwrap();
    }
}
