//! The 3D viewport: the scene rendered by the engine's software rasterizer
//! into a texture, with a grid, selection box and node icons drawn on top.
//!
//! Mouse: left-click selects, right-drag orbits, middle-drag (or
//! Shift + right-drag) pans, the wheel zooms. F focuses the selection.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use rail_math::Vec3;
use rail_scene::{NodeId, NodeKind};
use crate::app::Tool;
use rail_editor_model::gizmo::{gizmo_axes, gizmo_size, hit_handle, ring_points, GizmoDrag, GizmoMode, Handle};
use rail_editor_model::viewport::{node_box, node_focus, pick, OrbitCamera, Projector, SceneView, BOX_EDGES};

pub fn select_color() -> Color32 {
    theme::select()
}

pub struct View3D {
    pub cam: OrbitCamera,
    view: SceneView,
    texture: Option<egui::TextureHandle>,
    /// What the texture shows: (scene revision, camera, size). Re-render
    /// only when one of them changes.
    shown: Option<(u64, OrbitCamera, [usize; 2], u32)>,
    rgba: Vec<u8>,
    drag: Option<GizmoDrag>,
}

impl Default for View3D {
    fn default() -> Self {
        View3D { cam: OrbitCamera::default(), view: SceneView::new(), texture: None, shown: None, rgba: Vec::new(), drag: None }
    }
}

impl View3D {
    /// Point the camera at a node (F / double-click in the tree).
    pub fn focus(&mut self, app_scene: &rail_editor_model::EditScene, n: NodeId) {
        let (c, r) = node_focus(app_scene, n);
        self.cam.focus(c, r);
    }
}

fn to_pos(rect: Rect, p: (f32, f32)) -> Pos2 {
    Pos2::new(rect.min.x + p.0, rect.min.y + p.1)
}

/// Icon shown in the viewport for nodes that have no visible shape.
fn node_marker(kind: &NodeKind) -> Option<&'static str> {
    match kind {
        NodeKind::Camera { .. } => Some(icons::CAMERA),
        NodeKind::Light { .. } => Some(icons::LIGHT),
        NodeKind::AudioSource { .. } => Some(icons::AUDIO),
        _ => None,
    }
}

