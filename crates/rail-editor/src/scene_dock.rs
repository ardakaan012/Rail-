//! Scene dock: the node tree (select, rename, drag to re-parent, right-click
//! menu) and the "Add Child Node" dialog.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, RichText, Sense};
use rail_editor_model::nodes::{Category, NodeTypeInfo};
use rail_editor_model::{NewNode, Primitive, ADD_NODE_TYPES};
use rail_scene::{NodeId, NodeKind};

/// Icon for a node in the tree and the Inspector.
pub fn node_icon(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Node => icons::NODE,
        NodeKind::Node3D => icons::NODE_3D,
        NodeKind::Node2D => icons::NODE_2D,
        NodeKind::MeshInstance { .. } => icons::MESH,
        NodeKind::Camera { .. } => icons::CAMERA,
        NodeKind::Light { .. } => icons::LIGHT,
        NodeKind::StaticBody { .. } | NodeKind::RigidBody { .. } | NodeKind::CharacterBody { .. } => icons::BODY,
        NodeKind::Area { .. } => icons::AREA,
        NodeKind::Sprite2D { .. } => icons::SPRITE,
        NodeKind::AudioSource { .. } => icons::AUDIO,
        NodeKind::Custom(_) => icons::CUSTOM,
    }
}

fn new_node_icon(n: NewNode) -> &'static str {
    node_icon(&rail_editor_model::nodes::initial_kind(n))
}

/// State of the "Add Child Node" dialog.
pub struct AddDialog {
    pub parent: NodeId,
    pub search: String,
    pub choice: NewNode,
    pub focus_search: bool,
    /// The scene is 2D: list 2D node types first.
    pub is_2d: bool,
}

pub fn scene_dock(app: &mut EditorApp, ui: &mut egui::Ui) {
    crate::panels::header(ui, icons::SCENE, "Scene", "The nodes that make up the open scene, as a tree. Right-click a node for more actions.");
    ui.horizontal(|ui| {
        let add = ui.add(egui::Button::new(RichText::new(icons::ADD).size(15.0)).min_size(egui::vec2(28.0, 24.0)));
        if add.on_hover_text("Add Child Node (Ctrl+A): add a new node under the selected node.").clicked() {
            app.open_add_dialog();
        }
        ui.add(egui::TextEdit::singleline(&mut app.node_filter).hint_text(format!("{}  Filter nodes", icons::SEARCH)).desired_width(f32::INFINITY));
    });
    ui.add_space(2.0);

    let filter = app.node_filter.trim().to_lowercase();
    let mut actions: Vec<TreeAction> = Vec::new();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let root = app.scene.root;
        if filter.is_empty() {
            draw_row(app, ui, root, 0, &mut actions);
        } else {
            let matches: Vec<NodeId> = app.scene.subtree(root).into_iter().filter(|n| app.scene.name_of(*n).to_lowercase().contains(&filter)).collect();
            if matches.is_empty() {
                ui.label(RichText::new("No node matches the filter.").color(theme::text_dim()));
            }
            for n in matches {
                draw_single(app, ui, n, 0, &mut actions);
            }
        }
        // Empty space below the tree: drop here to move a node under the root,
        // click here to clear the selection.
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_height().max(40.0)), Sense::click());
        if let Some(dragged) = resp.dnd_release_payload::<NodeId>() {
            actions.push(TreeAction::Reparent(*dragged, root));
        }
        if resp.dnd_hover_payload::<NodeId>().is_some() {
            ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(1.0_f32, theme::accent()), egui::StrokeKind::Inside);
        }
        if resp.clicked() {
            app.scene.select_only(None);
        }
    });
    for a in actions {
        app.apply_tree_action(a);
    }
}

pub enum TreeAction {
    Select(NodeId),
    Reparent(NodeId, NodeId),
    StartRename(NodeId),
    Rename(NodeId, String),
    CancelRename,
    AddChild(NodeId),
    Duplicate(NodeId),
    Delete(NodeId),
    Toggle(NodeId),
}

fn draw_row(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, depth: usize, actions: &mut Vec<TreeAction>) {
    draw_single(app, ui, id, depth, actions);
    if app.collapsed.contains(&id) {
        return;
    }
    for c in app.scene.children(id) {
        draw_row(app, ui, c, depth + 1, actions);
    }
}

