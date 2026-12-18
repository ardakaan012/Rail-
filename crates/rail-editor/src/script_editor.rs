//! The Script workspace: tabs for open scripts and a code editor with
//! syntax colors, line numbers, auto-indent, bracket matching, find and
//! replace (Ctrl+F / Ctrl+H), go to line (Ctrl+G), autocomplete
//! (Ctrl+Space, or while typing), an error underline and error bar that
//! check as you type, and docs when hovering engine names.

use crate::app::EditorApp;
use crate::{icons, theme};
use eframe::egui::{self, text::LayoutJob, FontId, Key, Modifiers, RichText, Stroke, TextFormat};
use rail_editor_model::code::{self, Completion, Span};
use rail_editor_model::scripts::{check, ScriptError};
use std::ops::Range;

pub struct OpenScript {
    /// Path relative to the project folder.
    pub rel: String,
    pub text: String,
    pub saved: String,
    pub error: Option<ScriptError>,
    checked: String,
    /// Move the cursor here (1-based line, column) on the next frame.
    pub jump: Option<(usize, usize)>,
}

impl OpenScript {
    pub fn new(rel: String, text: String) -> OpenScript {
        let mut s = OpenScript { rel, saved: text.clone(), text, error: None, checked: String::new(), jump: None };
        s.recheck();
        s
    }
    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }
    fn recheck(&mut self) {
        if self.checked != self.text {
            self.error = check(&self.text).err();
            self.checked = self.text.clone();
        }
    }
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or(&self.rel)
    }
}

/// Find / replace / go-to-line / autocomplete state.
#[derive(Default)]
pub struct EditorTools {
    pub find_open: bool,
    pub replace_open: bool,
    pub query: String,
    pub replace: String,
    pub match_case: bool,
    /// Index of the current match.
    pub current: usize,
    pub goto_open: bool,
    pub goto_line: String,
    focus_find: bool,
    /// Autocomplete: (word start byte, suggestions, selected).
    complete: Option<(usize, Vec<Completion>, usize)>,
    last_len: usize,
}

fn byte_of_char(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(text.len())
}

fn char_of_byte(text: &str, bi: usize) -> usize {
    text[..bi.min(text.len())].chars().count()
}

/// Colors, find matches, the matching bracket pair and the error underline.
fn layout(text: &str, font: FontId, finds: &[Range<usize>], current: Option<usize>, brackets: Option<(usize, usize)>, error: Option<Range<usize>>) -> LayoutJob {
    let sx = theme::tokens().syntax;
    let color = |k: Span| {
        theme::c(match k {
            Span::Plain => sx.plain,
            Span::Keyword => sx.keyword,
            Span::Number => sx.number,
            Span::Str => sx.string,
            Span::Comment => sx.comment,
            Span::Function => sx.function,
            Span::Type => sx.type_name,
            Span::Annotation => sx.annotation,
        })
    };
    // Cut spans at every boundary of the extra markings.
    let mut cuts: Vec<usize> = Vec::new();
    for r in finds {
        cuts.extend([r.start, r.end]);
    }
    if let Some((a, b)) = brackets {
        cuts.extend([a, a + 1, b, b + 1]);
    }
    if let Some(e) = &error {
        cuts.extend([e.start, e.end]);
    }
    let mut job = LayoutJob::default();
    for (r, kind) in code::highlight(text) {
        let mut pieces = vec![r.start];
        pieces.extend(cuts.iter().copied().filter(|c| *c > r.start && *c < r.end));
        pieces.sort_unstable();
        pieces.dedup();
        pieces.push(r.end);
        for w in pieces.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a >= b || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
                continue;
            }
            let mut f = TextFormat { font_id: font.clone(), color: color(kind), ..Default::default() };
            if let Some(i) = finds.iter().position(|m| m.start <= a && b <= m.end) {
                f.background = theme::ca(theme::tokens().accent, if Some(i) == current { 140 } else { 60 });
            }
            if brackets.is_some_and(|(x, y)| a == x || a == y) {
                f.background = theme::ca(theme::tokens().text, 50);
                f.underline = Stroke::new(1.0_f32, theme::accent());
            }
            if error.as_ref().is_some_and(|e| e.start <= a && b <= e.end) {
                f.underline = Stroke::new(2.0_f32, theme::error());
            }
            job.append(&text[a..b], 0.0, f);
        }
    }
    job
}

