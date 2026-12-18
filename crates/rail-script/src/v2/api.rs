//! The engine side of Rail Script: node properties, node lookup, groups,
//! signals, simple collision (boxes of mesh nodes) and requests the game
//! handles at the end of the frame (spawn, free, change scene, sound).

use super::value::Val;
use super::vm::Api;
use crate::ScriptCtx;
use rail_math::{Quat, Vec2, Vec3};
use rail_scene::{NodeId, NodeKind, SceneTree, Transform};
use std::rc::Rc;

/// Something the game does after the scripts ran this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Free(NodeId),
    Spawn { path: String, parent: NodeId },
    ChangeScene(String),
    Sound(String),
    Animation(NodeId, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub from: NodeId,
    pub signal: Rc<str>,
    pub to: NodeId,
    pub method: Rc<str>,
}

/// State shared by all scripts of a scene.
#[derive(Debug)]
pub struct Bus {
    /// Signals emitted this frame, with their arguments.
    pub signals: Vec<(NodeId, Rc<str>, Vec<Val>)>,
    pub connections: Vec<Connection>,
    pub requests: Vec<Request>,
    pub groups: Vec<(NodeId, Rc<str>)>,
    rng: u64,
}

impl Default for Bus {
    fn default() -> Self {
        Bus { signals: Vec::new(), connections: Vec::new(), requests: Vec::new(), groups: Vec::new(), rng: 0x9E37_79B9_7F4A_7C15 }
    }
}

impl Bus {
    pub fn next_random(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn parent_of(tree: &SceneTree, n: NodeId) -> Option<NodeId> {
    tree.get(n).and_then(|x| x.parent())
}

fn is_2d(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Node2D | NodeKind::Sprite2D { .. })
}

/// YXZ Euler angles (radians) of a rotation, like the editor shows them.
pub fn to_euler(q: Quat) -> Vec3 {
    let axes = [q.rotate(Vec3::X), q.rotate(Vec3::Y), q.rotate(Vec3::Z)];
    let c = |r: usize, k: usize| axes[k].get(r);
    let x = (-c(1, 2)).clamp(-1.0, 1.0).asin();
    let (y, z) = if c(1, 2).abs() < 0.9999 { (c(0, 2).atan2(c(2, 2)), c(1, 0).atan2(c(1, 1))) } else { ((-c(2, 0)).atan2(c(0, 0)), 0.0) };
    Vec3::new(x, y, z)
}

pub fn from_euler(e: Vec3) -> Quat {
    Quat::from_axis_angle(Vec3::Y, e.y) * Quat::from_axis_angle(Vec3::X, e.x) * Quat::from_axis_angle(Vec3::Z, e.z)
}

/// The scene as scripts see it.
pub struct SceneApi<'c, 'a> {
    pub ctx: &'c mut ScriptCtx<'a>,
}

fn vec3_of(v: &Val, what: &str) -> Result<Vec3, String> {
    match v {
        Val::Vec3(x) => Ok(*x),
        Val::Vec2(x) => Ok(Vec3::new(x.x, x.y, 0.0)),
        o => Err(format!("{what} must be a Vec3, not {}", o.ty().name())),
    }
}

/// World-space box of a node that collides: mesh nodes and areas.
fn node_box(tree: &SceneTree, n: NodeId) -> Option<(Vec3, Vec3)> {
    let node = tree.get(n)?;
    let half = match node.kind {
        NodeKind::MeshInstance { .. } => Vec3::splat(0.5),
        NodeKind::Area { half, .. } => half,
        _ => return None,
    };
    if !node.visible_in_tree() {
        return None;
    }
    let m = tree.global(n)?;
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for i in 0..8 {
        let c = Vec3::new(if i & 1 == 0 { -half.x } else { half.x }, if i & 2 == 0 { -half.y } else { half.y }, if i & 4 == 0 { -half.z } else { half.z });
        let p = m.transform_point(c);
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    Some((lo, hi))
}

fn overlaps(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    a.0.x < b.1.x && a.1.x > b.0.x && a.0.y < b.1.y && a.1.y > b.0.y && a.0.z < b.1.z && a.1.z > b.0.z
}

fn all_nodes(tree: &SceneTree) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![tree.root()];
    while let Some(n) = stack.pop() {
        out.push(n);
        stack.extend(tree.children(n));
    }
    out
}

fn is_inside(tree: &SceneTree, n: NodeId, ancestor: NodeId) -> bool {
    let mut cur = Some(n);
    while let Some(c) = cur {
        if c == ancestor {
            return true;
        }
        cur = parent_of(tree, c);
    }
    false
}

/// First box hit by the segment from `a` to `b`: (node, point, distance 0..1).
pub fn raycast(tree: &SceneTree, a: Vec3, b: Vec3, skip: Option<NodeId>) -> Option<(NodeId, Vec3, f32)> {
    let d = b - a;
    let mut best: Option<(NodeId, Vec3, f32)> = None;
    for n in all_nodes(tree) {
        if skip.is_some_and(|s| is_inside(tree, n, s)) {
            continue;
        }
        let Some((lo, hi)) = node_box(tree, n) else { continue };
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        let mut hit = true;
        for i in 0..3 {
            let (o, dd, l, h) = (a.get(i), d.get(i), lo.get(i), hi.get(i));
            if dd.abs() < 1e-9 {
                if o < l || o > h {
                    hit = false;
                    break;
                }
            } else {
                let (mut ta, mut tb) = ((l - o) / dd, (h - o) / dd);
                if ta > tb {
                    std::mem::swap(&mut ta, &mut tb);
                }
                t0 = t0.max(ta);
                t1 = t1.min(tb);
                if t0 > t1 {
                    hit = false;
                    break;
                }
            }
        }
        if hit && best.is_none_or(|(_, _, t)| t0 < t) {
            best = Some((n, a + d * t0, t0));
        }
    }
    best
}

impl SceneApi<'_, '_> {
    fn tree(&mut self) -> &mut SceneTree {
        self.ctx.tree
    }

