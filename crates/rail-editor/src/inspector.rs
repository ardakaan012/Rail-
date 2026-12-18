//! Inspector (Godot-style): every property of the selected node in
//! collapsible sections (remembered per node type), with tooltips, reset
//! arrows, changed highlights, Copy / Paste / Reset on right-click, a search
//! box, a pin, editing several selected nodes at once, the script's exported
//! variables, and a Node tab with signals and groups. Every edit is live and
//! undoable; one drag or one typed value is one undo step.

use crate::app::EditorApp;
use crate::color_picker::{self, ColorPopup, ColorTarget, Eyedrop};
use crate::props::{self, NumSpec, PropValue, RowAction, Rows};
use crate::{icons, theme};
use eframe::egui::{self, RichText};
use rail_assets::Value;
use rail_editor_model::color::{RecentColors, Rgba};
use rail_editor_model::euler;
use rail_editor_model::nodes::is_2d;
use rail_editor_model::props::{default_kind, Unit};
use rail_editor_model::Primitive;
use rail_math::Vec3;
use rail_render::Shading;
use rail_scene::{NodeId, NodeKind, Transform};
use rail_script::v2::{ScriptInfo, Ty};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Properties,
    Node,
}

/// Inspector state kept between frames.
#[derive(Default)]
pub struct InspectorState {
    pub tab: InspectorTab,
    pub filter: String,
    pub pinned: Option<NodeId>,
    pub clip: Option<PropValue>,
    pub color: Option<ColorPopup>,
    pub eyedrop: Option<Eyedrop>,
    pub recent: RecentColors,
    pub scale_linked: bool,
    /// Picking a node for a NodePath export: (node with the script, variable).
    pub pick_node: Option<(NodeId, String)>,
    pub new_group: String,
    /// Parsed scripts: path -> (file modified time, info).
    scripts: HashMap<String, (Option<std::time::SystemTime>, ScriptInfo)>,
}

impl InspectorState {
    /// Exported variables etc. of a script file (cached until it changes).
    pub fn script_info(&mut self, base: &std::path::Path, rel: &str) -> ScriptInfo {
        let path = base.join(rel);
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if let Some((m, info)) = self.scripts.get(rel) {
            if *m == modified {
                return info.clone();
            }
        }
        let info = std::fs::read_to_string(&path).map(|s| rail_editor_model::scripts::info(&s)).unwrap_or_default();
        self.scripts.insert(rel.to_string(), (modified, info.clone()));
        info
    }
}

fn v3(c: Vec3) -> Rgba {
    Rgba::rgb(c.x, c.y, c.z)
}

fn section(ui: &mut egui::Ui, type_name: &str, id: &str, title: &str, filter: &str, body: impl FnOnce(&mut egui::Ui)) {
    let mut h = egui::CollapsingHeader::new(RichText::new(title).family(theme::bold())).id_salt((type_name, id)).default_open(true);
    if !filter.trim().is_empty() {
        h = h.open(Some(true));
    }
    h.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        body(ui);
    });
}

pub fn inspector(app: &mut EditorApp, ui: &mut egui::Ui) {
    crate::panels::header(ui, icons::INSPECTOR, "Inspector", "Properties of the selected node. Changes apply right away; Ctrl+Z undoes them.");
    if let Some(c) = &mut app.insp.color {
        c.seen = false;
    }
    // Tabs, pin and search.
    ui.horizontal(|ui| {
        ui.selectable_value(&mut app.insp.tab, InspectorTab::Properties, format!("{}  Inspector", icons::INSPECTOR)).on_hover_text("The node's properties.");
        ui.selectable_value(&mut app.insp.tab, InspectorTab::Node, format!("{}  Node", icons::SIGNAL)).on_hover_text("The node's signals and groups.");
        let pinned = app.insp.pinned.is_some();
        let r = ui.add(egui::Button::new(RichText::new(icons::PIN).color(if pinned { theme::accent() } else { theme::text_dim() })).selected(pinned));
        if r.on_hover_text(if pinned { "Pinned: the Inspector keeps showing this node. Click to follow the selection again." } else { "Pin: keep showing this node when you select others." }).clicked() {
            app.insp.pinned = if pinned { None } else { app.scene.selected };
        }
    });
    ui.horizontal(|ui| {
        ui.label(icons::SEARCH);
        ui.add(egui::TextEdit::singleline(&mut app.insp.filter).hint_text("Filter properties").desired_width(ui.available_width() - 30.0)).on_hover_text("Show only properties whose name contains this text.");
        if !app.insp.filter.is_empty() && ui.button(icons::CLEAR).on_hover_text("Clear the filter.").clicked() {
            app.insp.filter.clear();
        }
    });

    if app.insp.pick_node.is_some() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.insp.pick_node = None;
        } else {
            ui.label(RichText::new(format!("{}  Click a node in the Scene panel (Esc cancels).", icons::NODE_PATH)).color(theme::accent()));
        }
    }
    if app.insp.pinned.is_some_and(|p| !app.scene.contains(p)) {
        app.insp.pinned = None;
    }
    let selection = match app.insp.pinned {
        Some(p) => vec![p],
        None => app.scene.selection(),
    };
    match selection.len() {
        0 => crate::panels::hint(ui, "Nothing selected.\n\nSelect a node in the Scene panel, or click an object in the viewport, to see and edit its properties here.\n\nCtrl+click selects several nodes to edit them together."),
        1 => single(app, ui, selection[0]),
        _ => multi(app, ui, &selection),
    }

    // The color picker closes when its property is not shown any more.
    if app.insp.color.as_ref().is_some_and(|c| !c.seen) {
        close_picker(app);
    }
    color_window(app, ui.ctx());
}

// ------------------------------------------------------------------ one node

