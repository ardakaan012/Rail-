//! The editor's panels. Every panel has a title, every button an icon and a
//! tooltip, and empty panels explain what will appear in them.

use crate::app::{BottomTab, EditorApp, PlayState, Tool, Workspace};
use crate::settings::{EditorSettings, FONT_SIZE_RANGE, UI_SCALE_RANGE};
use crate::{icons, theme};
use eframe::egui::{self, Align, Align2, Button, FontId, Layout, RichText, Sense};

const NOT_YET: &str = "Not available yet: this part of the editor is still being built.";

/// Panel title with an icon and a separator under it.
pub fn header(ui: &mut egui::Ui, icon: &str, title: &str, tooltip: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{icon}  {title}")).family(theme::bold())).on_hover_text(tooltip);
    });
    ui.separator();
}

/// Grey explanatory text for empty panels.
pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(theme::text_dim()));
}

/// A menu entry: icon + text, optional shortcut, tooltip. Disabled entries
/// explain why on hover. Returns true when clicked (and closes the menu).
fn menu_item(ui: &mut egui::Ui, icon: &str, text: &str, shortcut: &str, tooltip: &str, enabled: bool) -> bool {
    let mut b = Button::new(format!("{icon}   {text}"));
    if !shortcut.is_empty() {
        b = b.shortcut_text(shortcut);
    }
    if !enabled {
        ui.add_enabled(false, b).on_disabled_hover_text(format!("{tooltip}\n\nNot possible right now."));
        return false;
    }
    if ui.add(b).on_hover_text(tooltip).clicked() {
        ui.close_menu();
        return true;
    }
    false
}

/// A menu entry for something that is not built yet (greyed out, says so).
fn menu_soon(ui: &mut egui::Ui, icon: &str, text: &str, shortcut: &str, tooltip: &str) {
    let mut b = Button::new(format!("{icon}   {text}"));
    if !shortcut.is_empty() {
        b = b.shortcut_text(shortcut);
    }
    ui.add_enabled(false, b).on_disabled_hover_text(format!("{tooltip}\n\n{NOT_YET}"));
}

/// A small toolbar button with an icon and a tooltip.
fn tool_button(ui: &mut egui::Ui, icon: &str, tooltip: &str, enabled: bool) -> bool {
    let r = ui.add_enabled(enabled, Button::new(RichText::new(icon).size(16.0)).min_size(egui::vec2(28.0, 26.0)));
    if enabled {
        r.on_hover_text(tooltip).clicked()
    } else {
        r.on_disabled_hover_text(format!("{tooltip}\n\n{NOT_YET}"));
        false
    }
}

// ------------------------------------------------------------------ top bar

pub fn top_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Everything lives inside the menu bar row: menus on the left, workspace
    // tabs in the middle, Play / Pause / Stop on the right.
    egui::menu::bar(ui, |ui| {
        menus(app, ui);

        let center = ui.max_rect().center().x;
        let gap = center - app.tabs_width / 2.0 - ui.cursor().min.x;
        ui.add_space(gap.max(12.0));
        let tabs = ui.horizontal(|ui| {
            for (w, icon, name, tip) in [
                (Workspace::TwoD, icons::TAB_2D, "2D", "2D workspace: edit 2D scenes (Ctrl+F1)"),
                (Workspace::ThreeD, icons::TAB_3D, "3D", "3D workspace: edit 3D scenes (Ctrl+F2)"),
                (Workspace::Script, icons::TAB_SCRIPT, "Script", "Script workspace: write and edit scripts (Ctrl+F3)"),
                (Workspace::Game, icons::TAB_GAME, "Game", "Game workspace: see the running game (Ctrl+F4)"),
            ] {
                let text = RichText::new(format!("{icon}  {name}"));
                if ui.selectable_label(app.workspace == w, text).on_hover_text(tip).clicked() {
                    app.workspace = w;
                }
            }
        });
        app.tabs_width = tabs.response.rect.width();

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let playing = app.play != PlayState::Stopped;
            let stop = ui.add_enabled(playing, Button::new(RichText::new(icons::STOP).size(17.0)).min_size(egui::vec2(34.0, 26.0)));
            if stop.on_hover_text("Stop the running game and go back to the editor (F8)").on_disabled_hover_text("Stop: the game is not running.").clicked() {
                app.stop();
            }
            let paused = app.play == PlayState::Paused;
            let pause = ui.add_enabled(playing, Button::new(RichText::new(icons::PAUSE).size(17.0)).min_size(egui::vec2(34.0, 26.0)).selected(paused));
            if pause.on_hover_text("Pause or resume the running game (F7)").on_disabled_hover_text("Pause: the game is not running.").clicked() {
                app.toggle_pause();
            }
            let play_color = if app.play == PlayState::Playing { theme::success() } else { theme::text() };
            let play = ui.add(Button::new(RichText::new(icons::PLAY).size(17.0).color(play_color)).min_size(egui::vec2(34.0, 26.0)));
            if play.on_hover_text("Play: run the project (F5)").clicked() {
                app.play();
            }
        });
    });
}