pub fn script_workspace(app: &mut EditorApp, ui: &mut egui::Ui) {
    if app.scripts.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Script Editor").family(theme::bold()).size(20.0));
            ui.add_space(6.0);
            ui.label(RichText::new("No script is open.\n\nTo add a script to a node: select the node, then click “Attach Script…” in the Inspector.\nTo edit a script: double-click it in the FileSystem panel.").color(theme::text_dim()));
        });
        return;
    }
    app.current_script = app.current_script.min(app.scripts.len() - 1);
    let mut close: Option<usize> = None;
    let mut save = false;

    // ---- tabs
    ui.horizontal_wrapped(|ui| {
        for (i, s) in app.scripts.iter().enumerate() {
            let name = format!("{}  {}{}", icons::SCRIPT_BADGE, s.name(), if s.dirty() { " *" } else { "" });
            let mut text = RichText::new(name);
            if s.error.is_some() && i != app.current_script {
                text = text.color(theme::error());
            }
            if ui.selectable_label(i == app.current_script, text).on_hover_text(format!("{}{}", s.rel, if s.dirty() { "\nUnsaved changes." } else { "" })).clicked() {
                app.current_script = i;
            }
            if ui.small_button(icons::CLEAR).on_hover_text(format!("Close {}", s.name())).clicked() {
                close = Some(i);
            }
            ui.separator();
        }
    });

    // ---- toolbar
    let t = &mut app.code_tools;
    let s = &mut app.scripts[app.current_script];
    ui.horizontal(|ui| {
        if ui.add_enabled(s.dirty(), egui::Button::new(format!("{}  Save", icons::SAVE))).on_hover_text("Save the script (Ctrl+S). A running game reloads it at once.").on_disabled_hover_text("No unsaved changes.").clicked() {
            save = true;
        }
        if ui.selectable_label(t.find_open && !t.replace_open, format!("{}  Find", icons::SEARCH)).on_hover_text("Find text (Ctrl+F).").clicked() {
            t.find_open = !(t.find_open && !t.replace_open);
            t.replace_open = false;
            t.focus_find = t.find_open;
        }
        if ui.selectable_label(t.replace_open, format!("{}  Replace", icons::RENAME)).on_hover_text("Find and replace (Ctrl+H).").clicked() {
            t.replace_open = !t.replace_open;
            t.find_open = t.replace_open;
            t.focus_find = t.find_open;
        }
        if ui.selectable_label(t.goto_open, "#  Go to Line").on_hover_text("Jump to a line number (Ctrl+G).").clicked() {
            t.goto_open = !t.goto_open;
        }
        ui.label(RichText::new("Ctrl+Space: suggestions  ·  hover a name for help").color(theme::text_dim()));
    });

    // ---- shortcuts
    let (ctrl_f, ctrl_h, ctrl_g, ctrl_space) = ui.input_mut(|i| (i.consume_key(Modifiers::COMMAND, Key::F), i.consume_key(Modifiers::COMMAND, Key::H), i.consume_key(Modifiers::COMMAND, Key::G), i.consume_key(Modifiers::COMMAND, Key::Space)));
    if ctrl_f {
        t.find_open = true;
        t.replace_open = false;
        t.focus_find = true;
    }
    if ctrl_h {
        t.find_open = true;
        t.replace_open = true;
        t.focus_find = true;
    }
    if ctrl_g {
        t.goto_open = true;
    }

    // ---- find / replace bar
    let finds = if t.find_open { code::find_all(&s.text, &t.query, t.match_case) } else { Vec::new() };
    let mut jump_to: Option<usize> = None;
    if t.find_open {
        ui.horizontal(|ui| {
            ui.label("Find");
            let r = ui.add(egui::TextEdit::singleline(&mut t.query).desired_width(180.0).hint_text("text to find"));
            if t.focus_find {
                r.request_focus();
                t.focus_find = false;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.checkbox(&mut t.match_case, "Match case").on_hover_text("Only find text with the same upper and lower case letters.");
            let n = finds.len();
            ui.label(RichText::new(if t.query.is_empty() { String::new() } else if n == 0 { "No matches".into() } else { format!("{} of {n}", t.current.min(n - 1) + 1) }).color(if n == 0 && !t.query.is_empty() { theme::warning() } else { theme::text_dim() }));
            if (ui.button("▲").on_hover_text("Previous match.").clicked()) && n > 0 {
                t.current = (t.current + n - 1) % n;
                jump_to = Some(finds[t.current].start);
            }
            if (ui.button("▼").on_hover_text("Next match (Enter).").clicked() || enter) && n > 0 {
                t.current = (t.current + 1) % n;
                jump_to = Some(finds[t.current].start);
            }
            if ui.button(icons::CLEAR).on_hover_text("Close the find bar (Esc).").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                t.find_open = false;
                t.replace_open = false;
            }
        });
        if t.replace_open {
            ui.horizontal(|ui| {
                ui.label("Replace");
                ui.add(egui::TextEdit::singleline(&mut t.replace).desired_width(180.0).hint_text("new text"));
                let n = finds.len();
                if ui.add_enabled(n > 0, egui::Button::new("Replace")).on_hover_text("Replace the current match.").clicked() {
                    let r = finds[t.current.min(n - 1)].clone();
                    s.text.replace_range(r.clone(), &t.replace);
                    jump_to = Some(r.start);
                }
                if ui.add_enabled(n > 0, egui::Button::new("Replace All")).on_hover_text("Replace every match.").clicked() {
                    let (new, _) = code::replace_all(&s.text, &t.query, &t.replace, t.match_case);
                    s.text = new;
                }
            });
        }
    }
    if t.goto_open {
        ui.horizontal(|ui| {
            ui.label("Line");
            let r = ui.add(egui::TextEdit::singleline(&mut t.goto_line).desired_width(60.0));
            r.request_focus();
            let lines = s.text.lines().count().max(1);
            ui.label(RichText::new(format!("of {lines}")).color(theme::text_dim()));
            if (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || ui.button("Go").clicked() {
                if let Ok(n) = t.goto_line.trim().parse::<usize>() {
                    s.jump = Some((n.clamp(1, lines), 1));
                }
                t.goto_open = false;
            }
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                t.goto_open = false;
            }
        });
    }

    // ---- error bar
    egui::TopBottomPanel::bottom("script_status").show_inside(ui, |ui| match &s.error {
        None => {
            ui.label(RichText::new("✔  No errors").color(theme::success()));
        }
        Some(e) => {
            let where_ = if e.line > 0 { format!("Line {}, column {}: ", e.line, e.col) } else { String::new() };
            let r = ui.add(egui::Label::new(RichText::new(format!("✖  {where_}{}", e.text())).color(theme::error())).sense(egui::Sense::click()));
            if r.on_hover_text("Click to jump to the error.").clicked() {
                s.jump = Some((e.line, e.col.max(1)));
            }
        }
    });

    // ---- keys for the suggestion list (before the text box sees them)
    let mut accept = false;
    if let Some((_, list, sel)) = &mut t.complete {
        let (up, down, tab, enter, esc) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::Tab), i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        if up {
            *sel = (*sel + list.len() - 1) % list.len().max(1);
        }
        if down {
            *sel = (*sel + 1) % list.len().max(1);
        }
        accept = tab || enter;
        if esc {
            t.complete = None;
        }
    }

    // ---- the editor
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.fonts(|f| f.row_height(&font));
    let edit_id = ui.id().with(("code", &s.rel));
    let before_len = s.text.len();
    let cursor_now = egui::TextEdit::load_state(ui.ctx(), edit_id).and_then(|st| st.cursor.char_range()).map(|r| byte_of_char(&s.text, r.primary.index));
    let brackets = cursor_now.and_then(|c| code::matching_bracket(&s.text, c));
    let err_range = s.error.as_ref().filter(|e| e.line > 0).map(|e| {
        let at = code::index_of(&s.text, e.line, e.col.max(1));
        match code::word_at(&s.text, at) {
            Some((r, _)) if r.start == at => r,
            _ => at..(at + s.text[at..].chars().next().map_or(0, |c| c.len_utf8())).min(s.text.len()),
        }
    });
    let current = finds.is_empty().then_some(0).map_or(Some(t.current.min(finds.len().saturating_sub(1))), |_| None);
    let mut output = None;
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            let lines = s.text.lines().count().max(1) + usize::from(s.text.ends_with('\n'));
            let err = s.error.as_ref().map(|e| e.line).unwrap_or(0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(2.0);
                for n in 1..=lines {
                    let (text, col) = if n == err { (format!("✖{n:>3}"), theme::error()) } else { (format!("{n:>4}"), theme::text_dim()) };
                    ui.add_sized([40.0, row_h], egui::Label::new(RichText::new(text).font(font.clone()).color(col)));
                }
            });
            let font2 = font.clone();
            let finds2 = finds.clone();
            let err2 = err_range.clone();
            let mut layouter = move |ui: &egui::Ui, text: &str, _wrap: f32| {
                // No wrapping: long lines scroll sideways, so line numbers stay aligned.
                let mut job = layout(text, font2.clone(), &finds2, current, brackets, err2.clone());
                job.wrap.max_width = f32::INFINITY;
                ui.fonts(|f| f.layout_job(job))
            };
            let out = egui::TextEdit::multiline(&mut s.text).id(edit_id).code_editor().font(font.clone()).desired_width(f32::INFINITY).clip_text(false).desired_rows(30).lock_focus(true).layouter(&mut layouter).show(ui);
            // Jumps (go to line, error, find): cursor there and scroll to it.
            let target = jump_to.or_else(|| s.jump.take().map(|(l, c)| code::index_of(&s.text, l, c)));
            if let Some(b) = target {
                let ci = char_of_byte(&s.text, b);
                let mut st = out.state.clone();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ci))));
                st.store(ui.ctx(), edit_id);
                let r = out.galley.pos_from_ccursor(egui::text::CCursor::new(ci)).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(r.expand(40.0), Some(egui::Align::Center));
                out.response.request_focus();
            }
            output = Some(out);
        });
    });
    let Some(out) = output else { return };

    // ---- auto-indent after Enter
    let cursor = out.cursor_range.map(|r| byte_of_char(&s.text, r.primary.ccursor.index));
    if let Some(c) = cursor {
        if s.text.len() == before_len + 1 && c > 0 && s.text.as_bytes().get(c - 1) == Some(&b'\n') && out.response.changed() {
            let line_start = s.text[..c - 1].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let indent = code::auto_indent(&s.text[line_start..c - 1]);
            if !indent.is_empty() {
                s.text.insert_str(c, &indent);
                let ci = char_of_byte(&s.text, c + indent.len());
                let mut st = out.state.clone();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ci))));
                st.store(ui.ctx(), edit_id);
            }
        }
    }

    // ---- autocomplete
    if let Some(c) = cursor {
        let typed_word = out.response.changed() && s.text.len() > t.last_len && s.text[..c].chars().next_back().is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.');
        if ctrl_space || typed_word {
            let (start, list) = code::completions(&s.text, c);
            let word_len = c - start;
            t.complete = (!list.is_empty() && (ctrl_space || word_len >= 2 || s.text[..start].ends_with('.'))).then_some((start, list, 0));
        } else if out.response.changed() && t.complete.is_some() {
            t.complete = None;
        }
        if accept {
            if let Some((start, list, sel)) = t.complete.take() {
                if let Some(item) = list.get(sel) {
                    s.text.replace_range(start..c, &item.label);
                    let ci = char_of_byte(&s.text, start + item.label.len());
                    let mut st = out.state.clone();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ci))));
                    st.store(ui.ctx(), edit_id);
                }
            }
        }
        if let Some((start, list, sel)) = &t.complete {
            let anchor = out.galley.pos_from_ccursor(egui::text::CCursor::new(char_of_byte(&s.text, *start))).translate(out.galley_pos.to_vec2());
            let mut clicked = None;
            egui::Area::new(edit_id.with("complete")).order(egui::Order::Foreground).fixed_pos(anchor.left_bottom() + egui::vec2(0.0, 2.0)).show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(420.0);
                    for (i, item) in list.iter().enumerate().take(12) {
                        let r = ui.selectable_label(i == *sel, RichText::new(format!("{}   {}", item.label, item.kind)).monospace()).on_hover_text(&item.detail);
                        if r.clicked() {
                            clicked = Some(i);
                        }
                    }
                    ui.label(RichText::new("↑ ↓ choose · Tab or Enter insert · Esc close").small().color(theme::text_dim()));
                });
            });
            if let Some(i) = clicked {
                let item = list[i].label.clone();
                let start = *start;
                s.text.replace_range(start..c, &item);
                t.complete = None;
            }
        }
    }
    t.last_len = s.text.len();

    // ---- hover docs
    if out.response.hovered() && t.complete.is_none() {
        if let Some(p) = ui.ctx().pointer_hover_pos() {
            let cur = out.galley.cursor_from_pos(p - out.galley_pos);
            let b = byte_of_char(&s.text, cur.ccursor.index);
            if let Some((_, w)) = code::word_at(&s.text, b) {
                if let Some(d) = code::doc(w) {
                    egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), edit_id.with("doc"), |ui| {
                        ui.set_max_width(380.0);
                        ui.label(RichText::new(w).monospace().color(theme::accent()));
                        ui.label(d);
                    });
                }
            }
        }
    }
    s.recheck();

    if save {
        app.save_current_script();
    }
    if let Some(i) = close {
        if app.scripts[i].dirty() {
            app.log(format!("Closed {} without saving.", app.scripts[i].rel));
        }
        app.scripts.remove(i);
    }
}