pub fn view3d(app: &mut EditorApp, ui: &mut egui::Ui) {
    let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let ppp = ui.ctx().pixels_per_point();
    let px = [((rect.width() * ppp).round() as usize).max(4), ((rect.height() * ppp).round() as usize).max(4)];

    // ---- camera controls
    let shift = ui.input(|i| i.modifiers.shift);
    let d = resp.drag_delta();
    if resp.dragged_by(egui::PointerButton::Middle) || (shift && resp.dragged_by(egui::PointerButton::Secondary)) {
        app.view3d.cam.pan(d.x, d.y, rect.height());
    } else if resp.dragged_by(egui::PointerButton::Secondary) {
        app.view3d.cam.orbit(d.x, d.y);
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            app.view3d.cam.zoom(scroll / 60.0);
        }
    }

    // ---- render (only when something changed)
    let bg = theme::tokens().viewport_bg.to_u32();
    let key = (app.scene.revision, app.view3d.cam, px, bg);
    let v = &mut app.view3d;
    if v.shown != Some(key) || v.texture.is_none() {
        let cam = v.cam;
        v.view.background = bg;
        v.view.render(&app.scene, &cam.view(), &cam.proj(px[0] as f32 / px[1] as f32), px[0], px[1]);
        v.rgba.clear();
        v.rgba.reserve(v.view.pixels.len() * 4);
        for p in &v.view.pixels {
            v.rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]);
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([v.view.width, v.view.height], &v.rgba);
        match &mut v.texture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            None => v.texture = Some(ui.ctx().load_texture("viewport_3d", image, egui::TextureOptions::LINEAR)),
        }
        v.shown = Some(key);
    }
    let painter = ui.painter_at(rect);
    if let Some(t) = &app.view3d.texture {
        painter.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    }

    // ---- overlays
    let pr = Projector::new(&app.view3d.cam, rect.width(), rect.height());
    draw_grid(&painter, rect, &pr, &app.view3d.cam);

    let mut markers: Vec<(NodeId, Pos2)> = Vec::new();
    for n in app.scene.subtree(app.scene.root) {
        let Some(kind) = app.scene.kind_of(n) else { continue };
        let Some(icon) = node_marker(&kind) else { continue };
        let p = app.scene.global(n).transform_point(Vec3::ZERO);
        if let Some(sp) = pr.point(p) {
            let pos = to_pos(rect, sp);
            let selected = app.scene.is_selected(n);
            painter.circle_filled(pos, 12.0, theme::overlay_bg());
            painter.circle_stroke(pos, 12.0, Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, if selected { select_color() } else { Color32::from_gray(150) }));
            painter.text(pos, egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(13.0), Color32::WHITE);
            markers.push((n, pos));
        }
        // Direction a light shines / a camera looks.
        if matches!(kind, NodeKind::Camera { .. }) || matches!(kind, NodeKind::Light { range, .. } if range <= 0.0) {
            let g = app.scene.global(n);
            let a = g.transform_point(Vec3::ZERO);
            let b = g.transform_point(Vec3::new(0.0, 0.0, -1.5));
            if let Some((sa, sb)) = pr.segment(a, b) {
                painter.line_segment([to_pos(rect, sa), to_pos(rect, sb)], Stroke::new(1.5_f32, theme::warning()));
            }
        }
    }

    // Selection: orange box around shapes; a small axis cross for the rest.
    if let Some(sel) = app.scene.selected.filter(|s| app.scene.contains(*s) && *s != app.scene.root) {
        if let Some(corners) = node_box(&app.scene, sel) {
            for (i, j) in BOX_EDGES {
                if let Some((a, b)) = pr.segment(corners[i], corners[j]) {
                    painter.line_segment([to_pos(rect, a), to_pos(rect, b)], Stroke::new(2.0_f32, select_color()));
                }
            }
        }
        let g = app.scene.global(sel);
        let o = g.transform_point(Vec3::ZERO);
        for (axis, col) in [(Vec3::X, theme::axis(0)), (Vec3::Y, theme::axis(1)), (Vec3::Z, theme::axis(2))] {
            if let Some((a, b)) = pr.segment(o, g.transform_point(axis * 0.6)) {
                painter.line_segment([to_pos(rect, a), to_pos(rect, b)], Stroke::new(2.0_f32, col));
            }
        }
    }

    // ---- gizmo: hover, drag, draw
    let mode = match app.tool {
        Tool::Select | Tool::Move => GizmoMode::Move,
        Tool::Rotate => GizmoMode::Rotate,
        Tool::Scale => GizmoMode::Scale,
    };
    let selected = app.scene.selected.filter(|s| app.scene.contains(*s) && *s != app.scene.root);
    let local = |p: Pos2| (p.x - rect.min.x, p.y - rect.min.y);
    let snapping = app.snap != ui.input(|i| i.modifiers.command);
    let mut hover: Option<Handle> = None;
    if let Some(sel) = selected {
        if app.view3d.drag.is_none() {
            if let Some(mp) = resp.hover_pos() {
                hover = hit_handle(&app.scene, sel, mode, &app.view3d.cam, &pr, local(mp));
            }
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
            if let Some(h) = hit_handle(&app.scene, sel, mode, &app.view3d.cam, &pr, local(origin)) {
                let (u, v) = local(origin);
                let (o, d) = app.view3d.cam.ray(u, v, rect.width(), rect.height());
                app.view3d.drag = GizmoDrag::start(&mut app.scene, sel, mode, h, &app.view3d.cam, o, d);
            }
        }
    }
    if let Some(drag) = app.view3d.drag {
        if resp.dragged_by(egui::PointerButton::Primary) {
            if let Some(mp) = resp.interact_pointer_pos() {
                let (u, v) = local(mp);
                let (o, d) = app.view3d.cam.ray(u, v, rect.width(), rect.height());
                drag.update(&mut app.scene, o, d, snapping);
                hover = Some(drag.handle);
            }
        } else {
            app.view3d.drag = None;
            app.scene.end_change();
        }
    }
    if let Some(sel) = selected {
        draw_gizmo(&painter, rect, &pr, app, sel, mode, hover);
        if let Some(drag) = app.view3d.drag {
            let t = app.scene.local(sel);
            let label = match drag.mode {
                GizmoMode::Move => format!("Position  {:.2}, {:.2}, {:.2} m", t.pos.x, t.pos.y, t.pos.z),
                GizmoMode::Rotate => {
                    let d = rail_editor_model::euler::to_degrees(rail_editor_model::euler::to_euler(t.rot));
                    format!("Rotation  {:.0}°, {:.0}°, {:.0}°", d.x, d.y, d.z)
                }
                GizmoMode::Scale => format!("Scale  {:.2}, {:.2}, {:.2}", t.scale.x, t.scale.y, t.scale.z),
            };
            let label = if snapping { format!("{label}   (snapping)") } else { label };
            if let Some(mp) = resp.interact_pointer_pos() {
                let pos = mp + egui::vec2(16.0, 16.0);
                let galley = painter.layout_no_wrap(label, egui::FontId::proportional(13.0), Color32::WHITE);
                let bg = Rect::from_min_size(pos, galley.size()).expand(4.0);
                painter.rect_filled(bg, 3.0, theme::overlay_bg());
                painter.galley(pos, galley, Color32::WHITE);
            }
        }
    }
    if hover.is_some() {
        ui.ctx().set_cursor_icon(if app.view3d.drag.is_some() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }

    // ---- selection by click
    if resp.clicked() && hover.is_none() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let marker = markers.iter().filter(|(_, p)| p.distance(pos) <= 14.0).min_by(|a, b| a.1.distance(pos).total_cmp(&b.1.distance(pos))).map(|m| m.0);
            let hit = marker.or_else(|| {
                let (o, d) = app.view3d.cam.ray(pos.x - rect.min.x, pos.y - rect.min.y, rect.width(), rect.height());
                pick(&app.scene, o, d).map(|h| h.0)
            });
            let hit = hit.filter(|h| !app.locked.contains(h));
            if ui.input(|i| i.modifiers.command) {
                if let Some(h) = hit {
                    app.scene.toggle_select(h);
                }
            } else {
                app.scene.select_only(hit);
            }
        }
    }
    if resp.double_clicked() {
        if let Some(sel) = app.scene.selected {
            let scene = &app.scene;
            app.view3d.focus(scene, sel);
        }
    }

    // ---- help text
    let help = "Click: select  ·  Right-drag: orbit  ·  Middle-drag: pan  ·  Wheel: zoom  ·  F: focus  ·  Ctrl: snap";
    painter.text(rect.left_bottom() + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, help, egui::FontId::proportional(12.0), Color32::from_rgba_unmultiplied(230, 230, 235, 150));
    if app.scene.node_count() <= 1 {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Empty scene. Click ➕ in the Scene panel (or press Ctrl+A) to add a node.", egui::FontId::proportional(15.0), theme::text_dim());
    }
}