fn draw_single(app: &mut EditorApp, ui: &mut egui::Ui, id: NodeId, depth: usize, actions: &mut Vec<TreeAction>) {
    let Some(kind) = app.scene.kind_of(id) else { return };
    let has_children = !app.scene.children(id).is_empty();
    let selected = app.scene.is_selected(id);
    let is_root = id == app.scene.root;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(depth as f32 * 16.0);
        if has_children {
            let arrow = if app.collapsed.contains(&id) { "⏵" } else { "⏷" };
            if ui.add(egui::Label::new(RichText::new(arrow).color(theme::text_dim())).sense(Sense::click())).on_hover_text("Show or hide the children").clicked() {
                actions.push(TreeAction::Toggle(id));
            }
        } else {
            ui.add_space(14.0);
        }

        // Inline rename.
        if let Some((rid, text)) = &mut app.renaming {
            if *rid == id {
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width() - 8.0));
                if !app.rename_focused {
                    r.request_focus();
                    app.rename_focused = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    actions.push(TreeAction::CancelRename);
                } else if r.lost_focus() {
                    actions.push(TreeAction::Rename(id, text.clone()));
                }
                return;
            }
        }

        let type_name = app.scene.type_name(id);
        let script = app.scene.script_of(id);
        let label = format!("{}  {}", node_icon(&kind), app.scene.name_of(id));
        let resp = ui.selectable_label(selected, label).interact(Sense::click_and_drag());
        let mut tip = format!("{} ({type_name})", app.scene.name_of(id));
        if let Some(s) = &script {
            tip.push_str(&format!("\nScript: {s}"));
        }
        tip.push_str("\n\nClick to select. Double-click to rename. Drag onto another node to move it there. Right-click for more.");
        let resp = resp.on_hover_text(tip);
        if script.is_some() {
            ui.label(RichText::new(icons::SCRIPT_BADGE).color(theme::text_dim())).on_hover_text("This node has a script.");
        }
        if !is_root {
            let vis = app.scene.tree.get(id).is_some_and(|n| n.visible);
            let eye = ui.add(egui::Button::new(RichText::new(if vis { icons::EYE } else { icons::EYE_OFF }).color(if vis { theme::text_dim() } else { theme::warning() })).frame(false));
            if eye.on_hover_text(if vis { "Visible. Click to hide this node and its children." } else { "Hidden. Click to show it again." }).clicked() {
                let k = app.scene.fresh_key();
                app.scene.label_next(if vis { "Hide" } else { "Show" });
                app.scene.set_visible(id, !vis, k);
                app.scene.end_change();
            }
        }
        if !is_root {
            let locked = app.locked.contains(&id);
            let lock = ui.add(egui::Button::new(RichText::new(if locked { icons::LOCK } else { icons::UNLOCK }).color(if locked { theme::accent() } else { theme::text_dim() })).frame(false));
            if lock.on_hover_text(if locked { "Locked: it cannot be clicked in the viewport. Click to unlock." } else { "Lock: stop this node from being clicked in the viewport." }).clicked() {
                if locked {
                    app.locked.remove(&id);
                } else {
                    app.locked.insert(id);
                }
            }
        }
        if resp.clicked() {
            if let Some((owner, var)) = app.insp.pick_node.take() {
                let path = crate::inspector::node_path(&app.scene, owner, id);
                let k = app.scene.fresh_key();
                app.scene.label_next(format!("Set {var}"));
                app.scene.set_export(owner, &var, Some(rail_assets::Value::str(&path)), k);
                app.scene.end_change();
                app.log(format!("{var} = \"{path}\""));
            } else if ui.input(|i| i.modifiers.command) {
                app.scene.toggle_select(id);
            } else {
                actions.push(TreeAction::Select(id));
            }
        }
        if resp.double_clicked() {
            actions.push(TreeAction::StartRename(id));
        }
        if !is_root && resp.drag_started() {
            resp.dnd_set_drag_payload(id);
        }
        if let Some(dragged) = resp.dnd_hover_payload::<NodeId>() {
            if *dragged != id {
                let ok = app.scene.can_reparent(*dragged, id);
                let col = if ok { theme::accent() } else { theme::error() };
                ui.painter().rect_stroke(resp.rect, 2.0, egui::Stroke::new(1.5_f32, col), egui::StrokeKind::Inside);
            }
        }
        if let Some(dragged) = resp.dnd_release_payload::<NodeId>() {
            actions.push(TreeAction::Reparent(*dragged, id));
        }
        resp.context_menu(|ui| {
            actions.push(TreeAction::Select(id));
            if ui.button(format!("{}   Add Child Node…", icons::ADD)).on_hover_text("Add a new node under this one (Ctrl+A).").clicked() {
                actions.push(TreeAction::AddChild(id));
                ui.close_menu();
            }
            if ui.button(format!("{}   Rename", icons::RENAME)).on_hover_text("Change this node's name (F2).").clicked() {
                actions.push(TreeAction::StartRename(id));
                ui.close_menu();
            }
            if ui.add_enabled(!is_root, egui::Button::new(format!("{}   Duplicate", icons::DUPLICATE)).shortcut_text("Ctrl+D")).on_hover_text("Make a copy of this node and its children.").on_disabled_hover_text("The scene root cannot be duplicated.").clicked() {
                actions.push(TreeAction::Duplicate(id));
                ui.close_menu();
            }
            ui.separator();
            if ui.add_enabled(!is_root, egui::Button::new(format!("{}   Delete", icons::DELETE)).shortcut_text("Delete")).on_hover_text("Delete this node and its children.").on_disabled_hover_text("The scene root cannot be deleted.").clicked() {
                actions.push(TreeAction::Delete(id));
                ui.close_menu();
            }
        });
    });
}

// ------------------------------------------------------------------ add dialog

