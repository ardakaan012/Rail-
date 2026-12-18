//! Scripts in the editor: attach / create / detach, a built-in Rail Script code
//! editor with syntax colors and compile-error highlighting, and live
//! script-variable inspection.

use crate::Editor;
use rail_assets::Value;
use rail_scene::NodeId;
use rail_ui::widgets::{Rect, THEME_ACTIVE, THEME_BG, THEME_DIM, THEME_TEXT};
use rail_ui::Canvas;

const SCRIPT_TEMPLATE: &str = "// Rail Script for {NAME}. Saved files hot-reload while the game plays.
let mut speed: f32 = 1.0;

fn ready() {
    println!(\"{NAME} ready, speed = {speed}\");
}

fn process(dt: f32) {
    set_rot_y(rot_y() + speed * dt);
}
";

/// Is `path` a script file (`.rail`, Rail Script)?
pub fn is_script_file(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    l.ends_with(".rail") && l != "project.rail" && !l.ends_with("/project.rail")
}

const KEYWORDS: [&str; 22] = ["fn", "let", "mut", "if", "else", "while", "loop", "for", "in", "return", "break", "continue", "true", "false", "nil", "as", "const", "static", "var", "and", "or", "not"];

/// Draw one line of Rail Script with simple syntax colors. `start` is the first
/// visible column, `cols` the number of visible columns.
fn draw_highlighted(c: &mut Canvas, x: i32, y: i32, line: &str, start: usize, cols: usize) {
    const KW: u32 = 0xc792ea;
    const NUM: u32 = 0xf78c6c;
    const STR: u32 = 0xc3e88d;
    const COMMENT: u32 = 0x7fa07f;
    const MACRO: u32 = 0x82aaff;
    const TYPE: u32 = 0xffcb6b;
    let chars: Vec<char> = line.chars().collect();
    let mut colors = vec![THEME_TEXT; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            colors[i..].iter_mut().for_each(|c| *c = COMMENT);
            break;
        } else if ch == '"' {
            let st = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
            colors[st..i].iter_mut().for_each(|c| *c = STR);
        } else if ch.is_ascii_digit() {
            let st = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') && !(chars[i] == '.' && chars.get(i + 1) == Some(&'.')) {
                i += 1;
            }
            colors[st..i].iter_mut().for_each(|c| *c = NUM);
        } else if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let w: String = chars[st..i].iter().collect();
            let col = if KEYWORDS.contains(&w.as_str()) {
                KW
            } else if chars.get(i) == Some(&'!') && chars.get(i + 1) != Some(&'=') {
                i += 1;
                MACRO
            } else if w.starts_with(|c: char| c.is_ascii_uppercase()) || ["f32", "f64", "i32", "i64", "u32", "bool", "str", "String"].contains(&w.as_str()) {
                TYPE
            } else {
                THEME_TEXT
            };
            colors[st..i].iter_mut().for_each(|c| *c = col);
        } else {
            i += 1;
        }
    }
    let end = (start + cols).min(chars.len());
    let mut k = start;
    let mut buf = String::new();
    while k < end {
        let col = colors[k];
        let st = k;
        buf.clear();
        while k < end && colors[k] == col {
            buf.push(chars[k]);
            k += 1;
        }
        c.text(x + (st - start) as i32 * 4, y, 1, col, &buf);
    }
}

/// Multi-line text editor state for one script file.
pub struct CodeEdit {
    pub path: String,
    pub lines: Vec<String>,
    pub row: usize,
    pub col: usize,
    pub scroll: usize,
    pub dirty: bool,
    /// Compile result of the last save: (line, message).
    pub error: Option<(usize, String)>,
    pub focused: bool,
}