fn single(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId) {
    let Some(kind) = app.scene.kind_of(id) else { return };
    let type_name = app.scene.type_name(id);
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::scene_dock::node_icon(&kind)).size(18.0));
        let mut name = app.inspector_name.take().filter(|(n, _)| *n == id).map(|(_, s)| s).unwrap_or_else(|| app.scene.name_of(id).to_string());
        let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(ui.available_width() - 4.0)).on_hover_text("Name of the node. Press Enter to apply.");
        if r.lost_focus() && name != app.scene.name_of(id) {
            app.scene.label_next("Rename");
            if let Some(n) = app.scene.rename(id, &name) {
                app.log(format!("Renamed to “{n}”."));
            }
        } else if r.has_focus() {
            app.inspector_name = Some((id, name));
        }
    });
    ui.label(RichText::new(format!("Type: {type_name}")).color(theme::text_dim())).on_hover_text("The kind of node. It decides which properties appear below.");
    ui.separator();

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match app.insp.tab {
        InspectorTab::Properties => {
            if !matches!(kind, NodeKind::Node) {
                transform_section(app, ui, &[id], &kind, &type_name);
            }
            kind_section(app, ui, id, kind, &type_name);
            visibility_section(app, ui, &[id], &type_name);
            script_section(app, ui, id, &type_name);
        }
        InspectorTab::Node => node_tab(app, ui, id, &kind),
    });
}

fn multi(app: &mut EditorApp, ui: &mut egui::Ui, ids: &[NodeId]) {
    ui.label(RichText::new(format!("{} nodes selected", ids.len())).family(theme::bold()));
    let names: Vec<String> = ids.iter().map(|n| app.scene.name_of(*n).to_string()).collect();
    ui.label(RichText::new(names.join(", ")).color(theme::text_dim())).on_hover_text("Changes below apply to all of them. Ctrl+click a node to add or remove it.");
    ui.separator();
    let kinds: Vec<NodeKind> = ids.iter().filter_map(|n| app.scene.kind_of(*n)).collect();
    let first = kinds[0];
    let all_2d = kinds.iter().all(is_2d);
    let all_3d = kinds.iter().all(|k| !is_2d(k) && !matches!(k, NodeKind::Node));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if all_2d || all_3d {
            transform_section(app, ui, ids, &first, "multi");
        }
        if kinds.iter().all(|k| matches!(k, NodeKind::MeshInstance { .. })) {
            let filter = app.insp.filter.clone();
            section(ui, "multi", "material", "Material", &filter, |ui| {
                let NodeKind::MeshInstance { tint, .. } = first else { return };
                color_row(app, ui, ColorTarget::Node(ids[0]), "Color", "The color of all selected shapes.", v3(tint), v3(Vec3::splat(0.85)), false, ids);
            });
        }
        visibility_section(app, ui, ids, "multi");
    });
}

// ------------------------------------------------------------------ sections