fn matches(info: &NodeTypeInfo, search: &str) -> bool {
    search.is_empty() || info.type_name.to_lowercase().contains(search) || info.description.to_lowercase().contains(search) || (matches!(info.node, NewNode::MeshInstance3D(_)) && Primitive::ALL.iter().any(|p| p.label().to_lowercase().contains(search)))
}

pub fn add_dialog(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut dlg) = app.add_dialog.take() else { return };
    let mut open = true;
    let mut cancel = false;
    let mut create = false;
    let parent_name = app.scene.name_of(dlg.parent).to_string();
    egui::Window::new(format!("{}  Add Child Node", icons::ADD))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([420.0, 520.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("The new node goes under “{parent_name}”.")).color(theme::text_dim()));
            let s = ui.add(egui::TextEdit::singleline(&mut dlg.search).hint_text(format!("{}  Search node types", icons::SEARCH)).desired_width(f32::INFINITY));
            if dlg.focus_search {
                s.request_focus();
                dlg.focus_search = false;
            }
            let search = dlg.search.trim().to_lowercase();
            // Typing a search selects the first match, so Enter adds it.
            if s.changed() && !search.is_empty() {
                let first = ADD_NODE_TYPES.iter().filter(|t| matches(t, &search)).min_by_key(|t| match (t.category, dlg.is_2d) {
                    (Category::TwoD, true) | (Category::ThreeD, false) => 0,
                    (Category::Other, _) => 2,
                    _ => 1,
                });
                if let Some(t) = first {
                    dlg.choice = match t.node {
                        NewNode::MeshInstance3D(_) => Primitive::ALL.iter().find(|p| p.label().to_lowercase().contains(&search)).map(|p| NewNode::MeshInstance3D(*p)).unwrap_or(t.node),
                        n => n,
                    };
                }
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                let order = if dlg.is_2d { [(Category::TwoD, "2D"), (Category::ThreeD, "3D"), (Category::Other, "Other")] } else { [(Category::ThreeD, "3D"), (Category::TwoD, "2D"), (Category::Other, "Other")] };
                for (cat, title) in order {
                    let items: Vec<&NodeTypeInfo> = ADD_NODE_TYPES.iter().filter(|t| t.category == cat && matches(t, &search)).collect();
                    if items.is_empty() {
                        continue;
                    }
                    ui.label(RichText::new(title).family(theme::bold()).color(theme::text_dim()));
                    for t in items {
                        let is_mesh = matches!(t.node, NewNode::MeshInstance3D(_));
                        let sel = if is_mesh { matches!(dlg.choice, NewNode::MeshInstance3D(_)) } else { dlg.choice == t.node };
                        let r = ui.selectable_label(sel, format!("{}  {}", new_node_icon(t.node), t.type_name)).on_hover_text(t.description);
                        if r.clicked() {
                            dlg.choice = if is_mesh && sel { dlg.choice } else { t.node };
                        }
                        if r.double_clicked() {
                            dlg.choice = t.node;
                            create = true;
                        }
                        if is_mesh {
                            // Mesh choices right under MeshInstance3D.
                            for p in Primitive::ALL {
                                ui.horizontal(|ui| {
                                    ui.add_space(26.0);
                                    let r = ui.selectable_label(dlg.choice == NewNode::MeshInstance3D(p), format!("{}  {}", icons::MESH, p.label())).on_hover_text(format!("A MeshInstance3D showing a {}.", p.label().to_lowercase()));
                                    if r.clicked() {
                                        dlg.choice = NewNode::MeshInstance3D(p);
                                    }
                                    if r.double_clicked() {
                                        dlg.choice = NewNode::MeshInstance3D(p);
                                        create = true;
                                    }
                                });
                            }
                        }
                    }
                    ui.add_space(4.0);
                }
            });
            ui.separator();
            let info = ADD_NODE_TYPES.iter().find(|t| match (t.node, dlg.choice) {
                (NewNode::MeshInstance3D(_), NewNode::MeshInstance3D(_)) => true,
                (a, b) => a == b,
            });
            if let Some(info) = info {
                let what = match dlg.choice {
                    NewNode::MeshInstance3D(p) => format!("{} ({})", info.type_name, p.label()),
                    _ => info.type_name.to_string(),
                };
                ui.label(RichText::new(what).family(theme::bold()));
                ui.label(RichText::new(info.description).color(theme::text_dim()));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(format!("{}  Create", icons::ADD)).min_size(egui::vec2(100.0, 28.0))).on_hover_text("Add the chosen node (Enter).").clicked() {
                    create = true;
                }
                if ui.button("Cancel").on_hover_text("Close without adding anything (Esc).").clicked() {
                    cancel = true;
                }
            });
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                create = true;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
        });
    if create {
        app.scene.label_next(format!("Add {}", rail_editor_model::nodes::default_name(dlg.choice)));
        match app.scene.add_node(dlg.parent, dlg.choice) {
            Ok(id) => {
                let msg = format!("Added {} “{}”.", app.scene.type_name(id), app.scene.name_of(id));
                app.log(msg);
                app.collapsed.remove(&dlg.parent);
            }
            Err(e) => app.log(format!("Could not add the node: {e}")),
        }
        return;
    }
    if open && !cancel {
        app.add_dialog = Some(dlg);
    }
}