impl CodeEdit {
    pub fn new(path: &str, src: &str) -> Self {
        let mut lines: Vec<String> = src.replace("\r\n", "\n").split('\n').map(str::to_string).collect();
        if lines.is_empty() {
            lines.push(String::new());
        }
        Self { path: path.to_string(), lines, row: 0, col: 0, scroll: 0, dirty: false, error: None, focused: true }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    fn byte(line: &str, col: usize) -> usize {
        line.char_indices().nth(col).map(|(b, _)| b).unwrap_or(line.len())
    }

    fn line_len(&self, r: usize) -> usize {
        self.lines[r].chars().count()
    }

    pub fn insert(&mut self, ch: char) {
        let b = Self::byte(&self.lines[self.row], self.col);
        self.lines[self.row].insert(b, ch);
        self.col += 1;
        self.dirty = true;
    }

    pub fn newline(&mut self) {
        let b = Self::byte(&self.lines[self.row], self.col);
        let rest = self.lines[self.row].split_off(b);
        // Keep the indentation (and add a level after `{`).
        let mut indent: String = self.lines[self.row].chars().take_while(|c| *c == ' ').collect();
        if self.lines[self.row].trim_end().ends_with('{') {
            indent.push_str("    ");
        }
        self.row += 1;
        self.col = indent.chars().count();
        self.lines.insert(self.row, indent + &rest);
        self.dirty = true;
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            let b = Self::byte(&self.lines[self.row], self.col - 1);
            self.lines[self.row].remove(b);
            self.col -= 1;
        } else if self.row > 0 {
            let cur = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.line_len(self.row);
            self.lines[self.row].push_str(&cur);
        } else {
            return;
        }
        self.dirty = true;
    }

    pub fn delete(&mut self) {
        if self.col < self.line_len(self.row) {
            let b = Self::byte(&self.lines[self.row], self.col);
            self.lines[self.row].remove(b);
        } else if self.row + 1 < self.lines.len() {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next);
        } else {
            return;
        }
        self.dirty = true;
    }

    pub fn move_by(&mut self, dr: i32, dc: i32) {
        if dc < 0 {
            if self.col > 0 {
                self.col -= 1;
            } else if self.row > 0 {
                self.row -= 1;
                self.col = self.line_len(self.row);
            }
        } else if dc > 0 {
            if self.col < self.line_len(self.row) {
                self.col += 1;
            } else if self.row + 1 < self.lines.len() {
                self.row += 1;
                self.col = 0;
            }
        }
        if dr != 0 {
            self.row = (self.row as i32 + dr).clamp(0, self.lines.len() as i32 - 1) as usize;
            self.col = self.col.min(self.line_len(self.row));
        }
    }

    /// Compile with the scene host functions; remember the first error.
    pub fn check(&mut self) -> bool {
        match rail_script::compile(&self.text(), rail_script::SCENE_NATIVES) {
            Ok(_) => {
                self.error = None;
                true
            }
            Err(e) => {
                let line = e.strip_prefix("line ").and_then(|r| r.split(':').next()).and_then(|n| n.trim().parse::<usize>().ok()).unwrap_or(1);
                self.error = Some((line.saturating_sub(1), e));
                false
            }
        }
    }
}

impl Editor {
    pub fn open_script(&mut self, rel: &str) {
        match std::fs::read_to_string(self.base.join(rel)) {
            Ok(src) => {
                let mut ce = CodeEdit::new(rel, &src);
                ce.check();
                self.code = Some(ce);
            }
            Err(e) => self.console.push(format!("ERROR {rel}: {e}")),
        }
    }

    /// Save the open script; compile errors are shown but the file is
    /// still written (so work is never lost). Hot-reloads while playing.
    pub fn save_script(&mut self) -> bool {
        let Some(ce) = self.code.as_mut() else { return false };
        let ok = ce.check();
        let text = ce.text();
        let path = self.base.join(&ce.path);
        if let Err(e) = std::fs::write(&path, &text) {
            self.console.push(format!("ERROR {}: {e}", path.display()));
            return false;
        }
        ce.dirty = false;
        let rel = ce.path.clone();
        if ok {
            self.console.push(format!("saved {rel}"));
            if self.play != crate::PlayState::Edit {
                if let Ok(n) = self.scripts.reload_program(&rel, &text) {
                    self.console.push(format!("reloaded {rel} on {n} node(s)"));
                }
            }
        } else if let Some((_, e)) = &ce.error {
            self.console.push(format!("ERROR saved with errors: {e}"));
        }
        true
    }

    /// `Script(file: ..)` / `Script(plugin: ..)` data of a node.
    pub fn script_of(&self, id: NodeId) -> Option<(bool, String)> {
        let d = self.data.iter().find(|(n, _)| *n == id).map(|(_, v)| v)?;
        if d.name() != Some("Script") {
            return None;
        }
        if let Some(f) = d.get("file").and_then(|v| v.as_str()) {
            return Some((true, f.to_string()));
        }
        d.get("plugin").and_then(|v| v.as_str()).map(|p| (false, p.to_string()))
    }