fn transform_section(app: &mut EditorApp, ui: &mut egui::Ui, ids: &[NodeId], kind: &NodeKind, type_name: &str) {
    let id = ids[0];
    let t = app.scene.local(id);
    let filter = app.insp.filter.clone();
    // (component index, new value, undo key) per edited field.
    let mut edit: Option<(&'static str, Vec<f32>, u64)> = None;
    let mut reset: Vec<&'static str> = Vec::new();
    let two = is_2d(kind);
    let mut linked = app.insp.scale_linked;
    let clip = &mut app.insp.clip;
    let mut rows = Rows { filter: &filter, clip };
    let mut paste: Option<(&'static str, PropValue)> = None;
    section(ui, type_name, "transform", "Transform", &filter, |ui| {
        let deg = euler::to_degrees(euler::to_euler(t.rot));
        let clean = |x: f32| if x.abs() < 1e-4 { 0.0 } else { x };
        if two {
            let mut pos = vec![t.pos.x, t.pos.y];
            let a = rows.row(ui, "Position", "Where the node is, in pixels, relative to its parent. x grows to the right, y downwards.", Some(PropValue::Vec2([pos[0], pos[1]])), pos != [0.0, 0.0], |ui| {
                if let Some(k) = props::vec_fields(ui, &mut pos, props::PIXELS, None) {
                    edit = Some(("pos", pos.clone(), k.value()));
                }
            });
            act(a, "pos", &mut reset, &mut paste);
            let mut r = clean(deg.z) as f64;
            let a = rows.row(ui, "Rotation", "Turn, in degrees.", Some(PropValue::Num(r)), r != 0.0, |ui| {
                let resp = props::num_field(ui, &mut r, props::DEGREES, 90.0);
                if resp.changed() {
                    edit = Some(("rot2d", vec![r as f32], resp.id.value()));
                }
            });
            act(a, "rot", &mut reset, &mut paste);
            let mut sc = vec![t.scale.x, t.scale.y];
            let a = rows.row(ui, "Scale", "Size multiplier (1 = normal).", Some(PropValue::Vec2([sc[0], sc[1]])), sc != [1.0, 1.0], |ui| {
                if let Some(k) = props::vec_fields(ui, &mut sc, props::FACTOR, None) {
                    edit = Some(("scale", sc.clone(), k.value()));
                }
            });
            act(a, "scale", &mut reset, &mut paste);
        } else {
            let mut pos = vec![t.pos.x, t.pos.y, t.pos.z];
            let a = rows.row(ui, "Position", "Where the node is, in meters, relative to its parent.", Some(PropValue::Vec3([pos[0], pos[1], pos[2]])), t.pos != Vec3::ZERO, |ui| {
                if let Some(k) = props::vec_fields(ui, &mut pos, props::METERS, None) {
                    edit = Some(("pos", pos.clone(), k.value()));
                }
            });
            act(a, "pos", &mut reset, &mut paste);
            // Keep typed angles stable while dragging (no jumps between equivalent angles).
            let shown = match app.rotation_edit {
                Some((n, r, d)) if n == id && r == t.rot => d,
                _ => Vec3::new(clean(deg.x), clean(deg.y), clean(deg.z)),
            };
            let mut rot = vec![shown.x, shown.y, shown.z];
            let a = rows.row(ui, "Rotation", "Turn around the X, Y and Z axes, in degrees.", Some(PropValue::Vec3([rot[0], rot[1], rot[2]])), shown != Vec3::ZERO, |ui| {
                if let Some(k) = props::vec_fields(ui, &mut rot, props::DEGREES, None) {
                    edit = Some(("rot", rot.clone(), k.value()));
                }
            });
            act(a, "rot", &mut reset, &mut paste);
            let mut sc = vec![t.scale.x, t.scale.y, t.scale.z];
            let a = rows.row(ui, "Scale", "Size multiplier on each axis (1 = normal). The chain button keeps the proportions.", Some(PropValue::Vec3([sc[0], sc[1], sc[2]])), t.scale != Vec3::ONE, |ui| {
                if let Some(k) = props::vec_fields(ui, &mut sc, props::FACTOR, Some(&mut linked)) {
                    edit = Some(("scale", sc.clone(), k.value()));
                }
            });
            act(a, "scale", &mut reset, &mut paste);
        }
        if filter.trim().is_empty() && ui.button(format!("{}  Reset Transform", icons::RESET)).on_hover_text("Position 0, rotation 0, scale 1.").clicked() {
            reset = vec!["pos", "rot", "scale"];
        }
    });
    app.insp.scale_linked = linked;

    // Apply to every selected node (one undo step).
    if let Some((what, vals, key)) = edit {
        app.scene.label_next(match what {
            "pos" => "Move",
            "scale" => "Scale",
            _ => "Rotate",
        });
        for n in ids {
            let mut t = app.scene.local(*n);
            match what {
                "pos" if two => t.pos = Vec3::new(vals[0], vals[1], t.pos.z),
                "pos" => t.pos = Vec3::new(vals[0], vals[1], vals[2]),
                "scale" if two => t.scale = Vec3::new(vals[0], vals[1], t.scale.z),
                "scale" => t.scale = Vec3::new(vals[0], vals[1], vals[2]),
                "rot2d" => t.rot = euler::from_euler(Vec3::new(0.0, 0.0, vals[0].to_radians())),
                _ => {
                    let deg = Vec3::new(vals[0], vals[1], vals[2]);
                    t.rot = euler::from_euler(euler::to_radians(deg));
                    if *n == id {
                        app.rotation_edit = Some((id, t.rot, deg));
                    }
                }
            }
            app.scene.set_local(*n, t, key);
        }
    }
    if let Some((what, v)) = paste {
        let key = app.scene.fresh_key();
        app.scene.label_next("Paste");
        for n in ids {
            let mut t = app.scene.local(*n);
            match (what, &v) {
                ("pos", PropValue::Vec3(a)) => t.pos = Vec3::new(a[0], a[1], a[2]),
                ("pos", PropValue::Vec2(a)) => t.pos = Vec3::new(a[0], a[1], t.pos.z),
                ("rot", PropValue::Vec3(a)) => t.rot = euler::from_euler(euler::to_radians(Vec3::new(a[0], a[1], a[2]))),
                ("rot", PropValue::Num(a)) => t.rot = euler::from_euler(Vec3::new(0.0, 0.0, (*a as f32).to_radians())),
                ("scale", PropValue::Vec3(a)) => t.scale = Vec3::new(a[0], a[1], a[2]),
                ("scale", PropValue::Vec2(a)) => t.scale = Vec3::new(a[0], a[1], t.scale.z),
                _ => {}
            }
            app.scene.set_local(*n, t, key);
        }
        app.scene.end_change();
    }
    if !reset.is_empty() {
        let key = app.scene.fresh_key();
        app.scene.label_next("Reset Transform");
        for n in ids {
            let mut t = app.scene.local(*n);
            for r in &reset {
                match *r {
                    "pos" => t.pos = Vec3::ZERO,
                    "rot" => t.rot = rail_math::Quat::IDENTITY,
                    _ => t.scale = Vec3::ONE,
                }
            }
            app.scene.set_local(*n, Transform { ..t }, key);
        }
        app.scene.end_change();
    }
}

fn act(a: RowAction, what: &'static str, reset: &mut Vec<&'static str>, paste: &mut Option<(&'static str, PropValue)>) {
    match a {
        RowAction::Reset => reset.push(what),
        RowAction::Paste(v) => *paste = Some((what, v)),
        RowAction::None => {}
    }
}

/// One color property: swatch (opens the picker) and the preset row.
#[allow(clippy::too_many_arguments)]
fn color_row(app: &mut EditorApp, ui: &mut egui::Ui, target: ColorTarget, label: &str, tip: &str, value: Rgba, default: Rgba, has_alpha: bool, apply_to: &[NodeId]) {
    const PRESETS: [(&str, [f32; 3]); 10] = [
        ("White", [0.92, 0.92, 0.92]),
        ("Grey", [0.5, 0.5, 0.52]),
        ("Black", [0.08, 0.08, 0.09]),
        ("Red", [0.9, 0.18, 0.16]),
        ("Orange", [0.95, 0.52, 0.12]),
        ("Yellow", [0.95, 0.85, 0.2]),
        ("Green", [0.25, 0.75, 0.3]),
        ("Blue", [0.2, 0.45, 0.95]),
        ("Purple", [0.6, 0.3, 0.85]),
        ("Pink", [0.95, 0.5, 0.75]),
    ];
    let filter = app.insp.filter.clone();
    let open_here = app.insp.color.as_ref().is_some_and(|c| c.target == target);
    if open_here {
        if let Some(c) = &mut app.insp.color {
            c.seen = true;
        }
    }
    let mut new: Option<(Rgba, bool)> = None;
    let mut open_at = None;
    let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
    let a = rows.row(ui, label, tip, Some(PropValue::Color(value)), !value.same_as(default), |ui| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let r = color_picker::swatch(ui, value, egui::vec2(44.0, 20.0), open_here);
                if r.on_hover_text(if open_here { "The color picker is open." } else { "Click to open the color picker." }).clicked() {
                    open_at = Some(r_rect_left(ui));
                }
                ui.label(RichText::new(value.to_hex()).monospace().color(theme::text_dim()));
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                for (name, rgb) in PRESETS {
                    let c = Rgba::rgb(rgb[0], rgb[1], rgb[2]);
                    if color_picker::swatch(ui, c, egui::vec2(14.0, 14.0), c.same_as(value)).on_hover_text(name).clicked() {
                        new = Some((c, true));
                    }
                }
            });
        });
    });
    match a {
        RowAction::Reset => new = Some((default, true)),
        RowAction::Paste(PropValue::Color(c)) => new = Some((c, true)),
        _ => {}
    }
    if let Some(anchor) = open_at {
        if open_here {
            close_picker(app);
        } else {
            close_picker(app);
            app.insp.color = Some(ColorPopup::new(target.clone(), value, has_alpha, anchor));
        }
    }
    if let Some((c, one_shot)) = new {
        let key = app.scene.fresh_key();
        apply_color(app, &target, c, key, apply_to);
        if one_shot {
            app.scene.end_change();
            app.insp.recent.push(c);
            if let Some(p) = &mut app.insp.color {
                p.set(c);
            }
        }
    }
}