fn menus(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.menu_button("File", |ui| {
        ui.menu_button(format!("{}   New Scene", icons::NEW), |ui| {
            if menu_item(ui, icons::TAB_3D, "3D Scene", "Ctrl+N", "Start a new, empty 3D scene.", true) {
                app.request(crate::dialogs::Then::NewScene(rail_editor_model::SceneTemplate::ThreeD));
            }
            if menu_item(ui, icons::TAB_2D, "2D Scene", "", "Start a new, empty 2D scene.", true) {
                app.request(crate::dialogs::Then::NewScene(rail_editor_model::SceneTemplate::TwoD));
            }
        });
        if menu_item(ui, icons::OPEN, "Open Scene…", "Ctrl+O", "Open a scene file from the project.", true) {
            app.dialog = Some(crate::dialogs::Dialog::open_scene(app));
        }
        ui.separator();
        if menu_item(ui, icons::SAVE, "Save Scene", "Ctrl+S", "Save the current scene.", true) {
            let ws = app.workspace;
            app.workspace = crate::app::Workspace::ThreeD;
            app.save();
            app.workspace = ws;
        }
        if menu_item(ui, icons::SAVE, "Save Scene As…", "Ctrl+Shift+S", "Save the current scene under a new name.", true) {
            app.dialog = Some(crate::dialogs::Dialog::save_as(app, crate::dialogs::Then::Nothing));
        }
        ui.separator();
        if menu_item(ui, icons::QUIT, "Quit", "Ctrl+Q", "Close the editor.", true) {
            app.request(crate::dialogs::Then::Quit);
        }
    });
    ui.menu_button("Edit", |ui| {
        if menu_item(ui, icons::UNDO, "Undo", "Ctrl+Z", "Undo the last change.", app.scene.can_undo()) {
            app.undo();
        }
        if menu_item(ui, icons::REDO, "Redo", "Ctrl+Y", "Redo the change you undid.", app.scene.can_redo()) {
            app.redo();
        }
        ui.separator();
        let can_edit = app.scene.selected.is_some_and(|s| s != app.scene.root);
        if menu_item(ui, icons::DUPLICATE, "Duplicate", "Ctrl+D", "Make a copy of the selected node.", can_edit) {
            app.duplicate_selected();
        }
        if menu_item(ui, icons::DELETE, "Delete", "Delete", "Delete the selected node.", can_edit) {
            app.delete_selected();
        }
        ui.separator();
        if menu_item(ui, icons::SETTINGS, "Editor Settings…", "", "Change the theme, accent color, UI scale and text size.", true) {
            app.settings_open = true;
        }
    });
    ui.menu_button("Scene", |ui| {
        if menu_item(ui, icons::ADD, "Add Child Node…", "Ctrl+A", "Add a new node under the selected node.", true) {
            app.open_add_dialog();
        }
        ui.separator();
        if menu_item(ui, icons::PLAY, "Run Project", "F5", "Run the game from its main scene.", true) {
            app.play();
        }
        if menu_item(ui, icons::STOP, "Stop", "F8", "Stop the running game.", app.play != PlayState::Stopped) {
            app.stop();
        }
    });
    ui.menu_button("Project", |ui| {
        if menu_item(ui, icons::SETTINGS, "Project Settings…", "", "Name, main scene and window size of the project.", app.project.is_some()) {
            if let Some(info) = app.project.clone() {
                app.dialog = Some(crate::dialogs::Dialog::ProjectSettings { info, scenes: rail_editor_model::files::scenes(&app.scene.base) });
            }
        }
        menu_soon(ui, icons::EXPORT, "Export…", "", "Build a stand-alone game for Windows or Linux.");
        ui.separator();
        if menu_item(ui, icons::BACK, "Quit to Project List", "", "Close this project and go back to the Project Manager.", true) {
            app.request(crate::dialogs::Then::ProjectList);
        }
    });
    ui.menu_button("Debug", |ui| {
        ui.checkbox(&mut app.show_fps, "Show Game Stats").on_hover_text("Show nodes, draw calls and script messages in the game window (applies the next time you press Play).");
    });
    ui.menu_button("Help", |ui| {
        if menu_item(ui, icons::HELP, "Documentation", "F1", "Search the engine and scripting documentation.", true) {
            app.tools.docs_open = true;
        }
        if menu_item(ui, icons::HELP, "Getting Started", "", "A short guide to making your first scene.", true) {
            app.help_open = true;
        }
        if menu_item(ui, icons::COMMAND, "Command Palette", "Ctrl+Shift+P", "Search and run any editor command.", true) {
            crate::tools::open_finder(app, crate::tools::Finder::Commands);
        }
        if menu_item(ui, icons::OPEN, "Quick Open File", "Ctrl+P", "Open any project file by typing part of its name.", true) {
            crate::tools::open_finder(app, crate::tools::Finder::Files);
        }
        if menu_item(ui, icons::SEARCH, "Search in Scripts", "Ctrl+Shift+F", "Find text in every script of the project.", true) {
            crate::tools::open_finder(app, crate::tools::Finder::Search);
        }
        if menu_item(ui, icons::INFO, "About Rail Engine", "", "Version and license information.", true) {
            app.about_open = true;
        }
    });
}