    fn find(&self, from: NodeId, path: &str) -> Option<NodeId> {
        let tree = &*self.ctx.tree;
        let mut cur = if path.starts_with('/') { tree.root() } else { from };
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = match part {
                "." => cur,
                ".." => parent_of(tree, cur)?,
                name => tree.children(cur).into_iter().find(|c| tree.get(*c).is_some_and(|n| n.name.as_str() == name))?,
            };
        }
        Some(cur)
    }

    fn in_group(&self, n: NodeId, g: &str) -> bool {
        self.ctx.bus.groups.iter().any(|(x, y)| *x == n && &**y == g)
    }

    fn move_and_collide(&mut self, n: NodeId, motion: Vec3) -> Result<bool, String> {
        let tree = &mut *self.ctx.tree;
        let local = tree.local(n).ok_or("node was removed")?;
        let me_box = |tree: &SceneTree| -> (Vec3, Vec3) {
            node_box(tree, n).unwrap_or_else(|| {
                let p = tree.global(n).map(|m| m.transform_point(Vec3::ZERO)).unwrap_or(Vec3::ZERO);
                (p - Vec3::splat(0.25), p + Vec3::splat(0.25))
            })
        };
        let others: Vec<(Vec3, Vec3)> = all_nodes(tree).into_iter().filter(|o| !is_inside(tree, *o, n) && !is_inside(tree, n, *o)).filter_map(|o| node_box(tree, o)).collect();
        let start = me_box(tree);
        let blocked = |t: f32| {
            let b = (start.0 + motion * t, start.1 + motion * t);
            others.iter().any(|o| overlaps(b, *o))
        };
        // Step along the motion in pieces smaller than the box, so a fast
        // move cannot jump through a thin wall.
        let size = (start.1 - start.0).x.min((start.1 - start.0).y).min((start.1 - start.0).z).max(0.05);
        let steps = ((motion.length() / (size * 0.5)).ceil() as usize).clamp(1, 256);
        let first_blocked = (1..=steps).map(|i| i as f32 / steps as f32).find(|t| blocked(*t));
        let Some(hit_t) = first_blocked else {
            tree.set_local(n, Transform { pos: local.pos + motion, ..local });
            tree.update_transforms();
            return Ok(false);
        };
        let (mut lo, mut hi) = (hit_t - 1.0 / steps as f32, hit_t);
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if blocked(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        tree.set_local(n, Transform { pos: local.pos + motion * lo, ..local });
        tree.update_transforms();
        Ok(true)
    }
}

impl Api for SceneApi<'_, '_> {
    fn get_prop(&mut self, n: NodeId, name: &str) -> Result<Val, String> {
        let tree = &*self.ctx.tree;
        let node = tree.get(n).ok_or("this node was removed")?;
        let two = is_2d(&node.kind);
        let t = tree.local(n).ok_or("this node was removed")?;
        Ok(match name {
            "position" => {
                if two {
                    Val::Vec2(Vec2::new(t.pos.x, t.pos.y))
                } else {
                    Val::Vec3(t.pos)
                }
            }
            "rotation" | "rotation_degrees" => {
                let e = to_euler(t.rot);
                let k = if name == "rotation" { 1.0 } else { 180.0 / std::f32::consts::PI };
                if two {
                    Val::Float((e.z * k) as f64)
                } else {
                    Val::Vec3(e * k)
                }
            }
            "scale" => {
                if two {
                    Val::Vec2(Vec2::new(t.scale.x, t.scale.y))
                } else {
                    Val::Vec3(t.scale)
                }
            }
            "global_position" => {
                let p = tree.global(n).map(|m| m.transform_point(Vec3::ZERO)).unwrap_or(t.pos);
                if two {
                    Val::Vec2(Vec2::new(p.x, p.y))
                } else {
                    Val::Vec3(p)
                }
            }
            "visible" => Val::Bool(node.visible),
            "name" => Val::str(node.name.as_str()),
            "color" => match node.kind {
                NodeKind::MeshInstance { tint, .. } => Val::Color([tint.x, tint.y, tint.z, 1.0]),
                NodeKind::Sprite2D { color, .. } | NodeKind::Light { color, .. } => Val::Color([color.x, color.y, color.z, 1.0]),
                _ => return Err(format!("'{}' has no color", node.name.as_str())),
            },
            other => return Err(format!("a node has no property '{other}'")),
        })
    }