fn draw_grid(painter: &egui::Painter, rect: Rect, pr: &Projector, cam: &OrbitCamera) {
    // Grid spacing grows when zoomed out so lines never get too dense.
    let step = if cam.distance > 60.0 { 10.0 } else if cam.distance > 25.0 { 2.0 } else { 1.0 };
    let half = 20.0 * step;
    let cx = (cam.target.x / step).round() * step;
    let cz = (cam.target.z / step).round() * step;
    let minor = Stroke::new(1.0_f32, theme::grid(false));
    let major = Stroke::new(1.0_f32, theme::grid(true));
    let mut i = -half;
    while i <= half {
        let (x, z) = (cx + i, cz + i);
        let stroke_x = if (x / (step * 5.0)).fract().abs() < 1e-4 { major } else { minor };
        let stroke_z = if (z / (step * 5.0)).fract().abs() < 1e-4 { major } else { minor };
        if x.abs() > 1e-4 {
            if let Some((a, b)) = pr.segment(Vec3::new(x, 0.0, cz - half), Vec3::new(x, 0.0, cz + half)) {
                painter.line_segment([to_pos(rect, a), to_pos(rect, b)], stroke_x);
            }
        }
        if z.abs() > 1e-4 {
            if let Some((a, b)) = pr.segment(Vec3::new(cx - half, 0.0, z), Vec3::new(cx + half, 0.0, z)) {
                painter.line_segment([to_pos(rect, a), to_pos(rect, b)], stroke_z);
            }
        }
        i += step;
    }
    // The X axis (red) and Z axis (blue) through the origin.
    let far = half + cx.abs().max(cz.abs());
    if let Some((a, b)) = pr.segment(Vec3::new(-far, 0.0, 0.0), Vec3::new(far, 0.0, 0.0)) {
        painter.line_segment([to_pos(rect, a), to_pos(rect, b)], Stroke::new(1.5_f32, theme::axis(0)));
    }
    if let Some((a, b)) = pr.segment(Vec3::new(0.0, 0.0, -far), Vec3::new(0.0, 0.0, far)) {
        painter.line_segment([to_pos(rect, a), to_pos(rect, b)], Stroke::new(1.5_f32, theme::axis(2)));
    }
}

