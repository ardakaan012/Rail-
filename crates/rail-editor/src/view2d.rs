//! The 2D workspace: a pixel canvas like Godot's. The blue frame is the game
//! window (1280×720); x grows right, y grows down.
//!
//! Mouse: left-click selects, drag a selected node to move it (Snap or Ctrl
//! snaps to an 8-pixel grid), right- or middle-drag pans, the wheel zooms.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rail_math::Vec3;
use rail_scene::{NodeId, NodeKind};

pub const GAME_SIZE: Vec2 = Vec2::new(1280.0, 720.0);
const SNAP: f32 = 8.0;

pub struct View2D {
    /// Screen position of the world origin, relative to the view's top-left.
    pub offset: Vec2,
    /// Screen pixels per world pixel.
    pub zoom: f32,
    initialized: bool,
    /// Node being dragged: (node, world position at grab, mouse world position at grab).
    drag: Option<(NodeId, Vec2, Vec2)>,
}

impl Default for View2D {
    fn default() -> Self {
        View2D { offset: Vec2::ZERO, zoom: 0.5, initialized: false, drag: None }
    }
}

impl View2D {
    fn to_screen(&self, rect: Rect, w: Vec2) -> Pos2 {
        rect.min + self.offset + w * self.zoom
    }
    fn to_world(&self, rect: Rect, s: Pos2) -> Vec2 {
        (s - rect.min - self.offset) / self.zoom
    }
    /// Fit the game area in the view.
    pub fn frame_all(&mut self, size: Vec2) {
        self.zoom = ((size.x - 40.0) / GAME_SIZE.x).min((size.y - 40.0) / GAME_SIZE.y).clamp(0.05, 8.0);
        self.offset = (size - GAME_SIZE * self.zoom) * 0.5;
    }
}

/// A 2D node's four corners (world pixels), or None for nodes without a box.
fn corners(app: &EditorApp, n: NodeId) -> Option<[Vec2; 4]> {
    let NodeKind::Sprite2D { size, .. } = app.scene.kind_of(n)? else { return None };
    let g = app.scene.global(n);
    let (hx, hy) = (size.x * 0.5, size.y * 0.5);
    let c = |x: f32, y: f32| {
        let p = g.transform_point(Vec3::new(x, y, 0.0));
        Vec2::new(p.x, p.y)
    };
    Some([c(-hx, -hy), c(hx, -hy), c(hx, hy), c(-hx, hy)])
}