// ------------------------------------------------------------------ left docks

// ------------------------------------------------------------------ main screen

pub fn main_screen(app: &mut EditorApp, ui: &mut egui::Ui) {
    match app.workspace {
        Workspace::ThreeD | Workspace::TwoD => {
            let is_3d = app.workspace == Workspace::ThreeD;
            ui.horizontal(|ui| {
                for (t, icon, name, tip) in if is_3d { &[
                    (Tool::Select, icons::SELECT, "Select", "Select Mode (Q): click an object to select it."),
                    (Tool::Move, icons::MOVE, "Move", "Move Mode (W): drag the arrows to move the selected object."),
                    (Tool::Rotate, icons::ROTATE, "Rotate", "Rotate Mode (E): drag the rings to rotate the selected object."),
                    (Tool::Scale, icons::SCALE, "Scale", "Scale Mode (R): drag the handles to resize the selected object."),
                ][..] } else { &[
                    (Tool::Select, icons::SELECT, "Select", "Select Mode: click a node to select it, drag it to move it."),
                ][..] } {
                    let (t, icon, name, tip) = (*t, *icon, *name, *tip);
                    if ui.selectable_label(app.tool == t, format!("{icon}  {name}")).on_hover_text(tip).clicked() {
                        app.tool = t;
                    }
                }
                ui.separator();
                ui.toggle_value(&mut app.snap, format!("{}  Snap", icons::SNAP)).on_hover_text("Snap: move, rotate and scale in fixed steps.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let view = if is_3d { "Perspective" } else { "Pixel grid" };
                    ui.label(RichText::new(view).color(theme::text_dim())).on_hover_text(if is_3d { "The 3D camera of the editor." } else { "The 2D canvas, measured in pixels." });
                });
            });
            if is_3d {
                crate::view3d::view3d(app, ui);
            } else {
                crate::view2d::view2d(app, ui);
            }
        }
        Workspace::Script => crate::script_editor::script_workspace(app, ui),
        Workspace::Game => {
            let body = match app.play {
                PlayState::Stopped => "The game is not running.\nPress Play (F5) at the top right: the game opens in its own window.",
                PlayState::Playing => "The game is running in its own window.\nPress Stop (F8) to close it.",
                PlayState::Paused => "The game is paused. Press Pause (F7) again to continue.",
            };
            placeholder(ui, "Game", body);
        }
    }
}

fn placeholder(ui: &mut egui::Ui, title: &str, body: &str) {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::viewport_bg());
    let size = ui.style().text_styles.get(&egui::TextStyle::Body).map(|f| f.size).unwrap_or(15.0);
    p.text(rect.center() - egui::vec2(0.0, size * 1.6), Align2::CENTER_CENTER, title, FontId::new(size + 6.0, theme::bold()), theme::text());
    p.text(rect.center() + egui::vec2(0.0, size * 0.6), Align2::CENTER_CENTER, body, FontId::proportional(size), theme::text_dim());
}

// ------------------------------------------------------------------ bottom dock