fn r_rect_left(ui: &egui::Ui) -> egui::Pos2 {
    // The picker opens to the left of the Inspector panel.
    egui::pos2(ui.max_rect().left() - 8.0, ui.min_rect().top())
}

/// Set a color property (on one node, or on all of `apply_to`).
fn apply_color(app: &mut EditorApp, target: &ColorTarget, c: Rgba, key: u64, apply_to: &[NodeId]) {
    app.scene.label_next("Change Color");
    match target {
        ColorTarget::Node(first) => {
            let ids: Vec<NodeId> = if apply_to.is_empty() { vec![*first] } else { apply_to.to_vec() };
            for id in ids {
                let rgb = Vec3::new(c.r, c.g, c.b);
                let kind = match app.scene.kind_of(id) {
                    Some(NodeKind::MeshInstance { mesh, shading, .. }) => NodeKind::MeshInstance { mesh, tint: rgb, shading },
                    Some(NodeKind::Sprite2D { texture, size, .. }) => NodeKind::Sprite2D { texture, size, color: rgb },
                    Some(NodeKind::Light { intensity, range, .. }) => NodeKind::Light { color: rgb, intensity, range },
                    _ => continue,
                };
                app.scene.set_kind(id, kind, key);
            }
        }
        ColorTarget::Export(id, name) => {
            let v = Value::Tuple(Some("Color".into()), vec![Value::Num(c.r as f64), Value::Num(c.g as f64), Value::Num(c.b as f64), Value::Num(c.a as f64)]);
            app.scene.set_export(*id, name, Some(v), key);
        }
    }
}

fn close_picker(app: &mut EditorApp) {
    if let Some(p) = app.insp.color.take() {
        if !p.color().same_as(p.start) {
            app.insp.recent.push(p.color());
        }
        app.scene.end_change();
    }
    app.insp.eyedrop = None;
}

/// Draw the picker window (if open) and apply its changes.
fn color_window(app: &mut EditorApp, ctx: &egui::Context) {
    if app.insp.color.is_none() {
        return;
    }
    let picked = color_picker::eyedropper(ctx, &mut app.insp.eyedrop);
    let recent = app.insp.recent.clone();
    let palette = app.project.as_mut().map(|p| &mut p.palette);
    let Some(st) = app.insp.color.as_mut() else { return };
    if let Some(c) = picked {
        st.set(c);
    }
    let mut out = color_picker::picker(ctx, st, &recent, palette, &mut app.insp.eyedrop);
    if let Some(c) = picked {
        out.color = Some(c);
        out.finished = true;
    }
    let target = st.target.clone();
    if let Some(c) = out.color {
        // While a drag goes on, the same key merges the changes into one step.
        let key = egui::Id::new(("color_drag", format!("{target:?}"))).value();
        apply_color(app, &target, c, key, &[]);
    }
    if out.finished {
        app.scene.end_change();
        if let Some(p) = &app.insp.color {
            app.insp.recent.push(p.color());
        }
    }
    if out.palette_changed {
        if let Some(p) = &app.project {
            match p.save() {
                Ok(()) => app.log(format!("Saved the project palette ({} colors).", p.palette.swatches.len())),
                Err(e) => app.log(format!("ERROR: could not save the palette: {e}")),
            }
        }
    }
    if out.close {
        close_picker(app);
    }
}

