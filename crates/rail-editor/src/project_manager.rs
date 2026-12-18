//! Project Manager: the first window. New Project, Import, Open, Recent.

use crate::{icons, theme};
use eframe::egui::{self, RichText};
use rail_editor_model::project::{self, ProjectInfo};
use rail_editor_model::SceneTemplate;
use std::path::{Path, PathBuf};

/// The user's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Where new projects go by default.
pub fn default_parent() -> PathBuf {
    let docs = home().join("Documents");
    let base = if docs.is_dir() { docs } else { home() };
    base.join("Rail Projects")
}

/// A simple folder browser (no native dialog needed).
pub struct FolderBrowser {
    pub path: PathBuf,
    typed: String,
    subdirs: Vec<(String, bool)>,
}

impl FolderBrowser {
    pub fn new(start: &Path) -> FolderBrowser {
        let mut b = FolderBrowser { path: PathBuf::new(), typed: String::new(), subdirs: Vec::new() };
        let mut p = start.to_path_buf();
        while !p.is_dir() {
            match p.parent() {
                Some(q) => p = q.to_path_buf(),
                None => {
                    p = home();
                    break;
                }
            }
        }
        b.go(&p);
        b
    }

    fn go(&mut self, p: &Path) {
        self.path = p.to_path_buf();
        self.typed = p.display().to_string();
        self.subdirs = std::fs::read_dir(p)
            .map(|rd| {
                let mut v: Vec<(String, bool)> = rd
                    .flatten()
                    .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.starts_with('.') && !n.starts_with('$'))
                    .map(|n| {
                        let is_proj = project::is_project(&p.join(&n));
                        (n, is_proj)
                    })
                    .collect();
                v.sort_by_key(|a| a.0.to_lowercase());
                v
            })
            .unwrap_or_default();
    }

    /// Draw the browser. Returns a folder the user double-clicked.
    pub fn ui(&mut self, ui: &mut egui::Ui, height: f32) -> Option<PathBuf> {
        let mut go: Option<PathBuf> = None;
        let mut picked = None;
        ui.horizontal(|ui| {
            if ui.button(icons::BACK).on_hover_text("Up one folder.").clicked() {
                if let Some(p) = self.path.parent() {
                    go = Some(p.to_path_buf());
                }
            }
            for (label, p) in [("Home", home()), ("Desktop", home().join("Desktop")), ("Documents", home().join("Documents"))] {
                if p.is_dir() && ui.button(label).on_hover_text(p.display().to_string()).clicked() {
                    go = Some(p);
                }
            }
        });
        let r = ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(f32::INFINITY)).on_hover_text("Type a folder path and press Enter.");
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && Path::new(&self.typed).is_dir() {
            go = Some(PathBuf::from(&self.typed));
        }
        egui::Frame::default().fill(theme::field()).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                if self.subdirs.is_empty() {
                    ui.label(RichText::new("No folders here.").color(theme::text_dim()));
                }
                for (name, is_proj) in &self.subdirs {
                    let label = if *is_proj { format!("{}  {name}   (Rail project)", icons::SETTINGS) } else { format!("{}  {name}", icons::FOLDER) };
                    let r = ui.selectable_label(false, label).on_hover_text(if *is_proj { "A Rail project. Double-click to choose it." } else { "Click to open this folder." });
                    if r.double_clicked() && *is_proj {
                        picked = Some(self.path.join(name));
                    } else if r.clicked() {
                        go = Some(self.path.join(name));
                    }
                }
            });
        });
        if let Some(p) = go {
            self.go(&p);
        }
        picked
    }
}

pub enum Mode {
    List,
    New { name: String, parent: String, template: SceneTemplate, browser: Option<FolderBrowser> },
    Import { browser: FolderBrowser },
}

pub struct ProjectManager {
    pub recent: Vec<PathBuf>,
    pub mode: Mode,
    pub error: Option<String>,
}

/// What the Project Manager wants the app to do.
pub enum PmAction {
    Open(ProjectInfo),
    Quit,
}