pub fn bottom_dock(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        for (t, icon, name, tip) in [
            (BottomTab::Output, icons::OUTPUT, "Output", "Messages from the editor and from your game."),
            (BottomTab::Debugger, icons::DEBUGGER, "Debugger", "Errors and warnings from scripts."),
            (BottomTab::Profiler, icons::PROFILER, "Profiler", "Frame time and draw calls of the running game."),
            (BottomTab::History, icons::HISTORY, "History", "Every change you made, in order. Click one to go back to it."),
        ] {
            if ui.selectable_label(app.bottom_tab == t, format!("{icon}  {name}")).on_hover_text(tip).clicked() {
                app.bottom_tab = t;
            }
        }
        if app.bottom_tab == BottomTab::Output {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool_button(ui, icons::CLEAR, "Clear the output.", true) {
                    app.output.clear();
                }
            });
        }
    });
    ui.separator();
    match app.bottom_tab {
        BottomTab::Output => {
            ui.horizontal(|ui| {
                ui.label(icons::SEARCH);
                ui.add(egui::TextEdit::singleline(&mut app.output_filter).hint_text("Filter messages").desired_width(200.0)).on_hover_text("Show only lines that contain this text.");
                for (i, (name, col)) in [("Messages", theme::text()), ("Warnings", theme::warning()), ("Errors", theme::error())].into_iter().enumerate() {
                    let n = app.output.iter().filter(|l| rail_editor_model::code::line_kind(l) == i).count();
                    let on = app.output_show[i];
                    if ui.selectable_label(on, RichText::new(format!("{name} ({n})")).color(if on { theme::on_accent() } else { col })).on_hover_text(format!("Show or hide {}.", name.to_lowercase())).clicked() {
                        app.output_show[i] = !on;
                    }
                }
            });
            let mut open: Option<(String, usize, usize)> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                if app.output.is_empty() {
                    hint(ui, "No messages.");
                }
                let filter = app.output_filter.to_lowercase();
                let mut last_kind = 0;
                for line in &app.output {
                    // "ERROR| " lines continue the error above (source line, caret).
                    let (text, kind, cont) = match line.split_once("ERROR| ") {
                        Some((head, rest)) => (format!("{head}    {rest}"), 2, true),
                        None => (line.clone(), rail_editor_model::code::line_kind(line), false),
                    };
                    let kind = if cont { last_kind.max(kind) } else { kind };
                    last_kind = kind;
                    if !app.output_show[kind] || (!filter.is_empty() && !text.to_lowercase().contains(&filter)) {
                        continue;
                    }
                    let col = [theme::text(), theme::warning(), theme::error()][kind];
                    let mut rt = RichText::new(&text).color(col);
                    if cont {
                        rt = rt.monospace();
                    }
                    match rail_editor_model::code::parse_location(&text).filter(|_| !cont) {
                        Some(loc) => {
                            let r = ui.add(egui::Label::new(rt.underline()).sense(egui::Sense::click())).on_hover_text(format!("Click to open {} at line {}.", loc.0, loc.1));
                            if r.clicked() {
                                open = Some(loc);
                            }
                        }
                        None => {
                            ui.label(rt);
                        }
                    }
                }
            });
            if let Some((file, line, col)) = open {
                app.open_script(&file);
                if let Some(s) = app.scripts.iter_mut().find(|s| s.rel == file) {
                    s.jump = Some((line, col));
                }
            }
        }
        BottomTab::Debugger => {
            if app.errors.is_empty() {
                hint(ui, "No errors or warnings.");
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                for e in &app.errors {
                    ui.label(RichText::new(format!("✖  {e}")).color(theme::error()));
                }
            });
        }
        BottomTab::Profiler => crate::tools::profiler_panel(app, ui),
        BottomTab::History => crate::tools::history_panel(app, ui),
    }
}

// ------------------------------------------------------------------ windows