fn inside(p: Vec2, q: &[Vec2; 4]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross != 0.0 {
            if sign != 0.0 && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

pub fn view2d(app: &mut EditorApp, ui: &mut egui::Ui) {
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    if !app.view2d.initialized {
        app.view2d.frame_all(rect.size());
        app.view2d.initialized = true;
    }
    // ---- pan & zoom
    if resp.dragged_by(egui::PointerButton::Middle) || resp.dragged_by(egui::PointerButton::Secondary) {
        app.view2d.offset += resp.drag_delta();
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            if let Some(mp) = resp.hover_pos() {
                let before = app.view2d.to_world(rect, mp);
                app.view2d.zoom = (app.view2d.zoom * 1.0015f32.powf(scroll)).clamp(0.05, 16.0);
                app.view2d.offset = mp - rect.min - before * app.view2d.zoom;
            }
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::viewport_bg());

    // ---- grid (every 32 px, stronger every 128 px) when not too dense
    let v = &app.view2d;
    for (step, alpha) in [(32.0f32, 16u8), (128.0, 34)] {
        if step * v.zoom < 8.0 {
            continue;
        }
        let lo = v.to_world(rect, rect.min);
        let hi = v.to_world(rect, rect.max);
        let mut x = (lo.x / step).floor() * step;
        while x <= hi.x {
            let a = v.to_screen(rect, Vec2::new(x, lo.y));
            painter.line_segment([Pos2::new(a.x, rect.min.y), Pos2::new(a.x, rect.max.y)], Stroke::new(1.0_f32, theme::ca(theme::tokens().grid_line, alpha)));
            x += step;
        }
        let mut y = (lo.y / step).floor() * step;
        while y <= hi.y {
            let a = v.to_screen(rect, Vec2::new(lo.x, y));
            painter.line_segment([Pos2::new(rect.min.x, a.y), Pos2::new(rect.max.x, a.y)], Stroke::new(1.0_f32, theme::ca(theme::tokens().grid_line, alpha)));
            y += step;
        }
    }
    // Axes through the origin and the game window frame.
    let o = v.to_screen(rect, Vec2::ZERO);
    painter.line_segment([Pos2::new(rect.min.x, o.y), Pos2::new(rect.max.x, o.y)], Stroke::new(1.0_f32, theme::axis(0)));
    painter.line_segment([Pos2::new(o.x, rect.min.y), Pos2::new(o.x, rect.max.y)], Stroke::new(1.0_f32, theme::axis(1)));
    let game = Rect::from_min_max(o, v.to_screen(rect, GAME_SIZE));
    painter.rect_stroke(game, 0.0, Stroke::new(1.5_f32, theme::game_frame()), egui::StrokeKind::Outside);
    painter.text(game.left_top() + egui::vec2(4.0, -4.0), egui::Align2::LEFT_BOTTOM, "Game window (1280 × 720)", egui::FontId::proportional(12.0), theme::game_frame());

    // ---- nodes
    let nodes = app.scene.subtree(app.scene.root);
    let mut boxes: Vec<(NodeId, [Vec2; 4])> = Vec::new();
    for &n in &nodes {
        let Some(node) = app.scene.tree.get(n) else { continue };
        if !node.visible_in_tree() {
            continue;
        }
        if let (Some(q), NodeKind::Sprite2D { color, .. }) = (corners(app, n), node.kind) {
            let pts: Vec<Pos2> = q.iter().map(|w| app.view2d.to_screen(rect, *w)).collect();
            let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0) as u8;
            painter.add(egui::Shape::convex_polygon(pts, Color32::from_rgb(c(color.x), c(color.y), c(color.z)), Stroke::NONE));
            boxes.push((n, q));
        } else if n != app.scene.root && matches!(node.kind, NodeKind::Node2D) {
            let p = app.scene.global(n).transform_point(Vec3::ZERO);
            let s = app.view2d.to_screen(rect, Vec2::new(p.x, p.y));
            painter.line_segment([s - egui::vec2(6.0, 0.0), s + egui::vec2(6.0, 0.0)], Stroke::new(1.5_f32, Color32::WHITE));
            painter.line_segment([s - egui::vec2(0.0, 6.0), s + egui::vec2(0.0, 6.0)], Stroke::new(1.5_f32, Color32::WHITE));
        }
    }
    let sel = app.scene.selected.filter(|s| *s != app.scene.root && app.scene.contains(*s));
    if let Some(s) = sel {
        if let Some((_, q)) = boxes.iter().find(|b| b.0 == s) {
            let pts: Vec<Pos2> = q.iter().chain(q.first()).map(|w| app.view2d.to_screen(rect, *w)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(2.0_f32, crate::view3d::select_color())));
        }
    }

    // ---- select & move (left mouse)
    let snapping = app.snap != ui.input(|i| i.modifiers.command);
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if let Some(press) = ui.input(|i| i.pointer.press_origin()) {
            let w = app.view2d.to_world(rect, press);
            let hit = boxes.iter().rev().find(|b| inside(w, &b.1) && !app.locked.contains(&b.0)).map(|b| b.0);
            if let Some(n) = hit {
                app.scene.selected = Some(n);
                let t = app.scene.local(n);
                let key = app.scene.fresh_key();
                app.drag_key_2d = key;
                app.view2d.drag = Some((n, Vec2::new(t.pos.x, t.pos.y), w));
            }
        }
    }
    if let Some((n, start, grab)) = app.view2d.drag {
        if resp.dragged_by(egui::PointerButton::Primary) {
            if let Some(mp) = resp.interact_pointer_pos() {
                let w = app.view2d.to_world(rect, mp);
                // Parent scale/rotation is ignored here: 2D scenes are usually flat.
                let mut p = start + (w - grab);
                if snapping {
                    p = Vec2::new((p.x / SNAP).round() * SNAP, (p.y / SNAP).round() * SNAP);
                }
                let mut t = app.scene.local(n);
                t.pos.x = p.x;
                t.pos.y = p.y;
                let key = app.drag_key_2d;
                app.scene.set_local(n, t, key);
                painter.text(mp + egui::vec2(16.0, 16.0), egui::Align2::LEFT_TOP, format!("Position  {:.0}, {:.0}{}", p.x, p.y, if snapping { "   (snapping)" } else { "" }), egui::FontId::proportional(13.0), Color32::WHITE);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        } else {
            app.view2d.drag = None;
            app.scene.end_change();
        }
    }
    if resp.clicked() {
        if let Some(mp) = resp.interact_pointer_pos() {
            let w = app.view2d.to_world(rect, mp);
            let hit = boxes.iter().rev().find(|b| inside(w, &b.1) && !app.locked.contains(&b.0)).map(|b| b.0);
            app.scene.select_only(hit);
        }
    }
    if resp.double_clicked() {
        app.view2d.frame_all(rect.size());
    }

    let help = "Click: select  ·  Drag: move  ·  Right/Middle-drag: pan  ·  Wheel: zoom  ·  Double-click empty space: fit  ·  Ctrl: snap";
    painter.text(rect.left_bottom() + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, help, egui::FontId::proportional(12.0), Color32::from_rgba_unmultiplied(230, 230, 235, 150));
    if nodes.len() <= 1 {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, format!("Empty scene. Click {} in the Scene panel to add a Sprite2D.", icons::ADD), egui::FontId::proportional(15.0), theme::text_dim());
    }
}