fn kind_section(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, kind: NodeKind, type_name: &str) {
    let filter = app.insp.filter.clone();
    let defaults = default_kind(&kind);
    let mut new_kind = kind;
    let mut k: Option<u64> = None;
    let mut primitive: Option<(Primitive, u64)> = None;
    match &mut new_kind {
        NodeKind::MeshInstance { tint, shading, .. } => {
            let current = app.scene.primitive_of(id);
            let mesh_name = app.scene.mesh_name(id).unwrap_or_default();
            let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
            section(ui, type_name, "mesh", "Mesh", &filter, |ui| {
                let a = rows.row(ui, "Shape", "Which built-in shape this node shows.", None, current != Some(Primitive::Box), |ui| {
                    let text = current.map(|p| p.label().to_string()).unwrap_or_else(|| format!("{mesh_name} (from file)"));
                    egui::ComboBox::from_id_salt("shape").selected_text(text).show_ui(ui, |ui| {
                        for p in Primitive::ALL {
                            let r = ui.selectable_label(current == Some(p), p.label());
                            if r.clicked() {
                                primitive = Some((p, r.id.value()));
                            }
                        }
                    });
                });
                if a == RowAction::Reset {
                    primitive = Some((Primitive::Box, 1));
                }
            });
            let (tint_v, default_tint, shading_default) = match defaults {
                NodeKind::MeshInstance { tint: dt, shading: ds, .. } => (*tint, dt, ds),
                _ => (*tint, *tint, Shading::Flat),
            };
            section(ui, type_name, "material", "Material", &filter, |ui| {
                color_row(app, ui, ColorTarget::Node(id), "Color", "The color of the shape. Click the swatch for the color picker.", v3(tint_v), v3(default_tint), false, &[]);
                let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
                let a = rows.row(ui, "Shading", "Flat: faceted. Smooth: soft edges. Unlit: no lighting, just the color.", None, *shading != shading_default, |ui| {
                    let name = |s: Shading| match s {
                        Shading::Flat => "Flat",
                        Shading::Vertex => "Smooth",
                        Shading::Unlit => "Unlit",
                    };
                    egui::ComboBox::from_id_salt("shading").selected_text(name(*shading)).show_ui(ui, |ui| {
                        for s in [Shading::Flat, Shading::Vertex, Shading::Unlit] {
                            let r = ui.selectable_value(shading, s, name(s));
                            if r.clicked() {
                                k = Some(r.id.value());
                            }
                        }
                    });
                });
                if a == RowAction::Reset {
                    *shading = shading_default;
                    k = Some(app.scene.fresh_key());
                }
            });
        }
        NodeKind::Camera { fov, near, far, current } => {
            let NodeKind::Camera { fov: dfov, near: dnear, far: dfar, .. } = defaults else { return };
            let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
            section(ui, type_name, "camera", "Camera", &filter, |ui| {
                let mut deg = fov.to_degrees() as f64;
                let a = rows.row(ui, "Field of View", "How wide the camera sees, in degrees (bigger = wider).", Some(PropValue::Num(deg)), (*fov - dfov).abs() > 1e-4, |ui| {
                    let r = props::slider(ui, &mut deg, NumSpec::new(Unit::Degrees, 0.5).range(10.0, 150.0).decimals(1), 0.0);
                    if r.changed() {
                        *fov = (deg as f32).to_radians();
                        k = Some(r.id.value());
                    }
                });
                num_reset(a, fov, dfov, &mut k, |v| (v as f32).to_radians());
                let mut v = *near as f64;
                let a = rows.row(ui, "Near", "Things closer than this are not drawn (meters).", Some(PropValue::Num(v)), *near != dnear, |ui| {
                    let r = props::num_field(ui, &mut v, NumSpec::new(Unit::Meters, 0.01).range(0.001, 10.0), 90.0);
                    if r.changed() {
                        *near = v as f32;
                        k = Some(r.id.value());
                    }
                });
                num_reset(a, near, dnear, &mut k, |v| v as f32);
                let mut v = *far as f64;
                let a = rows.row(ui, "Far", "Things farther than this are not drawn (meters).", Some(PropValue::Num(v)), *far != dfar, |ui| {
                    let r = props::num_field(ui, &mut v, NumSpec::new(Unit::Meters, 1.0).range(1.0, 100000.0), 90.0);
                    if r.changed() {
                        *far = v as f32;
                        k = Some(r.id.value());
                    }
                });
                num_reset(a, far, dfar, &mut k, |v| v as f32);
                rows.row(ui, "Current", "The game is seen through the current camera. Only one camera can be current.", Some(PropValue::Bool(*current)), false, |ui| {
                    let r = ui.checkbox(current, "");
                    if r.changed() {
                        k = Some(r.id.value());
                    }
                });
            });
        }
        NodeKind::Light { color, intensity, range } => {
            let omni = *range > 0.0;
            let (dcolor, dint, drange) = match defaults {
                NodeKind::Light { color, intensity, range } => (color, intensity, range),
                _ => (Vec3::ONE, 1.0, 5.0),
            };
            let color_v = *color;
            section(ui, type_name, "light", "Light", &filter, |ui| {
                color_row(app, ui, ColorTarget::Node(id), "Color", "The color of the light.", v3(color_v), v3(dcolor), false, &[]);
                let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
                let mut v = *intensity as f64;
                let a = rows.row(ui, "Energy", "How strong the light is.", Some(PropValue::Num(v)), *intensity != dint, |ui| {
                    let r = props::slider(ui, &mut v, NumSpec::new(Unit::None, 0.01).range(0.0, 4.0).decimals(2), 0.0);
                    if r.changed() {
                        *intensity = v as f32;
                        k = Some(r.id.value());
                    }
                });
                num_reset(a, intensity, dint, &mut k, |v| v as f32);
                if omni {
                    let mut v = *range as f64;
                    let a = rows.row(ui, "Range", "How far the light reaches, in meters.", Some(PropValue::Num(v)), *range != drange, |ui| {
                        let r = props::num_field(ui, &mut v, NumSpec::new(Unit::Meters, 0.1).range(0.1, 1000.0), 90.0);
                        if r.changed() {
                            *range = v as f32;
                            k = Some(r.id.value());
                        }
                    });
                    num_reset(a, range, drange, &mut k, |v| v as f32);
                }
            });
        }
        NodeKind::Area { half, mask } => {
            let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
            section(ui, type_name, "area", "Area", &filter, |ui| {
                let size = *half * 2.0;
                let mut s = vec![size.x, size.y, size.z];
                let a = rows.row(ui, "Size", "Width, height and depth of the box, in meters.", Some(PropValue::Vec3([s[0], s[1], s[2]])), size != Vec3::splat(2.0), |ui| {
                    if let Some(x) = props::vec_fields(ui, &mut s, props::METERS, None) {
                        *half = Vec3::new(s[0].max(0.01), s[1].max(0.01), s[2].max(0.01)) * 0.5;
                        k = Some(x.value());
                    }
                });
                if a == RowAction::Reset {
                    *half = Vec3::ONE;
                    k = Some(1);
                }
                let a = rows.row(ui, "Layers", "Which layers this area watches (1 to 32). Click a number to turn it on or off.", Some(PropValue::Num(*mask as f64)), *mask != u32::MAX, |ui| {
                    if let Some(x) = props::layer_grid(ui, mask) {
                        k = Some(x.value());
                    }
                });
                if a == RowAction::Reset {
                    *mask = u32::MAX;
                    k = Some(2);
                }
                ui.label(RichText::new(format!("On: {}", rail_editor_model::props::layers_text(*mask))).color(theme::text_dim()));
            });
        }
        NodeKind::Sprite2D { size, color, .. } => {
            let (dsize, dcolor) = match defaults {
                NodeKind::Sprite2D { size, color, .. } => (size, color),
                _ => (*size, *color),
            };
            let color_v = *color;
            section(ui, type_name, "sprite", "Sprite", &filter, |ui| {
                let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
                let mut s = vec![size.x, size.y];
                let a = rows.row(ui, "Size", "Width and height in pixels.", Some(PropValue::Vec2([s[0], s[1]])), *size != dsize, |ui| {
                    if let Some(x) = props::vec_fields(ui, &mut s, props::PIXELS, None) {
                        size.x = s[0].max(1.0);
                        size.y = s[1].max(1.0);
                        k = Some(x.value());
                    }
                });
                if a == RowAction::Reset {
                    *size = dsize;
                    k = Some(1);
                }
                color_row(app, ui, ColorTarget::Node(id), "Color", "The color of the sprite.", v3(color_v), v3(dcolor), false, &[]);
            });
        }
        NodeKind::AudioSource { sound, volume } => {
            let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
            section(ui, type_name, "audio", "Audio", &filter, |ui| {
                let mut s = *sound as f64;
                rows.row(ui, "Sound", "Number of the sound to play.", Some(PropValue::Num(s)), false, |ui| {
                    let r = props::num_field(ui, &mut s, NumSpec::new(Unit::None, 0.2).range(0.0, u16::MAX as f64).decimals(0), 90.0);
                    if r.changed() {
                        *sound = s as u16;
                        k = Some(r.id.value());
                    }
                });
                let mut v = *volume as f64;
                let a = rows.row(ui, "Volume", "Loudness in percent (100 = normal).", Some(PropValue::Num(v)), (*volume - 1.0).abs() > 1e-4, |ui| {
                    let mut pct = v * 100.0;
                    let r = props::slider(ui, &mut pct, NumSpec::new(Unit::Percent, 1.0).range(0.0, 200.0).decimals(0), 1.0);
                    if r.changed() {
                        v = pct / 100.0;
                        *volume = v as f32;
                        k = Some(r.id.value());
                    }
                });
                num_reset(a, volume, 1.0, &mut k, |v| v as f32);
            });
        }
        NodeKind::StaticBody { .. } | NodeKind::RigidBody { .. } | NodeKind::CharacterBody { .. } | NodeKind::Custom(_) => {
            section(ui, type_name, "game", "Game", &filter, |ui| {
                ui.label(RichText::new("This node is set up by the game's own code.").color(theme::text_dim()));
            });
        }
        NodeKind::Node | NodeKind::Node3D | NodeKind::Node2D => {}
    }
    if let Some((p, key)) = primitive {
        app.scene.label_next("Change Shape");
        if let Err(e) = app.scene.set_primitive(id, p, key) {
            app.log(format!("Could not change the shape: {e}"));
        }
        app.scene.end_change();
    } else if let Some(key) = k {
        app.scene.label_next("Edit Property");
        // Small keys (1, 2) mark one-shot resets: each is its own step.
        if key < 16 {
            let fresh = app.scene.fresh_key();
            app.scene.set_kind(id, new_kind, fresh);
            app.scene.end_change();
        } else {
            app.scene.set_kind(id, new_kind, key);
        }
    }
}