    /// Attach a script file (`*.rail`) or a Rust plugin name to a node.
    pub fn attach_script(&mut self, id: NodeId, what: &str) -> bool {
        let what = what.trim();
        if what.is_empty() || what.contains("..") {
            return false;
        }
        self.push_undo();
        let v = if is_script_file(what) { Value::st("Script", vec![("file", Value::str(what))]) } else { Value::st("Script", vec![("plugin", Value::str(what))]) };
        self.data.retain(|(n, _)| *n != id);
        self.data.push((id, v));
        true
    }

    pub fn detach_script(&mut self, id: NodeId) -> bool {
        if !self.data.iter().any(|(n, _)| *n == id) {
            return false;
        }
        self.push_undo();
        self.data.retain(|(n, _)| *n != id);
        true
    }

    /// Create `scripts/<node>.rail` (Rail Script) from a template, attach and open it.
    pub fn new_script(&mut self, id: NodeId) -> Option<String> {
        let name: String = self.tree.get(id)?.name.as_str().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
        let mut rel = format!("scripts/{name}.rail");
        let mut k = 2;
        while self.base.join(&rel).exists() {
            rel = format!("scripts/{name}_{k}.rail");
            k += 1;
        }
        let path = self.base.join(&rel);
        let _ = std::fs::create_dir_all(path.parent()?);
        let node_name = self.tree.get(id)?.name.as_str().to_string();
        if let Err(e) = std::fs::write(&path, SCRIPT_TEMPLATE.replace("{NAME}", &node_name)) {
            self.console.push(format!("ERROR {e}"));
            return None;
        }
        self.files.push(rel.clone());
        self.attach_script(id, &rel);
        self.open_script(&rel);
        Some(rel)
    }

    /// Code editor panel over the viewport.
    pub(crate) fn code_panel(&mut self, c: &mut Canvas) {
        let vp = self.lay.viewport;
        let r = Rect::new(vp.x + 6, vp.y + 6, vp.w - 12, vp.h - 20);
        let (mx, my) = self.ui.mouse();
        let pressed = self.ui.pressed();
        let Some(mut ce) = self.code.take() else { return };
        if pressed {
            ce.focused = r.contains(mx, my);
        }
        if r.contains(mx, my) {
            self.ui.over_ui = true;
        }
        c.fill_rect(r.x, r.y, r.w, r.h, THEME_BG);
        c.rect_outline(r.x, r.y, r.w, r.h, if ce.focused { THEME_ACTIVE } else { THEME_DIM });
        // Header with buttons.
        let title = format!("{}{}   Rail Script", ce.path, if ce.dirty { " *" } else { "" });
        c.fill_rect(r.x, r.y, r.w, 10, 0x2c3138);
        c.text(r.x + 3, r.y + 3, 1, THEME_TEXT, &title);
        let mut close = false;
        let mut save = false;
        if self.ui.button(c, 6001, Rect::new(r.x + r.w - 32, r.y + 1, 30, 8), "CLOSE", false) {
            close = true;
        }
        if self.ui.button(c, 6000, Rect::new(r.x + r.w - 64, r.y + 1, 30, 8), "SAVE", false) {
            save = true;
        }
        // Keyboard.
        if ce.focused {
            let inp = self.ui.input;
            for &ch in &inp.text[..inp.text_len as usize] {
                ce.insert(ch);
            }
            if inp.enter {
                ce.newline();
            }
            if inp.backspace {
                ce.backspace();
            }
            if inp.delete {
                ce.delete();
            }
            if inp.left {
                ce.move_by(0, -1);
            }
            if inp.right {
                ce.move_by(0, 1);
            }
            if self.code_up {
                ce.move_by(-1, 0);
            }
            if self.code_down {
                ce.move_by(1, 0);
            }
            if inp.home {
                ce.col = 0;
            }
            if inp.end {
                ce.col = ce.line_len(ce.row);
            }
            if self.code_tab {
                for _ in 0..4 {
                    ce.insert(' ');
                }
            }
            if self.code_save {
                save = true;
            }
        }
        // Text area.
        let line_h = 7;
        let top = r.y + 12;
        let rows = ((r.h - 14) / line_h).max(1) as usize;
        if ce.row < ce.scroll {
            ce.scroll = ce.row;
        }
        if ce.row >= ce.scroll + rows {
            ce.scroll = ce.row + 1 - rows;
        }
        let gutter = 20;
        let max_cols = ((r.w - gutter - 6) / 4).max(1) as usize;
        let hscroll = ce.col.saturating_sub(max_cols.saturating_sub(4));
        // Mouse click places the caret.
        if pressed && ce.focused && my >= top {
            let row = ce.scroll + ((my - top) / line_h) as usize;
            if row < ce.lines.len() {
                ce.row = row;
                ce.col = ((((mx - r.x - gutter - 2).max(0)) / 4) as usize + hscroll).min(ce.line_len(row));
            }
        }
        for (k, line) in ce.lines.iter().enumerate().skip(ce.scroll).take(rows) {
            let y = top + (k - ce.scroll) as i32 * line_h;
            if ce.error.as_ref().is_some_and(|e| e.0 == k) {
                c.fill_rect(r.x + 1, y - 1, r.w - 2, line_h, 0x5a2020);
            }
            c.text(r.x + 2, y, 1, THEME_DIM, &format!("{:>3}", k + 1));
            draw_highlighted(c, r.x + gutter + 2, y, line, hscroll, max_cols);
            if k == ce.row && ce.focused {
                let cx = r.x + gutter + 2 + (ce.col - hscroll) as i32 * 4 - 1;
                c.fill_rect(cx, y - 1, 1, 7, 0xffffff);
            }
        }
        if let Some((_, e)) = &ce.error {
            let s: String = e.chars().take(((r.w - 6) / 4) as usize).collect();
            c.fill_rect(r.x + 1, r.y + r.h - 9, r.w - 2, 8, 0x5a2020);
            c.text(r.x + 3, r.y + r.h - 8, 1, 0xffb0b0, &s);
        }
        self.code = Some(ce);
        if save {
            self.save_script();
        }
        if close {
            if self.code.as_ref().is_some_and(|c| c.dirty) && !self.code_close_armed {
                self.code_close_armed = true;
                self.console.push("unsaved changes: press CLOSE again to discard".into());
            } else {
                self.code = None;
                self.code_close_armed = false;
            }
        }
    }