impl ProjectManager {
    pub fn new(recent: Vec<PathBuf>) -> ProjectManager {
        ProjectManager { recent, mode: Mode::List, error: None }
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<PmAction> {
        let mut action = None;
        egui::TopBottomPanel::top("pm_top").frame(egui::Frame::side_top_panel(&ctx.style()).fill(theme::header())).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Rail Project Manager").family(theme::bold()).size(20.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(format!("{}  Quit", icons::QUIT)).on_hover_text("Close the editor.").clicked() {
                        action = Some(PmAction::Quit);
                    }
                });
            });
        });
        egui::SidePanel::left("pm_buttons").resizable(false).exact_width(220.0).show(ctx, |ui| {
            ui.add_space(8.0);
            let big = |ui: &mut egui::Ui, icon: &str, text: &str, tip: &str| ui.add_sized([200.0, 40.0], egui::Button::new(RichText::new(format!("{icon}   {text}")).size(16.0))).on_hover_text(tip).clicked();
            if big(ui, icons::ADD, "New Project", "Make a new, empty 2D or 3D project.") {
                self.mode = Mode::New { name: "My Game".into(), parent: default_parent().display().to_string(), template: SceneTemplate::ThreeD, browser: None };
                self.error = None;
            }
            ui.add_space(6.0);
            if big(ui, icons::OPEN, "Import / Open…", "Open a project folder that is not in the list (or turn a folder with scenes into a project).") {
                self.mode = Mode::Import { browser: FolderBrowser::new(&home()) };
                self.error = None;
            }
            ui.add_space(6.0);
            if matches!(self.mode, Mode::New { .. } | Mode::Import { .. }) && big(ui, icons::BACK, "Back to List", "Show the list of projects.") {
                self.mode = Mode::List;
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(e) = &self.error {
                ui.label(RichText::new(format!("✖  {e}")).color(theme::error()));
                ui.add_space(4.0);
            }
            match &mut self.mode {
                Mode::List => {
                    ui.label(RichText::new("Recent Projects").family(theme::bold()).size(17.0));
                    ui.separator();
                    if self.recent.is_empty() {
                        ui.add_space(20.0);
                        ui.label(RichText::new("No projects yet.\n\nClick “New Project” on the left to make your first one.").color(theme::text_dim()).size(16.0));
                    }
                    let mut remove = None;
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (i, dir) in self.recent.iter().enumerate() {
                            let info = ProjectInfo::load(dir);
                            egui::Frame::default().fill(theme::panel()).inner_margin(egui::Margin::same(8)).corner_radius(4.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        match &info {
                                            Ok(p) => ui.label(RichText::new(format!("{}  {}", icons::SETTINGS, p.name)).family(theme::bold()).size(16.0)),
                                            Err(_) => ui.label(RichText::new(format!("{}  (missing)", icons::SETTINGS)).color(theme::text_dim())),
                                        };
                                        ui.label(RichText::new(dir.display().to_string()).color(theme::text_dim()));
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button(icons::CLEAR).on_hover_text("Remove from this list (the files stay).").clicked() {
                                            remove = Some(i);
                                        }
                                        if let Ok(p) = &info {
                                            if ui.add(egui::Button::new(format!("{}  Open", icons::OPEN)).min_size(egui::vec2(90.0, 30.0))).on_hover_text("Open this project in the editor.").clicked() {
                                                action = Some(PmAction::Open(p.clone()));
                                            }
                                        }
                                    });
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                    if let Some(i) = remove {
                        self.recent.remove(i);
                    }
                }
                Mode::New { name, parent, template, browser } => {
                    ui.label(RichText::new("New Project").family(theme::bold()).size(17.0));
                    ui.separator();
                    egui::Grid::new("new_proj").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                        ui.label("Project name");
                        ui.add(egui::TextEdit::singleline(name).desired_width(320.0));
                        ui.end_row();
                        ui.label("Folder");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(parent).desired_width(320.0)).on_hover_text("The project gets its own folder inside this one.");
                            if ui.button(format!("{}  Browse…", icons::FOLDER)).on_hover_text("Pick the folder.").clicked() {
                                *browser = Some(FolderBrowser::new(Path::new(parent.as_str())));
                            }
                        });
                        ui.end_row();
                        ui.label("Template");
                        ui.vertical(|ui| {
                            ui.radio_value(template, SceneTemplate::ThreeD, RichText::new(format!("{}  3D", icons::TAB_3D)).family(theme::bold()).color(theme::text())).on_hover_text("A 3D game: shapes, cameras and lights in 3D space.");
                            ui.label(RichText::new("      3D space with a camera you can orbit. Add cubes, lights and a Camera3D.").color(theme::text_dim()));
                            ui.radio_value(template, SceneTemplate::TwoD, RichText::new(format!("{}  2D", icons::TAB_2D)).family(theme::bold()).color(theme::text())).on_hover_text("A 2D game: sprites on a flat canvas.");
                            ui.label(RichText::new("      A flat 1280×720 canvas in pixels. Add Sprite2D nodes.").color(theme::text_dim()));
                        });
                        ui.end_row();
                    });
                    let target = Path::new(parent.as_str()).join(project::folder_name(name));
                    ui.label(RichText::new(format!("Creates: {}", target.display())).color(theme::text_dim()));
                    ui.add_space(8.0);
                    if ui.add(egui::Button::new(RichText::new(format!("{}  Create and Edit", icons::ADD)).size(16.0)).min_size(egui::vec2(180.0, 36.0))).on_hover_text("Create the project folder with a starter scene and open it.").clicked() {
                        match project::create(Path::new(parent.as_str()), name, *template) {
                            Ok(p) => action = Some(PmAction::Open(p)),
                            Err(e) => self.error = Some(e),
                        }
                    }
                    let mut chosen: Option<String> = None;
                    if let Some(b) = browser.as_mut() {
                        ui.add_space(10.0);
                        ui.label(RichText::new("Choose a folder").family(theme::bold()));
                        let _ = b.ui(ui, 220.0);
                        if ui.button(format!("{}  Use This Folder", icons::FOLDER)).on_hover_text(b.path.display().to_string()).clicked() {
                            chosen = Some(b.path.display().to_string());
                        }
                    }
                    if let Some(c) = chosen {
                        *parent = c;
                        *browser = None;
                    }
                }
                Mode::Import { browser } => {
                    ui.label(RichText::new("Import / Open a Project").family(theme::bold()).size(17.0));
                    ui.label(RichText::new("Go to the project's folder (folders with ⚙ are Rail projects), then click “Open This Folder”.").color(theme::text_dim()));
                    ui.separator();
                    let picked = browser.ui(ui, 320.0);
                    let here = browser.path.clone();
                    let is_proj = project::is_project(&here);
                    ui.add_space(6.0);
                    let label = if is_proj { "Open This Folder" } else { "Make This Folder a Project" };
                    let open_here = ui.add(egui::Button::new(RichText::new(format!("{}  {label}", icons::OPEN)).size(16.0)).min_size(egui::vec2(200.0, 34.0))).on_hover_text(if is_proj { "Open the project in this folder." } else { "This folder has no project.rail yet: one is created, using the folder's first scene." }).clicked();
                    if let Some(p) = picked.or(open_here.then_some(here)) {
                        match project::adopt(&p) {
                            Ok(info) => action = Some(PmAction::Open(info)),
                            Err(e) => self.error = Some(e),
                        }
                    }
                }
            }
        });
        action
    }
}