fn num_reset(a: RowAction, field: &mut f32, default: f32, k: &mut Option<u64>, from_num: impl Fn(f64) -> f32) {
    match a {
        RowAction::Reset => {
            *field = default;
            *k = Some(3);
        }
        RowAction::Paste(PropValue::Num(v)) => {
            *field = from_num(v);
            *k = Some(4);
        }
        _ => {}
    }
}

fn visibility_section(app: &mut EditorApp, ui: &mut egui::Ui, ids: &[NodeId], type_name: &str) {
    let filter = app.insp.filter.clone();
    let mut set: Option<(bool, u64)> = None;
    let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
    let mut v = app.scene.tree.get(ids[0]).map(|n| n.visible).unwrap_or(true);
    section(ui, type_name, "visibility", "Visibility", &filter, |ui| {
        let a = rows.row(ui, "Visible", "Hide or show this node and its children.", Some(PropValue::Bool(v)), !v, |ui| {
            let r = ui.checkbox(&mut v, "");
            if r.changed() {
                set = Some((v, r.id.value()));
            }
        });
        match a {
            RowAction::Reset => set = Some((true, 5)),
            RowAction::Paste(PropValue::Bool(b)) => set = Some((b, 6)),
            _ => {}
        }
    });
    if let Some((v, _)) = set {
        let key = app.scene.fresh_key();
        app.scene.label_next(if v { "Show" } else { "Hide" });
        for n in ids {
            app.scene.set_visible(*n, v, key);
        }
        app.scene.end_change();
    }
}

// ------------------------------------------------------------------ script

