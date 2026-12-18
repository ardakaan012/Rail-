//! Immediate-mode widgets on a `Canvas` (buttons, draggable number fields,
//! checkboxes, selectable rows, panels). Ids are caller-chosen `u32`s;
//! state is two ids (hot / active) plus the drag origin. No allocation.

use crate::canvas::{Canvas, TextBuf};
use core::fmt::Write as _;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    /// Split off `w` pixels from the left: (left, rest).
    pub fn cut_left(&self, w: i32) -> (Rect, Rect) {
        (Rect::new(self.x, self.y, w, self.h), Rect::new(self.x + w, self.y, self.w - w, self.h))
    }
}

/// Pointer and keyboard state for one frame, in canvas pixels.
/// Key fields are "pressed this frame" (the app applies key repeat).
#[derive(Clone, Copy, Debug, Default)]
pub struct UiInput {
    pub mx: i32,
    pub my: i32,
    pub down: bool,
    pub right_down: bool,
    /// Text typed this frame.
    pub text: [char; 16],
    pub text_len: u8,
    pub backspace: bool,
    pub delete: bool,
    pub enter: bool,
    pub escape: bool,
    pub left: bool,
    pub right: bool,
    pub home: bool,
    pub end: bool,
}

impl UiInput {
    pub fn with_text(mut self, t: &[char]) -> Self {
        let n = t.len().min(16);
        self.text[..n].copy_from_slice(&t[..n]);
        self.text_len = n as u8;
        self
    }
}

pub const THEME_BG: u32 = 0x1c1f24;
pub const THEME_PANEL: u32 = 0x262a31;
pub const THEME_ITEM: u32 = 0x343a44;
pub const THEME_HOT: u32 = 0x46505e;
pub const THEME_ACTIVE: u32 = 0x3c6eb4;
pub const THEME_TEXT: u32 = 0xd8dce2;
pub const THEME_DIM: u32 = 0x8a929e;

#[derive(Default)]
pub struct Ui {
    pub input: UiInput,
    prev_down: bool,
    prev_right: bool,
    /// Widget under the pointer last frame / now.
    pub hot: u32,
    /// Widget being pressed or dragged (0 = none).
    pub active: u32,
    drag_x: i32,
    drag_y: i32,
    drag_start: f32,
    activated: u32,
    released: u32,
    /// Set when the pointer is over any widget or panel this frame; the app
    /// uses it to keep viewport clicks from passing through the UI.
    pub over_ui: bool,
    /// Pointer moved more than 2 px since the active press.
    drag_moved: bool,
    /// Text field with keyboard focus (0 = none) and its edit buffer.
    focus: u32,
    edit: String,
    caret: usize,
    /// Focus taken this frame (a click elsewhere must not drop it again).
    focus_new: bool,
}

impl Ui {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a frame with fresh pointer state.
    pub fn begin(&mut self, input: UiInput) {
        self.prev_down = self.input.down;
        self.prev_right = self.input.right_down;
        self.input = input;
        self.activated = 0;
        self.released = 0;
        self.over_ui = false;
        self.focus_new = false;
        if self.active != 0 && ((input.mx - self.drag_x).abs() > 2 || (input.my - self.drag_y).abs() > 2) {
            self.drag_moved = true;
        }
        if !input.down && self.active != 0 {
            self.released = self.active;
            self.active = 0;
        }
    }

    pub fn pressed(&self) -> bool {
        self.input.down && !self.prev_down
    }
    pub fn right_pressed(&self) -> bool {
        self.input.right_down && !self.prev_right
    }
    pub fn mouse(&self) -> (i32, i32) {
        (self.input.mx, self.input.my)
    }
    /// Pointer travel since the current drag started.
    pub fn drag_delta(&self) -> (i32, i32) {
        (self.input.mx - self.drag_x, self.input.my - self.drag_y)
    }
    /// Id that became active this frame (start of a press / drag).
    pub fn activated(&self) -> u32 {
        self.activated
    }
    /// Id that stopped being active this frame.
    pub fn released(&self) -> u32 {
        self.released
    }

    fn interact(&mut self, id: u32, r: Rect) -> bool {
        let over = r.contains(self.input.mx, self.input.my);
        if over {
            self.hot = id;
            self.over_ui = true;
            if self.pressed() && self.active == 0 {
                self.active = id;
                self.activated = id;
                self.drag_x = self.input.mx;
                self.drag_y = self.input.my;
                self.drag_moved = false;
            }
        }
        over
    }

    /// True while a text field has keyboard focus (apps should not treat
    /// keys as shortcuts then).
    pub fn typing(&self) -> bool {
        self.focus != 0
    }