    /// Live variable values of the selected node's Rail Script while playing.
    pub(crate) fn live_vars(&mut self, c: &mut Canvas, id: NodeId, mut y: i32) -> i32 {
        if self.play == crate::PlayState::Edit {
            return y;
        }
        let vars = self.scripts.script_vars(id);
        if vars.is_empty() {
            return y;
        }
        let ir = self.lay.inspector;
        c.text(ir.x + 4, y, 1, THEME_DIM, "SCRIPT VARS (LIVE)");
        y += 8;
        for (i, (name, v)) in vars.iter().enumerate() {
            match v {
                rail_script::Value::Num(n) => {
                    let mut f = *n as f32;
                    let label = name.to_uppercase();
                    if self.ui.drag_f32(c, 5000 + i as u32, Rect::new(ir.x + 4, y, ir.w - 8, 8), &label, &mut f, 0.05) {
                        self.scripts.set_script_var(id, name, rail_script::Value::Num(f as f64));
                    }
                }
                rail_script::Value::Bool(b) => {
                    let mut b2 = *b;
                    if self.ui.checkbox(c, 5000 + i as u32, Rect::new(ir.x + 4, y, ir.w - 8, 8), &name.to_uppercase(), &mut b2) {
                        self.scripts.set_script_var(id, name, rail_script::Value::Bool(b2));
                    }
                }
                other => {
                    let s: String = format!("{} = {}", name.to_uppercase(), other).chars().take(32).collect();
                    c.text(ir.x + 4, y + 1, 1, THEME_TEXT, &s);
                }
            }
            y += 9;
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_edit_operations_and_errors() {
        let mut ce = CodeEdit::new("a.rail", "fn process(dt) {\n}");
        ce.row = 0;
        ce.col = 16;
        ce.newline();
        assert_eq!(ce.lines[1], "    ");
        for ch in "set_pos(1)".chars() {
            ce.insert(ch);
        }
        assert!(ce.check(), "compiles (types are checked at run time)");
        for ch in " +".chars() {
            ce.insert(ch);
        }
        assert!(!ce.check());
        assert_eq!(ce.error.as_ref().unwrap().0, 2, "error points at line 3 (index 2): {:?}", ce.error);
        ce.backspace();
        ce.backspace();
        ce.move_by(0, -100);
        ce.col = 0;
        ce.backspace(); // join with the previous line
        assert_eq!(ce.lines.len(), 2);
        ce.move_by(1, 0);
        ce.delete();
        assert!(ce.dirty);
    }
}