pub fn settings_window(app: &mut EditorApp, ctx: &egui::Context) {
    use rail_editor_model::style::{Rgb, ThemeKind};
    let mut open = app.settings_open;
    egui::Window::new(format!("{}  Editor Settings", icons::SETTINGS)).open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
        ui.label(RichText::new("Theme").family(theme::bold()));
        egui::Grid::new("settings_theme").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Theme").on_hover_text("Colors of the whole editor. The change is applied immediately.");
            ui.horizontal(|ui| {
                for kind in ThemeKind::ALL {
                    let t = rail_editor_model::style::Tokens::preset(kind);
                    let selected = app.settings.theme.kind == kind;
                    let label = RichText::new(kind.label()).color(theme::c(t.text));
                    let r = ui.add(egui::Button::new(label).selected(selected).fill(theme::c(t.bg_panel)).stroke(egui::Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, theme::c(t.accent))));
                    if r.on_hover_text(format!("Switch to {}.", kind.label())).clicked() {
                        app.settings.theme.kind = kind;
                    }
                }
            });
            ui.end_row();
            ui.label("Accent color").on_hover_text("Used for selection, the active tab, focus rings, gizmo highlights and the Play button.");
            ui.horizontal(|ui| {
                let current = app.settings.theme.tokens().accent;
                let mut rgb = [current.0, current.1, current.2];
                if ui.color_edit_button_srgb(&mut rgb).on_hover_text("Pick an accent color.").changed() {
                    app.settings.theme.accent = Some(Rgb(rgb[0], rgb[1], rgb[2]));
                }
                ui.label(RichText::new(current.to_hex()).color(theme::text_dim()));
                let custom = app.settings.theme.accent.is_some();
                if ui.add_enabled(custom, egui::Button::new(format!("{}  Theme Default", icons::UNDO))).on_hover_text("Use the accent color that comes with this theme.").clicked() {
                    app.settings.theme.accent = None;
                }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Size").family(theme::bold()));
        egui::Grid::new("settings_grid").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("UI scale").on_hover_text("Makes the whole editor bigger or smaller. Your monitor's own scaling is already applied.");
            ui.add(egui::Slider::new(&mut app.settings.ui_scale, UI_SCALE_RANGE).step_by(0.05).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            ui.end_row();
            ui.label("Text size").on_hover_text("Size of normal text in the editor.");
            ui.add(egui::Slider::new(&mut app.settings.font_size, FONT_SIZE_RANGE).step_by(1.0).suffix(" px"));
            ui.end_row();
        });
        ui.add_space(6.0);
        if ui.button(format!("{}  Reset to Defaults", icons::UNDO)).on_hover_text("Rail Black theme, amber accent, UI scale 100 %, text size 15 px.").clicked() {
            app.settings = EditorSettings::default();
        }
    });
    app.settings_open = open;
}

pub fn about_window(app: &mut EditorApp, ctx: &egui::Context) {
    let mut open = app.about_open;
    egui::Window::new(format!("{}  About Rail Engine", icons::INFO)).open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
        ui.label(RichText::new("Rail Engine").family(theme::bold()).size(20.0));
        ui.label(format!("Editor version {}", env!("CARGO_PKG_VERSION")));
        ui.add_space(6.0);
        ui.label("A game engine for 2D and 3D games, written in safe Rust.");
        ui.label(RichText::new("Interface font: Inter (SIL Open Font License).").color(theme::text_dim()));
    });
    app.about_open = open;
}

pub fn help_window(app: &mut EditorApp, ctx: &egui::Context) {
    let mut open = app.help_open;
    egui::Window::new(format!("{}  Getting Started", icons::HELP)).open(&mut open).default_width(520.0).collapsible(false).show(ctx, |ui| {
        let step = |ui: &mut egui::Ui, n: &str, title: &str, text: &str| {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(n).family(theme::bold()).size(18.0).color(theme::accent()));
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).family(theme::bold()));
                    ui.label(RichText::new(text).color(theme::text_dim()));
                });
            });
            ui.add_space(6.0);
        };
        step(ui, "1", "Add things to your scene", "Click ➕ in the Scene panel (or press Ctrl+A). Pick MeshInstance3D › Cube, a Camera3D and a DirectionalLight3D. In a 2D scene, add a Sprite2D.");
        step(ui, "2", "Move them", "Click an object in the viewport. Drag the colored arrows to move it (W), the rings to rotate it (E), the square handles to scale it (R). Right-drag looks around, the mouse wheel zooms.");
        step(ui, "3", "Change how they look", "The Inspector on the right shows every property of the selected node: position, color, light energy, camera field of view…");
        step(ui, "4", "Make them do something", "Select a node and click “Attach Script…” in the Inspector. Pick a template like “Rotate” or “Move with keys”. The script opens in the Script tab.");
        step(ui, "5", "Play", "Press ▶ (F5) at the top right. The game opens in its own window. Press ⏹ (F8) to close it.");
        step(ui, "6", "Save", "Ctrl+S saves the scene. Your files are in the FileSystem panel; double-click a scene or script to open it.");
        ui.label(RichText::new("Undo with Ctrl+Z, redo with Ctrl+Y. Hover over any button to see what it does.").color(theme::text_dim()));
    });
    app.help_open = open;
}
