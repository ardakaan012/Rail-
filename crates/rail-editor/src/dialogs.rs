//! Small dialogs: Save Scene As, Open Scene, "save changes?", Attach Script.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, RichText};
use rail_scene::NodeId;
use rail_editor_model::files::{folders, safe_file_name, scenes};
use rail_editor_model::scripts::{self, ScriptTemplate};
use rail_editor_model::SceneTemplate;
use std::path::PathBuf;

/// What to do once a scene was saved or the user decided about changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Nothing,
    Play,
    NewScene(SceneTemplate),
    OpenScene(PathBuf),
    Quit,
    ProjectList,
}

pub enum Dialog {
    SaveAs { name: String, folder: String, folders: Vec<String>, then: Then },
    OpenScene { search: String, list: Vec<String>, chosen: Option<String> },
    Unsaved { then: Then },
    AttachScript { node: NodeId, path: String, template: ScriptTemplate },
    ProjectSettings { info: rail_editor_model::project::ProjectInfo, scenes: Vec<String> },
}

impl Dialog {
    pub fn save_as(app: &EditorApp, then: Then) -> Dialog {
        let existing = app.scene.rel_path();
        let (folder, name) = match existing {
            Some(r) => match r.rsplit_once('/') {
                Some((d, n)) => (d.to_string(), n.to_string()),
                None => (String::new(), r),
            },
            None => {
                let base = if app.scene.base.join("main.rscn").exists() { rail_editor_model::files::snake(&app.scene.name) } else { "main".to_string() };
                (String::new(), format!("{base}.rscn"))
            }
        };
        Dialog::SaveAs { name, folder, folders: folders(&app.scene.base), then }
    }

    pub fn open_scene(app: &EditorApp) -> Dialog {
        Dialog::OpenScene { search: String::new(), list: scenes(&app.scene.base), chosen: None }
    }

    pub fn attach_script(app: &EditorApp, node: NodeId) -> Dialog {
        let name = app.scene.name_of(node).to_string();
        let is_2d = app.scene.kind_of(node).is_some_and(|k| rail_editor_model::nodes::is_2d(&k));
        Dialog::AttachScript { node, path: scripts::default_path(&name), template: if is_2d { ScriptTemplate::Controller2D } else { ScriptTemplate::Rotate } }
    }
}

fn window(title: String) -> egui::Window<'static> {
    egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).default_width(440.0)
}

pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut dlg) = app.dialog.take() else { return };
    let mut keep = true;
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    match &mut dlg {
        Dialog::SaveAs { name, folder, folders, then } => {
            let mut save = false;
            window(format!("{}  Save Scene As", icons::SAVE)).show(ctx, |ui| {
                egui::Grid::new("save_as").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("Folder").on_hover_text("Where in the project the scene file goes.");
                    egui::ComboBox::from_id_salt("save_folder").selected_text(if folder.is_empty() { "(project folder)".to_string() } else { folder.clone() }).show_ui(ui, |ui| {
                        for f in folders.iter() {
                            ui.selectable_value(folder, f.clone(), if f.is_empty() { "(project folder)".to_string() } else { f.clone() });
                        }
                    });
                    ui.end_row();
                    ui.label("File name").on_hover_text("Scene files end with .rscn");
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(260.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        save = true;
                    }
                    ui.end_row();
                });
                let mut file = safe_file_name(name);
                if !file.to_lowercase().ends_with(".rscn") {
                    file.push_str(".rscn");
                }
                let rel = if folder.is_empty() { file.clone() } else { format!("{folder}/{file}") };
                let exists = app.scene.base.join(&rel).exists() && app.scene.rel_path().as_deref() != Some(rel.as_str());
                ui.label(RichText::new(format!("Saves to: {rel}")).color(theme::text_dim()));
                if exists {
                    ui.label(RichText::new("A file with this name exists and will be replaced.").color(theme::warning()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(format!("{}  Save", icons::SAVE)).min_size(egui::vec2(90.0, 28.0))).on_hover_text("Save the scene (Enter).").clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").on_hover_text("Close without saving (Esc).").clicked() {
                        keep = false;
                    }
                });
                if save {
                    *name = rel;
                }
            });
            if save {
                let rel = name.clone();
                let path = app.scene.base.join(&rel);
                match app.scene.save_as(&path) {
                    Ok(()) => {
                        app.log(format!("Saved {rel}."));
                        app.files_dirty = true;
                        let then = then.clone();
                        app.dialog = None;
                        app.run_then(then);
                        return;
                    }
                    Err(e) => app.log(format!("Could not save: {e}")),
                }
            }
        }
        Dialog::OpenScene { search, list, chosen } => {
            let mut open = None;
            window(format!("{}  Open Scene", icons::OPEN)).show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(search).hint_text(format!("{}  Search scenes", icons::SEARCH)).desired_width(f32::INFINITY));
                let s = search.to_lowercase();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    if list.is_empty() {
                        ui.label(RichText::new("This project has no scene files yet.").color(theme::text_dim()));
                    }
                    for f in list.iter().filter(|f| f.to_lowercase().contains(&s)) {
                        let r = ui.selectable_label(chosen.as_deref() == Some(f.as_str()), format!("{}  {f}", icons::SCENE));
                        if r.clicked() {
                            *chosen = Some(f.clone());
                        }
                        if r.double_clicked() {
                            open = Some(f.clone());
                        }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(chosen.is_some(), egui::Button::new(format!("{}  Open", icons::OPEN)).min_size(egui::vec2(90.0, 28.0))).on_hover_text("Open the chosen scene.").clicked() {
                        open = chosen.clone();
                    }
                    if ui.button("Cancel").on_hover_text("Close (Esc).").clicked() {
                        keep = false;
                    }
                });
            });
            if let Some(f) = open {
                app.dialog = None;
                let p = app.scene.base.join(f);
                app.request(Then::OpenScene(p));
                return;
            }
        }
        Dialog::Unsaved { then } => {
            let mut choice = 0;
            let what = match then {
                Then::Quit => "closing the editor",
                Then::NewScene(_) => "starting a new scene",
                Then::OpenScene(_) => "opening another scene",
                Then::ProjectList => "going back to the project list",
                _ => "continuing",
            };
            window(format!("{}  Unsaved Changes", icons::INFO)).show(ctx, |ui| {
                ui.label(format!("“{}” has unsaved changes. Save them before {what}?", app.scene.title().trim_end_matches(" *")));
                if app.scripts.iter().any(|s| s.dirty()) {
                    ui.label(RichText::new("Some open scripts have unsaved changes too; Save saves them as well.").color(theme::text_dim()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(format!("{}  Save", icons::SAVE)).min_size(egui::vec2(90.0, 28.0))).clicked() {
                        choice = 1;
                    }
                    if ui.button("Don't Save").on_hover_text("Throw the changes away.").clicked() {
                        choice = 2;
                    }
                    if ui.button("Cancel").on_hover_text("Go back to editing.").clicked() {
                        keep = false;
                    }
                });
            });
            let then = then.clone();
            match choice {
                1 => {
                    app.dialog = None;
                    app.save_all_scripts();
                    if app.scene.path.is_some() {
                        match app.scene.save() {
                            Ok(_) => app.run_then(then),
                            Err(e) => app.log(format!("Could not save: {e}")),
                        }
                    } else {
                        app.dialog = Some(Dialog::save_as(app, then));
                    }
                    return;
                }
                2 => {
                    app.dialog = None;
                    app.scene.dirty = false;
                    for s in &mut app.scripts {
                        s.text = s.saved.clone();
                    }
                    app.run_then(then);
                    return;
                }
                _ => {}
            }
        }
        Dialog::AttachScript { node, path, template } => {
            let mut create = false;
            let node_name = app.scene.name_of(*node).to_string();
            window(format!("{}  Attach Script", icons::SCRIPT_BADGE)).show(ctx, |ui| {
                ui.label(format!("A script makes “{node_name}” do things while the game runs."));
                ui.add_space(4.0);
                ui.label(RichText::new("Start from").family(theme::bold()));
                for t in ScriptTemplate::ALL {
                    ui.radio_value(template, t, t.label()).on_hover_text(t.description());
                    if *template == t {
                        ui.label(RichText::new(format!("      {}", t.description())).color(theme::text_dim()));
                    }
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("File").on_hover_text("Where the script file goes, inside the project.");
                    ui.add(egui::TextEdit::singleline(path).desired_width(280.0));
                });
                let exists = app.scene.base.join(path.as_str()).exists();
                if exists {
                    ui.label(RichText::new("This file already exists: it will be attached as it is.").color(theme::warning()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(format!("{}  Create and Attach", icons::ADD)).min_size(egui::vec2(150.0, 28.0))).on_hover_text("Create the script file, attach it and open it in the Script workspace.").clicked() {
                        create = true;
                    }
                    if ui.button("Cancel").on_hover_text("Close without attaching (Esc).").clicked() {
                        keep = false;
                    }
                });
            });
            if create {
                let mut rel = path.trim().replace('\\', "/");
                if !rel.ends_with(".rail") && !rel.ends_with(".rail") {
                    rel.push_str(".rail");
                }
                match scripts::create(&app.scene.base, &rel, *template, &node_name) {
                    Ok(made) => {
                        app.scene.set_script(*node, Some(&rel));
                        app.log(if made { format!("Created {rel} and attached it to “{node_name}”.") } else { format!("Attached {rel} to “{node_name}”.") });
                        app.files_dirty = true;
                        app.dialog = None;
                        app.open_script(&rel);
                        return;
                    }
                    Err(e) => app.log(format!("Could not create the script: {e}")),
                }
            }
        }
        Dialog::ProjectSettings { info, scenes } => {
            let mut save = false;
            window(format!("{}  Project Settings", icons::SETTINGS)).show(ctx, |ui| {
                egui::Grid::new("proj_settings").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Name").on_hover_text("The project's name.");
                    ui.add(egui::TextEdit::singleline(&mut info.name).desired_width(260.0));
                    ui.end_row();
                    ui.label("Main scene").on_hover_text("The scene the game starts with.");
                    egui::ComboBox::from_id_salt("main_scene").selected_text(info.main_scene.clone()).show_ui(ui, |ui| {
                        for sc in scenes.iter() {
                            ui.selectable_value(&mut info.main_scene, sc.clone(), sc);
                        }
                    });
                    ui.end_row();
                    ui.label("Window size").on_hover_text("Size of the game window, in pixels.");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut info.window.0).range(320..=7680).suffix(" px"));
                        ui.label("×");
                        ui.add(egui::DragValue::new(&mut info.window.1).range(200..=4320).suffix(" px"));
                    });
                    ui.end_row();
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Input Map").family(theme::bold())).on_hover_text("Actions your scripts check with Input.is_action_pressed(\"name\"), and the keys that trigger them (up to two each).");
                let keys: Vec<String> = rail_input::Key::ALL.iter().map(|k| k.name()).collect();
                let mut remove = None;
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    egui::Grid::new("input_map").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                        for (i, (action, bound)) in info.input.iter_mut().enumerate() {
                            ui.add(egui::TextEdit::singleline(action).desired_width(130.0)).on_hover_text("Action name, used in scripts.");
                            for slot in 0..2 {
                                let current = bound.get(slot).cloned().unwrap_or_default();
                                egui::ComboBox::from_id_salt(("key", i, slot)).width(90.0).selected_text(if current.is_empty() { "(none)".to_string() } else { current.clone() }).show_ui(ui, |ui| {
                                    if ui.selectable_label(current.is_empty(), "(none)").clicked() && slot < bound.len() {
                                        bound.remove(slot);
                                    }
                                    for k in &keys {
                                        if ui.selectable_label(*k == current, k).clicked() {
                                            if slot < bound.len() {
                                                bound[slot] = k.clone();
                                            } else {
                                                bound.push(k.clone());
                                            }
                                        }
                                    }
                                });
                            }
                            if ui.button(icons::DELETE).on_hover_text("Remove this action.").clicked() {
                                remove = Some(i);
                            }
                            ui.end_row();
                        }
                    });
                });
                if let Some(i) = remove {
                    info.input.remove(i);
                }
                if ui.button(format!("{}  Add Action", icons::ADD)).on_hover_text("Add an input action.").clicked() {
                    info.input.push((format!("action_{}", info.input.len() + 1), Vec::new()));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(format!("{}  Save", icons::SAVE)).min_size(egui::vec2(90.0, 28.0))).clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if save {
                match info.save() {
                    Ok(()) => {
                        app.log("Saved the project settings.");
                        app.project = Some(info.clone());
                        app.files_dirty = true;
                        keep = false;
                    }
                    Err(e) => app.log(format!("Could not save the project settings: {e}")),
                }
            }
        }
    }
    if esc {
        keep = false;
    }
    if keep {
        app.dialog = Some(dlg);
    }
}