    fn set_prop(&mut self, n: NodeId, name: &str, v: &Val) -> Result<(), String> {
        let tree = self.tree();
        let node = *tree.get(n).ok_or("this node was removed")?;
        let mut t = tree.local(n).ok_or("this node was removed")?;
        let two = is_2d(&node.kind);
        let num = |v: &Val| v.as_f64().map(|x| x as f32).ok_or_else(|| format!("'{name}' must be a number, not {}", v.ty().name()));
        match name {
            "position" => {
                let p = vec3_of(v, "position")?;
                t.pos = if two { Vec3::new(p.x, p.y, t.pos.z) } else { p };
            }
            "rotation" | "rotation_degrees" => {
                let k = if name == "rotation" { 1.0 } else { std::f32::consts::PI / 180.0 };
                t.rot = if two { Quat::from_axis_angle(Vec3::Z, num(v)? * k) } else { from_euler(vec3_of(v, name)? * k) };
            }
            "scale" => {
                let s = vec3_of(v, "scale")?;
                t.scale = if two { Vec3::new(s.x, s.y, t.scale.z) } else { s };
            }
            "visible" => {
                tree.set_visible(n, v.truthy());
                return Ok(());
            }
            "name" => return Err("'name' can only be read while the game runs".into()),
            "global_position" => return Err("'global_position' can only be read; set 'position' instead".into()),
            "color" => {
                let Val::Color(c) = v else { return Err(format!("'color' must be a Color, not {}", v.ty().name())) };
                let rgb = Vec3::new(c[0], c[1], c[2]);
                let kind = match node.kind {
                    NodeKind::MeshInstance { mesh, shading, .. } => NodeKind::MeshInstance { mesh, tint: rgb, shading },
                    NodeKind::Sprite2D { texture, size, .. } => NodeKind::Sprite2D { texture, size, color: rgb },
                    NodeKind::Light { intensity, range, .. } => NodeKind::Light { color: rgb, intensity, range },
                    _ => return Err(format!("'{}' has no color", node.name.as_str())),
                };
                if let Some(m) = tree.get_mut(n) {
                    m.kind = kind;
                }
                return Ok(());
            }
            other => return Err(format!("a node has no property '{other}'")),
        }
        tree.set_local(n, t);
        tree.update_transforms();
        Ok(())
    }