fn script_section(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, type_name: &str) {
    let script = app.scene.script_of(id);
    let other_data = app.scene.data(id).filter(|d| d.name() != Some("Script")).map(rail_assets::to_ron);
    let filter = app.insp.filter.clone();
    section(ui, type_name, "script", "Script", &filter, |ui| {
        match &script {
            Some(s) => {
                ui.horizontal(|ui| {
                    let r = ui.label(format!("{}  {s}", icons::SCRIPT_BADGE)).on_hover_text("The script file that runs on this node when the game plays. Drop another .rail file here to replace it.");
                    if let Some(path) = r.dnd_release_payload::<String>() {
                        if path.ends_with(".rail") {
                            app.scene.set_script(id, Some(&path));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let file = !s.starts_with("plugin:");
                    if ui.add_enabled(file, egui::Button::new(format!("{}  Edit Script", icons::RENAME))).on_hover_text("Open the script in the Script workspace.").clicked() {
                        app.open_script(s);
                    }
                    if ui.button(format!("{}  Detach", icons::DELETE)).on_hover_text("Remove the script from this node (the file stays).").clicked() {
                        app.scene.set_script(id, None);
                        app.log("Script detached.");
                    }
                });
                if !s.starts_with("plugin:") {
                    exports(app, ui, id, s);
                }
            }
            None => {
                ui.label(RichText::new("No script. A script makes the node do things while the game runs.").color(theme::text_dim()));
                let r = ui.add(egui::Button::new(format!("{}  Attach Script…", icons::ADD)).min_size(egui::vec2(150.0, 26.0))).on_hover_text("Create a script for this node from a template, or drop a .rail file from the FileSystem here.");
                if let Some(path) = r.dnd_release_payload::<String>() {
                    if path.ends_with(".rail") {
                        app.scene.set_script(id, Some(&path));
                    }
                } else if r.clicked() {
                    app.dialog = Some(crate::dialogs::Dialog::attach_script(app, id));
                }
            }
        }
        if let Some(d) = &other_data {
            ui.add_space(4.0);
            ui.label(RichText::new("Game data").color(theme::text_dim())).on_hover_text("Extra data the game's code reads from this node.");
            let mut text = d.clone();
            ui.add(egui::TextEdit::multiline(&mut text).font(egui::TextStyle::Monospace).desired_rows(3).interactive(false));
        }
    });
}

fn num_of(v: &Value) -> Option<f64> {
    v.as_f32().map(|x| x as f64)
}

fn floats(v: &Value, n: usize) -> Option<Vec<f32>> {
    match v {
        Value::Tuple(_, items) if items.len() >= n => items.iter().take(n).map(|x| x.as_f32()).collect(),
        _ => None,
    }
}

/// The script's `@export` variables as properties.
fn exports(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, script: &str) {
    let info = app.insp.script_info(&app.scene.base, script);
    if info.exports.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.label(RichText::new("Exported variables").family(theme::bold())).on_hover_text("Variables the script marks with @export. Values you change here are saved in the scene.");
    let saved = app.scene.exports_of(id);
    let filter = app.insp.filter.clone();
    for ex in &info.exports {
        let current = saved.iter().find(|(n, _)| *n == ex.name).map(|(_, v)| v.clone()).unwrap_or_else(|| ex.default.clone());
        let changed = saved.iter().any(|(n, v)| *n == ex.name && *v != ex.default);
        let label = pretty(&ex.name);
        let tip = format!("@export var {}: {}. Script default: {}.", ex.name, ex.ty.name(), rail_assets::to_ron(&ex.default));
        let mut set: Option<(Option<Value>, u64, bool)> = None;
        if ex.ty == Ty::Color {
            let c = floats(&current, 3).map(|f| Rgba::new(f[0], f[1], f[2], f.get(3).copied().unwrap_or(1.0))).unwrap_or(Rgba::rgb(1.0, 1.0, 1.0));
            let d = floats(&ex.default, 3).map(|f| Rgba::new(f[0], f[1], f[2], f.get(3).copied().unwrap_or(1.0))).unwrap_or(Rgba::rgb(1.0, 1.0, 1.0));
            color_row(app, ui, ColorTarget::Export(id, ex.name.clone()), &label, &tip, c, d, true, &[]);
            continue;
        }
        let mut rows = Rows { filter: &filter, clip: &mut app.insp.clip };
        let pick_active = app.insp.pick_node.as_ref().is_some_and(|(n, v)| *n == id && *v == ex.name);
        let mut start_pick = false;
        let mut dropped_node: Option<NodeId> = None;
        let files: Vec<String> = app.files.iter().filter(|f| !f.is_dir()).map(|f| f.rel.clone()).collect();
        let value_for_copy = match ex.ty {
            Ty::Int | Ty::Float => num_of(&current).map(PropValue::Num),
            Ty::Bool => match current {
                Value::Bool(b) => Some(PropValue::Bool(b)),
                _ => None,
            },
            Ty::Vec2 => floats(&current, 2).map(|f| PropValue::Vec2([f[0], f[1]])),
            Ty::Vec3 => floats(&current, 3).map(|f| PropValue::Vec3([f[0], f[1], f[2]])),
            _ => current.as_str().map(|s| PropValue::Text(s.to_string())),
        };
        let a = rows.row(ui, &label, &tip, value_for_copy, changed, |ui| match ex.ty {
            Ty::Int | Ty::Float => {
                let mut v = num_of(&current).unwrap_or(0.0);
                let dec = if ex.ty == Ty::Int { 0 } else { 3 };
                let r = match ex.range {
                    Some((lo, hi, step)) => props::slider(ui, &mut v, NumSpec::new(Unit::None, 0.1).range(lo, hi).decimals(dec), step),
                    None => props::num_field(ui, &mut v, NumSpec::new(Unit::None, if ex.ty == Ty::Int { 0.2 } else { 0.05 }).decimals(dec), 110.0),
                };
                if r.changed() {
                    let v = if ex.ty == Ty::Int { v.round() } else { v };
                    set = Some((Some(Value::Num(v)), r.id.value(), false));
                }
            }
            Ty::Bool => {
                let mut b = matches!(current, Value::Bool(true));
                if ui.checkbox(&mut b, "").changed() {
                    set = Some((Some(Value::Bool(b)), 0, true));
                }
            }
            Ty::Vec2 | Ty::Vec3 => {
                let n = if ex.ty == Ty::Vec2 { 2 } else { 3 };
                let mut f = floats(&current, n).unwrap_or(vec![0.0; n]);
                if let Some(k) = props::vec_fields(ui, &mut f, NumSpec::new(Unit::None, 0.05), None) {
                    set = Some((Some(Value::Tuple(None, f.iter().map(|x| Value::Num(*x as f64)).collect())), k.value(), false));
                }
            }
            Ty::NodePath | Ty::Node => {
                let text = current.as_str().unwrap_or("").to_string();
                let r = ui.add(egui::Button::new(format!("{}  {}", icons::NODE_PATH, if text.is_empty() { "Pick a node…".to_string() } else { text.clone() })).selected(pick_active));
                if let Some(n) = r.dnd_release_payload::<NodeId>() {
                    dropped_node = Some(*n);
                }
                if r.on_hover_text("Click, then click a node in the Scene panel (or drag a node here). Esc cancels.").clicked() {
                    start_pick = true;
                }
            }
            _ => {
                let mut text = current.as_str().unwrap_or("").to_string();
                let multi = text.contains('\n') || ex.name.ends_with("_text");
                let r = if multi {
                    ui.add(egui::TextEdit::multiline(&mut text).desired_rows(3).desired_width(ui.available_width() - 30.0))
                } else {
                    ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 30.0))
                };
                if let Some(path) = r.dnd_release_payload::<String>() {
                    set = Some((Some(Value::str(&format!("res://{path}"))), 0, true));
                } else if r.changed() {
                    set = Some((Some(Value::str(&text)), r.id.value(), false));
                }
                ui.menu_button(icons::FOLDER, |ui| {
                    ui.label(RichText::new("Pick a project file").color(theme::text_dim()));
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for f in &files {
                            if ui.button(f).clicked() {
                                set = Some((Some(Value::str(&format!("res://{f}"))), 0, true));
                                ui.close_menu();
                            }
                        }
                    });
                })
                .response
                .on_hover_text("Pick a file from the project (or drag one here from the FileSystem).");
            }
        });
        match a {
            RowAction::Reset => set = Some((None, 0, true)),
            RowAction::Paste(v) => {
                let val = match v {
                    PropValue::Num(x) => Value::Num(x),
                    PropValue::Bool(b) => Value::Bool(b),
                    PropValue::Vec2(f) => Value::Tuple(None, f.iter().map(|x| Value::Num(*x as f64)).collect()),
                    PropValue::Vec3(f) => Value::Tuple(None, f.iter().map(|x| Value::Num(*x as f64)).collect()),
                    PropValue::Text(t) => Value::str(&t),
                    PropValue::Color(_) => continue,
                };
                set = Some((Some(val), 0, true));
            }
            RowAction::None => {}
        }
        if let Some(n) = dropped_node {
            set = Some((Some(Value::str(&node_path(&app.scene, id, n))), 0, true));
        }
        if start_pick {
            app.insp.pick_node = if pick_active { None } else { Some((id, ex.name.clone())) };
        }
        if let Some((v, key, one_shot)) = set {
            let key = if key == 0 { app.scene.fresh_key() } else { key };
            app.scene.label_next(format!("Set {}", ex.name));
            app.scene.set_export(id, &ex.name, v, key);
            if one_shot {
                app.scene.end_change();
            }
        }
    }
}

