//! FileSystem dock: the project's folders and files. Double-click a scene to
//! open it, a script to edit it. Images show a small thumbnail.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, RichText, Sense};
use rail_editor_model::files::{FileEntry, FileKind};
use std::collections::HashMap;

pub fn kind_icon(k: FileKind) -> &'static str {
    match k {
        FileKind::Folder => icons::FOLDER,
        FileKind::Scene => icons::SCENE,
        FileKind::Script => icons::SCRIPT_BADGE,
        FileKind::Image => icons::SPRITE,
        FileKind::Model => icons::MESH,
        FileKind::Sound => icons::AUDIO,
        FileKind::Project => icons::SETTINGS,
        FileKind::Other => icons::FILE,
    }
}

/// Small image previews, loaded once per file.
#[derive(Default)]
pub struct Thumbnails {
    map: HashMap<String, Option<egui::TextureHandle>>,
}

impl Thumbnails {
    pub fn clear(&mut self) {
        self.map.clear();
    }

    fn get(&mut self, ctx: &egui::Context, root: &std::path::Path, e: &FileEntry) -> Option<egui::TextureHandle> {
        self.map
            .entry(e.rel.clone())
            .or_insert_with(|| {
                let img = rail_assets::png::load(&e.abs(root).to_string_lossy()).ok()?;
                if img.w == 0 || img.h == 0 || img.w > 4096 || img.h > 4096 {
                    return None;
                }
                let rgba: Vec<u8> = img.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
                let ci = egui::ColorImage::from_rgba_unmultiplied([img.w as usize, img.h as usize], &rgba);
                Some(ctx.load_texture(format!("thumb:{}", e.rel), ci, egui::TextureOptions::NEAREST))
            })
            .clone()
    }
}

pub fn filesystem(app: &mut EditorApp, ui: &mut egui::Ui) {
    crate::panels::header(ui, icons::FOLDER, "FileSystem", "The files in your project folder. Double-click a scene to open it, or a script to edit it.");
    if app.files_dirty {
        app.refresh_files();
    }
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new(icons::REDO).min_size(egui::vec2(28.0, 24.0))).on_hover_text("Refresh: read the project folder again.").clicked() {
            app.files_dirty = true;
        }
        ui.add(egui::TextEdit::singleline(&mut app.file_filter).hint_text(format!("{}  Filter files", icons::SEARCH)).desired_width(f32::INFINITY));
    });
    ui.label(RichText::new(format!("{}  {}", icons::FOLDER, app.scene.base.display())).color(theme::text_dim()).small()).on_hover_text("The project folder.");
    let filter = app.file_filter.trim().to_lowercase();
    let mut open: Option<FileEntry> = None;
    let mut toggle: Option<String> = None;
    let entries = app.files.clone();
    let root = app.scene.base.clone();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if entries.is_empty() {
            crate::panels::hint(ui, "This folder is empty.");
        }
        let mut hidden_below: Option<usize> = None;
        for e in &entries {
            if filter.is_empty() {
                // Skip the contents of collapsed folders.
                if let Some(d) = hidden_below {
                    if e.depth > d {
                        continue;
                    }
                    hidden_below = None;
                }
                if e.is_dir() && app.fs_collapsed.contains(&e.rel) {
                    hidden_below = Some(e.depth);
                }
            } else if e.is_dir() || !e.name.to_lowercase().contains(&filter) {
                continue;
            }
            let depth = if filter.is_empty() { e.depth } else { 0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(depth as f32 * 14.0);
                if e.is_dir() {
                    let arrow = if app.fs_collapsed.contains(&e.rel) { "⏵" } else { "⏷" };
                    ui.label(RichText::new(arrow).color(theme::text_dim()));
                } else {
                    ui.add_space(12.0);
                }
                let thumb = if e.kind == FileKind::Image { app.thumbnails.get(ui.ctx(), &root, e) } else { None };
                if let Some(t) = &thumb {
                    ui.add(egui::Image::new((t.id(), egui::vec2(16.0, 16.0))));
                }
                let text = if thumb.is_some() { e.name.clone() } else { format!("{}  {}", kind_icon(e.kind), e.name) };
                let selected = app.fs_selected.as_deref() == Some(e.rel.as_str());
                let r = ui.selectable_label(selected, text).interact(Sense::click_and_drag());
                if !e.is_dir() && r.drag_started() {
                    // Drop on a script or file property in the Inspector.
                    r.dnd_set_drag_payload(e.rel.clone());
                }
                let tip = match e.kind {
                    FileKind::Folder => "Folder. Click to open or close it.",
                    FileKind::Scene => "Scene. Double-click to open it.",
                    FileKind::Script => "Script. Double-click to edit it.",
                    FileKind::Image => "Image.",
                    FileKind::Model => "3D model.",
                    FileKind::Sound => "Sound.",
                    FileKind::Project => "Project settings.",
                    FileKind::Other => "File.",
                };
                let r = match &thumb {
                    Some(t) => r.on_hover_ui(|ui| {
                        ui.label(&e.rel);
                        ui.add(egui::Image::new((t.id(), egui::vec2(96.0, 96.0))));
                    }),
                    None => r.on_hover_text(format!("{}\n{tip}", e.rel)),
                };
                if r.clicked() {
                    app.fs_selected = Some(e.rel.clone());
                    if e.is_dir() {
                        toggle = Some(e.rel.clone());
                    }
                }
                if r.double_clicked() && !e.is_dir() {
                    open = Some(e.clone());
                }
                r.context_menu(|ui| {
                    let can_open = matches!(e.kind, FileKind::Scene | FileKind::Script);
                    if ui.add_enabled(can_open, egui::Button::new(format!("{}   Open", icons::OPEN))).on_hover_text("Open this file in the editor.").clicked() {
                        open = Some(e.clone());
                        ui.close_menu();
                    }
                });
            });
        }
    });
    if let Some(t) = toggle {
        if !app.fs_collapsed.remove(&t) {
            app.fs_collapsed.insert(t);
        }
    }
    if let Some(e) = open {
        app.open_file(&e);
    }
}