    /// Does text field `id` have keyboard focus?
    pub fn focused(&self, id: u32) -> bool {
        self.focus == id
    }

    /// Was the last released press a click (no drag)?
    pub fn was_click(&self, id: u32) -> bool {
        self.released == id && !self.drag_moved
    }

    fn start_edit(&mut self, id: u32, text: &str) {
        self.focus = id;
        self.focus_new = true;
        self.edit.clear();
        self.edit.push_str(text);
        self.caret = self.edit.chars().count();
    }

    /// Apply this frame's keys to the focused buffer. Returns Some(true) on
    /// commit (Enter or click elsewhere), Some(false) on cancel (Escape).
    fn edit_keys(&mut self, r: Rect) -> Option<bool> {
        let inp = self.input;
        let byte = |s: &String, ci: usize| s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len());
        for &ch in &inp.text[..inp.text_len as usize] {
            if self.edit.chars().count() < 120 {
                let b = byte(&self.edit, self.caret);
                self.edit.insert(b, ch);
                self.caret += 1;
            }
        }
        let n = self.edit.chars().count();
        if inp.backspace && self.caret > 0 {
            let b = byte(&self.edit, self.caret - 1);
            self.edit.remove(b);
            self.caret -= 1;
        }
        if inp.delete && self.caret < n {
            let b = byte(&self.edit, self.caret);
            self.edit.remove(b);
        }
        let n = self.edit.chars().count();
        if inp.left {
            self.caret = self.caret.saturating_sub(1);
        }
        if inp.right {
            self.caret = (self.caret + 1).min(n);
        }
        if inp.home {
            self.caret = 0;
        }
        if inp.end {
            self.caret = n;
        }
        if inp.escape {
            return Some(false);
        }
        if inp.enter || (self.pressed() && !self.focus_new && !r.contains(inp.mx, inp.my)) {
            return Some(true);
        }
        None
    }

    fn draw_edit(&self, c: &mut Canvas, r: Rect) {
        c.fill_rect(r.x, r.y, r.w, r.h, THEME_BG);
        c.rect_outline(r.x, r.y, r.w, r.h, THEME_ACTIVE);
        // Show the tail when the text is wider than the field.
        let max_chars = ((r.w - 4) / 4).max(1) as usize;
        let n = self.edit.chars().count();
        let skip = n.saturating_sub(max_chars).min(self.caret);
        let shown: TextBuf<128> = {
            let mut t = TextBuf::<128>::new();
            for ch in self.edit.chars().skip(skip).take(max_chars) {
                let _ = t.write_char(ch);
            }
            t
        };
        let ty = r.y + (r.h - 5) / 2;
        c.text(r.x + 2, ty, 1, THEME_TEXT, shown.as_str());
        let cx = r.x + 2 + (self.caret - skip) as i32 * 4;
        c.fill_rect(cx - 1, ty - 1, 1, 7, THEME_TEXT);
    }

    /// Single-line text field. Click to edit; Enter or a click elsewhere
    /// commits (returns the new text), Escape cancels.
    pub fn text_field(&mut self, c: &mut Canvas, id: u32, r: Rect, current: &str) -> Option<String> {
        let over = self.interact(id, r);
        if self.focus != id && self.released == id && over {
            self.start_edit(id, current);
        }
        if self.focus == id {
            self.over_ui |= over;
            match self.edit_keys(r) {
                Some(commit) => {
                    self.focus = 0;
                    if commit {
                        return Some(self.edit.clone());
                    }
                }
                None => {
                    self.draw_edit(c, r);
                    return None;
                }
            }
        }
        c.fill_rect(r.x, r.y, r.w, r.h, if over { THEME_HOT } else { THEME_ITEM });
        let max_chars = ((r.w - 4) / 4).max(1) as usize;
        let mut t = TextBuf::<128>::new();
        for ch in current.chars().take(max_chars) {
            let _ = t.write_char(ch);
        }
        c.text(r.x + 2, r.y + (r.h - 5) / 2, 1, THEME_TEXT, t.as_str());
        None
    }

    /// Claim a free-form area (e.g. a viewport) for dragging with `id`.
    pub fn area(&mut self, id: u32, r: Rect) -> bool {
        let over = r.contains(self.input.mx, self.input.my);
        if over && self.pressed() && self.active == 0 {
            self.active = id;
            self.activated = id;
            self.drag_x = self.input.mx;
            self.drag_y = self.input.my;
        }
        over
    }

    /// Mark a panel's area as UI (blocks viewport input) and draw it.
    pub fn panel(&mut self, c: &mut Canvas, r: Rect, title: &str) {
        if r.contains(self.input.mx, self.input.my) {
            self.over_ui = true;
        }
        c.fill_rect(r.x, r.y, r.w, r.h, THEME_PANEL);
        if !title.is_empty() {
            c.fill_rect(r.x, r.y, r.w, 9, THEME_ITEM);
            c.text(r.x + 3, r.y + 2, 1, THEME_DIM, title);
        }
    }

    /// Click button; `on` draws it highlighted (toggles, tabs).
    pub fn button(&mut self, c: &mut Canvas, id: u32, r: Rect, label: &str, on: bool) -> bool {
        let over = self.interact(id, r);
        let col = if self.active == id || on { THEME_ACTIVE } else if over { THEME_HOT } else { THEME_ITEM };
        c.fill_rect(r.x, r.y, r.w, r.h, col);
        let tw = Canvas::text_width(label, 1);
        c.text(r.x + (r.w - tw) / 2, r.y + (r.h - 5) / 2, 1, THEME_TEXT, label);
        self.released == id && over
    }

    /// Click area with no drawing (custom-drawn widgets).
    pub fn button_invisible(&mut self, id: u32, r: Rect) -> bool {
        let over = self.interact(id, r);
        self.released == id && over
    }

    /// Selectable row (tree views, lists). Returns true when clicked.
    pub fn row(&mut self, c: &mut Canvas, id: u32, r: Rect, indent: i32, label: &str, selected: bool) -> bool {
        let over = self.interact(id, r);
        if selected {
            c.fill_rect(r.x, r.y, r.w, r.h, THEME_ACTIVE);
        } else if over {
            c.fill_rect(r.x, r.y, r.w, r.h, THEME_HOT);
        }
        c.text(r.x + 2 + indent, r.y + (r.h - 5) / 2, 1, THEME_TEXT, label);
        self.activated == id
    }

    /// Number field: drag horizontally to change (`speed` per pixel).
    /// Returns true while the value changes.
    pub fn drag_f32(&mut self, c: &mut Canvas, id: u32, r: Rect, label: &str, v: &mut f32, speed: f32) -> bool {
        let (lr, vr) = r.cut_left(Canvas::text_width(label, 1) + 4);
        if self.focus == id {
            c.text(lr.x, lr.y + (lr.h - 5) / 2, 1, THEME_DIM, label);
            let over = vr.contains(self.input.mx, self.input.my);
            self.over_ui |= over;
            match self.edit_keys(vr) {
                Some(commit) => {
                    self.focus = 0;
                    if commit {
                        if let Ok(n) = self.edit.trim().replace(',', ".").parse::<f32>() {
                            if n.is_finite() && n != *v {
                                *v = n;
                                return true;
                            }
                        }
                    }
                }
                None => {
                    self.draw_edit(c, vr);
                    return false;
                }
            }
        }
        let over = self.interact(id, r);
        if self.was_click(id) && over {
            let mut t = TextBuf::<24>::new();
            let _ = write!(t, "{}", v);
            let text = t.as_str().to_string();
            self.start_edit(id, &text);
        }
        if self.activated == id {
            self.drag_start = *v;
        }
        let mut changed = false;
        if self.active == id {
            let nv = self.drag_start + (self.input.mx - self.drag_x) as f32 * speed;
            if nv != *v {
                *v = nv;
                changed = true;
            }
        }
        c.text(lr.x, lr.y + (lr.h - 5) / 2, 1, THEME_DIM, label);
        let col = if self.active == id { THEME_ACTIVE } else if over { THEME_HOT } else { THEME_ITEM };
        c.fill_rect(vr.x, vr.y, vr.w, vr.h, col);
        let mut t = TextBuf::<24>::new();
        let _ = write!(t, "{:.3}", v);
        c.text(vr.x + 2, vr.y + (vr.h - 5) / 2, 1, THEME_TEXT, t.as_str());
        changed
    }

    pub fn checkbox(&mut self, c: &mut Canvas, id: u32, r: Rect, label: &str, v: &mut bool) -> bool {
        let over = self.interact(id, r);
        let b = Rect::new(r.x, r.y + (r.h - 7) / 2, 7, 7);
        c.fill_rect(b.x, b.y, b.w, b.h, if over { THEME_HOT } else { THEME_ITEM });
        if *v {
            c.fill_rect(b.x + 2, b.y + 2, 3, 3, THEME_TEXT);
        }
        c.text(r.x + 10, r.y + (r.h - 5) / 2, 1, THEME_TEXT, label);
        if self.released == id && over {
            *v = !*v;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ui: &mut Ui, mx: i32, my: i32, down: bool) {
        ui.begin(UiInput { mx, my, down, ..Default::default() });
    }

    #[test]
    fn button_clicks_on_release_inside() {
        let mut px = vec![0u32; 100 * 50];
        let mut ui = Ui::new();
        let r = Rect::new(10, 10, 30, 10);
        let mut clicks = 0;
        for (x, down) in [(15, false), (15, true), (16, true), (16, false)] {
            frame(&mut ui, x, 12, down);
            let mut c = Canvas::new(&mut px, 100, 50);
            clicks += ui.button(&mut c, 1, r, "OK", false) as u32;
        }
        assert_eq!(clicks, 1);
        // Press inside, release outside: no click.
        for (x, down) in [(15, true), (80, true), (80, false)] {
            frame(&mut ui, x, 12, down);
            let mut c = Canvas::new(&mut px, 100, 50);
            assert!(!ui.button(&mut c, 1, r, "OK", false));
        }
    }

    fn typed(mx: i32, my: i32, t: &str) -> UiInput {
        let chars: Vec<char> = t.chars().collect();
        UiInput { mx, my, ..Default::default() }.with_text(&chars)
    }

    #[test]
    fn text_field_edit_commit_cancel() {
        let mut px = vec![0u32; 200 * 50];
        let mut ui = Ui::new();
        let r = Rect::new(0, 0, 100, 9);
        let mut out = None;
        let mut step = |ui: &mut Ui, inp: UiInput, out: &mut Option<String>| {
            ui.begin(inp);
            let mut c = Canvas::new(&mut px, 200, 50);
            if let Some(s) = ui.text_field(&mut c, 3, r, "box") {
                *out = Some(s);
            }
        };
        step(&mut ui, UiInput { mx: 5, my: 4, down: true, ..Default::default() }, &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, ..Default::default() }, &mut out);
        assert!(ui.typing());
        step(&mut ui, typed(5, 4, "_1é"), &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, backspace: true, ..Default::default() }, &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, home: true, ..Default::default() }, &mut out);
        step(&mut ui, typed(5, 4, "big"), &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, enter: true, ..Default::default() }, &mut out);
        assert_eq!(out.as_deref(), Some("bigbox_1"));
        assert!(!ui.typing());
        // Escape cancels.
        out = None;
        step(&mut ui, UiInput { mx: 5, my: 4, down: true, ..Default::default() }, &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, ..Default::default() }, &mut out);
        step(&mut ui, typed(5, 4, "zz"), &mut out);
        step(&mut ui, UiInput { mx: 5, my: 4, escape: true, ..Default::default() }, &mut out);
        assert_eq!(out, None);
        assert!(!ui.typing());
    }

    #[test]
    fn number_field_click_to_type() {
        let mut px = vec![0u32; 200 * 50];
        let mut ui = Ui::new();
        let r = Rect::new(0, 0, 100, 9);
        let mut v = 1.5f32;
        let mut changed = false;
        for inp in [
            UiInput { mx: 50, my: 4, down: true, ..Default::default() },
            UiInput { mx: 50, my: 4, ..Default::default() },
            UiInput { mx: 50, my: 4, end: true, ..Default::default() },
            UiInput { mx: 50, my: 4, backspace: true, ..Default::default() },
            UiInput { mx: 50, my: 4, backspace: true, ..Default::default() },
            UiInput { mx: 50, my: 4, backspace: true, ..Default::default() },
            typed(50, 4, "-2,25"),
            UiInput { mx: 50, my: 4, enter: true, ..Default::default() },
        ] {
            ui.begin(inp);
            let mut c = Canvas::new(&mut px, 200, 50);
            changed |= ui.drag_f32(&mut c, 9, r, "X", &mut v, 0.1);
        }
        assert!(changed);
        assert_eq!(v, -2.25);
    }

    #[test]
    fn drag_field_and_checkbox() {
        let mut px = vec![0u32; 200 * 50];
        let mut ui = Ui::new();
        let mut v = 1.0f32;
        let r = Rect::new(0, 0, 100, 9);
        for (x, down) in [(50, false), (50, true), (60, true), (70, true), (70, false)] {
            frame(&mut ui, x, 4, down);
            let mut c = Canvas::new(&mut px, 200, 50);
            ui.drag_f32(&mut c, 7, r, "X", &mut v, 0.1);
        }
        assert!((v - 3.0).abs() < 1e-5, "{v}");
        let mut b = false;
        for down in [true, false] {
            frame(&mut ui, 5, 20, down);
            let mut c = Canvas::new(&mut px, 200, 50);
            ui.checkbox(&mut c, 8, Rect::new(0, 16, 60, 9), "ON", &mut b);
        }
        assert!(b);
        assert!(ui.over_ui);
    }
}