fn axis_colors() -> [Color32; 3] {
    [theme::axis(0), theme::axis(1), theme::axis(2)]
}
fn hot() -> Color32 {
    theme::select()
}

fn draw_gizmo(painter: &egui::Painter, rect: Rect, pr: &Projector, app: &EditorApp, sel: NodeId, mode: GizmoMode, hover: Option<Handle>) {
    let origin = app.scene.global(sel).transform_point(Vec3::ZERO);
    let size = gizmo_size(&app.view3d.cam, origin, pr.h);
    let axes = gizmo_axes(&app.scene, sel, mode);
    let Some(o) = pr.point(origin) else { return };
    let o = to_pos(rect, o);
    match mode {
        GizmoMode::Move | GizmoMode::Scale => {
            for (i, a) in axes.iter().enumerate() {
                let col = if hover == Some(Handle::Axis(i)) { hot() } else { axis_colors()[i] };
                let Some((s, e)) = pr.segment(origin + *a * (size * 0.15), origin + *a * size) else { continue };
                let (s, e) = (to_pos(rect, s), to_pos(rect, e));
                painter.line_segment([s, e], Stroke::new(3.0_f32, col));
                if mode == GizmoMode::Move {
                    // Arrow head.
                    let dir = (e - s).normalized();
                    let side = egui::vec2(-dir.y, dir.x);
                    let tip = e + dir * 12.0;
                    painter.add(egui::Shape::convex_polygon(vec![tip, e + side * 6.0, e - side * 6.0], col, Stroke::NONE));
                } else {
                    painter.rect_filled(Rect::from_center_size(e, egui::vec2(10.0, 10.0)), 1.0, col);
                }
            }
            let col = if hover == Some(Handle::Center) { hot() } else { Color32::from_gray(235) };
            painter.circle_stroke(o, 7.0, Stroke::new(2.0_f32, col));
        }
        GizmoMode::Rotate => {
            for (i, a) in axes.iter().enumerate() {
                let col = if hover == Some(Handle::Ring(i)) { hot() } else { axis_colors()[i] };
                let pts = ring_points(origin, *a, size * 0.9, 64);
                for w in pts.windows(2) {
                    if let Some((s, e)) = pr.segment(w[0], w[1]) {
                        painter.line_segment([to_pos(rect, s), to_pos(rect, e)], Stroke::new(2.5_f32, col));
                    }
                }
            }
            painter.circle_filled(o, 3.0, Color32::from_gray(235));
        }
    }
}