    fn node_call(&mut self, n: NodeId, m: &str, a: &[Val]) -> Result<Val, String> {
        let text = |i: usize| a.get(i).and_then(|v| v.as_str()).map(str::to_string).ok_or_else(|| format!("{m}() needs text as argument {}", i + 1));
        if !self.ctx.tree.contains(n) {
            return Err(format!("cannot call {m}() on a node that was removed"));
        }
        Ok(match m {
            "get_node" => {
                let p = text(0)?;
                match self.find(n, &p) {
                    Some(x) => Val::Node(x),
                    None => {
                        let from = self.ctx.tree.get(n).map(|x| x.name.as_str().to_string()).unwrap_or_default();
                        return Err(format!("no node at '{p}' (looking from '{from}')"));
                    }
                }
            }
            "get_parent" => parent_of(self.ctx.tree, n).map(Val::Node).unwrap_or_default(),
            "get_children" => Val::array(self.ctx.tree.children(n).map(Val::Node).collect()),
            "queue_free" => {
                self.ctx.bus.requests.push(Request::Free(n));
                Val::Null
            }
            "emit" => {
                let name: Rc<str> = text(0)?.into();
                self.ctx.emitted.push((n, name.clone()));
                self.ctx.bus.signals.push((n, name, a[1..].to_vec()));
                Val::Null
            }
            "connect" => {
                let signal: Rc<str> = text(0)?.into();
                let Some(Val::Node(to)) = a.get(1) else { return Err("connect(signal, node, method) needs a node as the second argument".into()) };
                let method: Rc<str> = text(2)?.into();
                let c = Connection { from: n, signal, to: *to, method };
                if !self.ctx.bus.connections.contains(&c) {
                    self.ctx.bus.connections.push(c);
                }
                Val::Null
            }
            "add_to_group" => {
                let g = text(0)?;
                if !self.in_group(n, &g) {
                    self.ctx.bus.groups.push((n, g.into()));
                }
                Val::Null
            }
            "remove_from_group" => {
                let g = text(0)?;
                self.ctx.bus.groups.retain(|(x, y)| !(*x == n && **y == *g));
                Val::Null
            }
            "is_in_group" => Val::Bool(self.in_group(n, &text(0)?)),
            "get_tree_group" => {
                let g = text(0)?;
                let tree = &*self.ctx.tree;
                Val::array(self.ctx.bus.groups.iter().filter(|(x, y)| **y == *g && tree.contains(*x)).map(|(x, _)| Val::Node(*x)).collect())
            }
            "move_and_collide" => Val::Bool(self.move_and_collide(n, vec3_of(a.first().unwrap_or(&Val::Null), "the motion")?)?),
            "raycast" => {
                let from = vec3_of(a.first().unwrap_or(&Val::Null), "the start")?;
                let to = vec3_of(a.get(1).unwrap_or(&Val::Null), "the end")?;
                match raycast(self.ctx.tree, from, to, Some(n)) {
                    Some((hit, p, _)) => Val::dict(vec![(Val::str("node"), Val::Node(hit)), (Val::str("position"), Val::Vec3(p))]),
                    None => Val::dict(Vec::new()),
                }
            }
            "spawn_scene" => {
                let parent = parent_of(self.ctx.tree, n).unwrap_or(n);
                self.ctx.bus.requests.push(Request::Spawn { path: text(0)?, parent });
                Val::Null
            }
            "change_scene" => {
                self.ctx.bus.requests.push(Request::ChangeScene(text(0)?));
                Val::Null
            }
            "play_sound" => {
                self.ctx.bus.requests.push(Request::Sound(text(0)?));
                Val::Null
            }
            "play_animation" => {
                self.ctx.bus.requests.push(Request::Animation(n, text(0)?));
                Val::Null
            }
            "look_at" => {
                let target = vec3_of(a.first().unwrap_or(&Val::Null), "the target")?;
                let tree = self.tree();
                let mut t = tree.local(n).ok_or("node was removed")?;
                let from = tree.global(n).map(|m| m.transform_point(Vec3::ZERO)).unwrap_or(t.pos);
                let d = target - from;
                if d.length() > 1e-6 {
                    let yaw = (-d.x).atan2(-d.z);
                    let pitch = (d.y / d.length()).clamp(-1.0, 1.0).asin();
                    t.rot = from_euler(Vec3::new(pitch, yaw, 0.0));
                    tree.set_local(n, t);
                    tree.update_transforms();
                }
                Val::Null
            }
            other => {
                let e = format!("a node has no function '{other}'");
                return Err(match super::error::suggest(other, super::compile::NODE_METHODS.iter().map(|x| x.0)) {
                    Some(h) => format!("{e} — {h}"),
                    None => e,
                });
            }
        })
    }

    fn input(&mut self, kind: &str, action: &str) -> bool {
        let Some((map, st)) = self.ctx.input else { return false };
        let Some(a) = map.find(action) else { return false };
        match kind {
            "pressed" => st.held(a),
            "just_pressed" => st.pressed(a),
            _ => st.released(a),
        }
    }

    fn time(&self) -> f64 {
        self.ctx.time
    }

    fn print(&mut self, n: NodeId, text: &str) {
        let name = self.ctx.tree.get(n).map(|x| x.name.as_str().to_string()).unwrap_or_default();
        self.ctx.log.push(format!("[{name}] {text}"));
    }

    fn random(&mut self) -> f64 {
        self.ctx.bus.next_random()
    }
}