/// "jump_height" -> "Jump Height" (like Godot).
pub fn pretty(name: &str) -> String {
    name.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Path from node `from` to node `to`, like `../Wall` or `Child/Sub`.
pub fn node_path(scene: &rail_editor_model::EditScene, from: NodeId, to: NodeId) -> String {
    let chain = |mut n: NodeId| {
        let mut v = vec![n];
        while let Some(p) = scene.parent_of(n) {
            v.push(p);
            n = p;
        }
        v.reverse();
        v
    };
    let (a, b) = (chain(from), chain(to));
    let common = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = std::iter::repeat_n("..".to_string(), a.len() - common).collect();
    parts.extend(b[common..].iter().map(|n| scene.name_of(*n).to_string()));
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

// ------------------------------------------------------------------ Node tab

fn node_tab(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, kind: &NodeKind) {
    let filter = app.insp.filter.clone();
    section(ui, "node_tab", "signals", &format!("{}  Signals", icons::SIGNAL), &filter, |ui| {
        let mut list: Vec<(String, String)> = Vec::new();
        if matches!(kind, NodeKind::Area { .. }) {
            list.push(("body_entered".into(), "body: Node".into()));
            list.push(("body_exited".into(), "body: Node".into()));
        }
        if let Some(s) = app.scene.script_of(id).filter(|s| !s.starts_with("plugin:")) {
            let info = app.insp.script_info(&app.scene.base, &s);
            for (name, params) in info.signals {
                list.push((name, params.iter().map(|(n, t)| format!("{n}: {}", t.name())).collect::<Vec<_>>().join(", ")));
            }
        }
        if list.is_empty() {
            ui.label(RichText::new("This node has no signals. Declare one in its script: signal hit(damage: int)").color(theme::text_dim()));
        }
        let me = app.scene.name_of(id).to_string();
        for (name, params) in list {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}  {name}({params})", icons::SIGNAL)).monospace());
                let code = format!("get_node(\"{}\").connect(\"{name}\", self, \"_on_{}_{name}\")", "PATH_TO_".to_string() + &me, me.to_lowercase());
                if ui.small_button(format!("{}  Copy connect code", icons::COPY)).on_hover_text(format!("Copies this line for the script that should react:\n{code}")).clicked() {
                    ui.ctx().copy_text(code);
                    app.log(format!("Copied the connect code for signal “{name}”."));
                }
            });
        }
    });
    section(ui, "node_tab", "groups", &format!("{}  Groups", icons::GROUP), &filter, |ui| {
        let groups = app.scene.groups_of(id);
        let mut remove = None;
        if groups.is_empty() {
            ui.label(RichText::new("Not in any group. Scripts find nodes by group with get_tree_group(\"name\").").color(theme::text_dim()));
        }
        ui.horizontal_wrapped(|ui| {
            for (i, g) in groups.iter().enumerate() {
                if ui.button(format!("{g}  {}", icons::CLEAR)).on_hover_text("Click to remove the node from this group.").clicked() {
                    remove = Some(i);
                }
            }
        });
        let mut add = None;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut app.insp.new_group).hint_text("Group name").desired_width(140.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button(format!("{}  Add", icons::ADD)).on_hover_text("Put the node in this group.").clicked() || enter) && !app.insp.new_group.trim().is_empty() {
                add = Some(app.insp.new_group.trim().to_string());
            }
        });
        if let Some(i) = remove {
            let mut g = groups.clone();
            g.remove(i);
            let key = app.scene.fresh_key();
            app.scene.label_next("Remove from Group");
            app.scene.set_groups(id, &g, key);
            app.scene.end_change();
        }
        if let Some(name) = add {
            let mut g = groups.clone();
            g.push(name);
            let key = app.scene.fresh_key();
            app.scene.label_next("Add to Group");
            app.scene.set_groups(id, &g, key);
            app.scene.end_change();
            app.insp.new_group.clear();
        }
    });
}
