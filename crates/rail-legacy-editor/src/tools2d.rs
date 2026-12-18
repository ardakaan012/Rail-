//! 2D tools: a side view on the XY plane for 2D scenes (Sprite2D nodes are
//! drawn as rectangles and moved with the gizmo), and a tile painter for
//! `GridMap` nodes (pen, fill, erase, resize) that edits the node's data.

use crate::Editor;
use rail_assets::Value;
use rail_input::Key;
use rail_math::{Mat4, Vec3};
use rail_scene::{NodeId, NodeKind};
use rail_ui::widgets::{Rect, THEME_ACTIVE, THEME_DIM, THEME_TEXT};
use rail_ui::Canvas;

/// Tile painter tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    Pen,
    Fill,
    Erase,
}

/// Colour used to show a tile character.
pub fn tile_color(ch: u8) -> u32 {
    match ch {
        b'#' => 0x8a8d93,
        b'.' => 0x2a2f36,
        b'h' => 0x6c7480,
        b'c' | b'C' => 0x9a6a3a,
        b'p' => 0xb0b4ba,
        b'd' => 0x40464f,
        b'R' => 0x7a6a50,
        b'T' => 0x5f6a7a,
        b'P' => 0x40c060,
        b'E' => 0xd04040,
        b'L' => 0xe0c040,
        b'M' => 0x40a0e0,
        b'X' => 0x30e0a0,
        b'^' => 0xe08080,
        _ => 0x8060c0 ^ ((ch as u32) * 0x1f3d) & 0x7f7f7f,
    }
}

impl Editor {
    /// GridMap rows of a node, if it has `data: GridMap(rows: [..])`.
    pub fn grid_rows(&self, id: NodeId) -> Option<Vec<Vec<u8>>> {
        let d = self.data.iter().find(|(n, _)| *n == id).map(|(_, v)| v)?;
        if d.name() != Some("GridMap") {
            return None;
        }
        Some(d.get("rows")?.items().iter().filter_map(|r| r.as_str()).map(|r| r.as_bytes().to_vec()).collect())
    }

    fn set_grid_rows(&mut self, id: NodeId, rows: &[Vec<u8>]) {
        let Some(slot) = self.data.iter_mut().find(|(n, _)| *n == id) else { return };
        let list = Value::List(rows.iter().map(|r| Value::Str(String::from_utf8_lossy(r).into_owned())).collect());
        if let Value::Struct(_, fields) = &mut slot.1 {
            match fields.iter_mut().find(|(k, _)| k == "rows") {
                Some(f) => f.1 = list,
                None => fields.push(("rows".into(), list)),
            }
        }
        self.dirty = true;
    }

    /// Paint one cell (pen / erase) or flood-fill from it.
    pub fn paint_cell(&mut self, id: NodeId, x: usize, y: usize) -> bool {
        let Some(mut rows) = self.grid_rows(id) else { return false };
        if y >= rows.len() || x >= rows[y].len() {
            return false;
        }
        let ch = if self.brush == Brush::Erase { b'.' } else { self.brush_char };
        match self.brush {
            Brush::Pen | Brush::Erase => {
                if rows[y][x] == ch {
                    return false;
                }
                rows[y][x] = ch;
            }
            Brush::Fill => {
                let from = rows[y][x];
                if from == ch {
                    return false;
                }
                let mut stack = vec![(x, y)];
                while let Some((cx, cy)) = stack.pop() {
                    if rows[cy][cx] != from {
                        continue;
                    }
                    rows[cy][cx] = ch;
                    if cx > 0 {
                        stack.push((cx - 1, cy));
                    }
                    if cy > 0 {
                        stack.push((cx, cy - 1));
                    }
                    if cx + 1 < rows[cy].len() {
                        stack.push((cx + 1, cy));
                    }
                    if cy + 1 < rows.len() && cx < rows[cy + 1].len() {
                        stack.push((cx, cy + 1));
                    }
                }
            }
        }
        self.set_grid_rows(id, &rows);
        true
    }

    /// Grow / shrink the map (new cells are floor).
    pub fn resize_grid(&mut self, id: NodeId, dw: i32, dh: i32) -> bool {
        let Some(mut rows) = self.grid_rows(id) else { return false };
        let w = rows.iter().map(Vec::len).max().unwrap_or(0) as i32;
        let (nw, nh) = ((w + dw).max(1) as usize, (rows.len() as i32 + dh).max(1) as usize);
        self.push_undo();
        rows.resize(nh, vec![b'.'; nw]);
        for r in rows.iter_mut() {
            r.resize(nw, b'.');
        }
        self.set_grid_rows(id, &rows);
        true
    }

    /// Camera for the 2D view: looks down -Z at the XY plane with a very
    /// narrow lens (near-orthographic, same rasterizer path as 3D).
    pub(crate) fn camera_2d(&self, aspect: f32) -> (Mat4, Mat4) {
        let half_h = (self.cam.2 * 0.5).max(0.5);
        let fov = 0.1f32;
        let d = half_h / (fov * 0.5).tan();
        let t = self.cam.3;
        let eye = Vec3::new(t.x, t.y, t.z + d);
        (Mat4::look_at_rh(eye, Vec3::new(t.x, t.y, t.z), Vec3::Y), Mat4::perspective_rh(fov, aspect, d * 0.5, d * 2.0))
    }

    /// Pan (right drag) and zoom (wheel) in the 2D view.
    pub(crate) fn controls_2d(&mut self) {
        let over = self.lay.viewport.contains(self.ui.input.mx, self.ui.input.my) && !self.ui.over_ui;
        if over && self.raw.wheel != 0.0 {
            self.cam.2 = (self.cam.2 * 0.85f32.powf(self.raw.wheel)).clamp(1.0, 500.0);
        }
        if self.raw.is_down(Key::MouseRight) && over {
            let k = self.cam.2 / self.lay.viewport.h.max(1) as f32 * (self.lay.w as f32 / 640.0);
            self.cam.3.x -= self.raw.mouse_dx * k;
            self.cam.3.y += self.raw.mouse_dy * k;
        }
    }

    /// Sprite2D nodes as rectangles in the 2D view.
    pub(crate) fn draw_sprites_2d(&self, c: &mut Canvas) {
        for &id in self.tree.ordered() {
            let (Some(n), Some(m)) = (self.tree.get(id), self.tree.global(id)) else { continue };
            if let NodeKind::Sprite2D { size, color, .. } = n.kind {
                if !n.visible {
                    continue;
                }
                let a = self.project(m.transform_point(Vec3::new(-size.x * 0.5, -size.y * 0.5, 0.0)));
                let b = self.project(m.transform_point(Vec3::new(size.x * 0.5, size.y * 0.5, 0.0)));
                if let (Some(a), Some(b)) = (a, b) {
                    let (x0, x1) = (a.0.min(b.0) as i32, a.0.max(b.0) as i32);
                    let (y0, y1) = (a.1.min(b.1) as i32, a.1.max(b.1) as i32);
                    let col = ((color.x.clamp(0.0, 1.0) * 255.0) as u32) << 16 | ((color.y.clamp(0.0, 1.0) * 255.0) as u32) << 8 | (color.z.clamp(0.0, 1.0) * 255.0) as u32;
                    c.fill_rect(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1), col);
                    if self.is_selected(id) {
                        c.rect_outline(x0 - 1, y0 - 1, x1 - x0 + 2, y1 - y0 + 2, 0xffd040);
                    }
                }
            }
        }
    }

    /// Tile painter view over the viewport for the selected GridMap node.
    pub(crate) fn paint_panel(&mut self, c: &mut Canvas) {
        let Some(id) = self.paint_node.filter(|n| self.tree.contains(*n)) else {
            self.paint_node = None;
            return;
        };
        let Some(rows) = self.grid_rows(id) else {
            self.paint_node = None;
            return;
        };
        let vp = self.lay.viewport;
        let r = Rect::new(vp.x, vp.y, vp.w, vp.h);
        if r.contains(self.ui.input.mx, self.ui.input.my) {
            self.ui.over_ui = true;
        }
        c.fill_rect(r.x, r.y, r.w, r.h, 0x15181c);
        let h = rows.len().max(1);
        let w = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        // Fit the map, then apply the painter's zoom and pan.
        let fit = ((r.w - 20) as f32 / w as f32).min((r.h - 30) as f32 / h as f32).max(1.0);
        let cell = (fit * self.paint_zoom).max(1.0);
        let ox = r.x as f32 + (r.w as f32 - w as f32 * cell) * 0.5 + self.paint_pan.0;
        let oy = r.y as f32 + 14.0 + (r.h as f32 - 30.0 - h as f32 * cell) * 0.5 + self.paint_pan.1;
        for (y, row) in rows.iter().enumerate() {
            for (x, &ch) in row.iter().enumerate() {
                let (px, py) = (ox + x as f32 * cell, oy + y as f32 * cell);
                let (cw, ch_) = (cell.ceil() as i32, cell.ceil() as i32);
                c.fill_rect(px as i32, py as i32, cw, ch_, tile_color(ch));
                if cell >= 6.0 && ch != b'.' && ch != b'#' {
                    c.text(px as i32 + (cw - 3) / 2, py as i32 + (ch_ - 5) / 2, 1, 0x101010, &(ch as char).to_string());
                }
            }
        }
        // Hovered cell + painting with the left button (one undo per stroke).
        let (mx, my) = self.ui.mouse();
        let (fx, fy) = ((mx as f32 - ox) / cell, (my as f32 - oy) / cell);
        let inside = r.contains(mx, my) && my > r.y + 12 && fx >= 0.0 && fy >= 0.0 && (fy as usize) < h && (fx as usize) < rows[fy as usize].len();
        if inside {
            let (cx, cy) = (fx as usize, fy as usize);
            c.rect_outline((ox + cx as f32 * cell) as i32, (oy + cy as f32 * cell) as i32, cell.ceil() as i32, cell.ceil() as i32, 0xffffff);
            if self.ui.pressed() && self.ui.active == 0 {
                self.push_undo();
                self.painting = true;
            }
            if self.painting && self.ui.input.down {
                self.paint_cell(id, cx, cy);
            }
        }
        if !self.ui.input.down {
            self.painting = false;
        }
        // Pan with right drag, zoom with the wheel.
        if r.contains(mx, my) {
            if self.raw.is_down(Key::MouseRight) {
                self.paint_pan.0 += self.raw.mouse_dx * (self.lay.w as f32 / 640.0);
                self.paint_pan.1 += self.raw.mouse_dy * (self.lay.w as f32 / 640.0);
            }
            if self.raw.wheel != 0.0 {
                self.paint_zoom = (self.paint_zoom * 1.15f32.powf(self.raw.wheel)).clamp(0.25, 8.0);
            }
        }
        // Toolbar: tools, palette, size, close.
        c.fill_rect(r.x, r.y, r.w, 12, 0x2c3138);
        let mut x = r.x + 2;
        for (i, (b, l)) in [(Brush::Pen, "PEN"), (Brush::Fill, "FILL"), (Brush::Erase, "ERASE")].iter().enumerate() {
            if self.ui.button(c, 7000 + i as u32, Rect::new(x, r.y + 2, 24, 8), l, self.brush == *b) {
                self.brush = *b;
            }
            x += 26;
        }
        x += 4;
        let mut palette: Vec<u8> = b"#.hcCpdRTPELMX".to_vec();
        for row in &rows {
            for &ch in row {
                if !palette.contains(&ch) {
                    palette.push(ch);
                }
            }
        }
        for (i, &ch) in palette.iter().enumerate() {
            let br = Rect::new(x, r.y + 2, 8, 8);
            c.fill_rect(br.x, br.y, br.w, br.h, tile_color(ch));
            if self.brush_char == ch && self.brush != Brush::Erase {
                c.rect_outline(br.x - 1, br.y - 1, 10, 10, 0xffffff);
            }
            c.text(br.x + 3, br.y + 2, 1, 0x101010, &(ch as char).to_string());
            if self.ui.button_invisible(7100 + i as u32, br) {
                self.brush_char = ch;
                if self.brush == Brush::Erase {
                    self.brush = Brush::Pen;
                }
            }
            x += 10;
        }
        x += 6;
        for (i, (l, dw, dh)) in [("W-", -1, 0), ("W+", 1, 0), ("H-", 0, -1), ("H+", 0, 1)].iter().enumerate() {
            if self.ui.button(c, 7200 + i as u32, Rect::new(x, r.y + 2, 14, 8), l, false) {
                self.resize_grid(id, *dw, *dh);
            }
            x += 16;
        }
        if self.ui.button(c, 7300, Rect::new(r.x + r.w - 32, r.y + 2, 30, 8), "CLOSE", false) {
            self.paint_node = None;
        }
        let info = format!("{w}x{h}  BRUSH '{}'  LMB PAINT  RMB PAN  WHEEL ZOOM", self.brush_char as char);
        c.text(r.x + 3, r.y + r.h - 8, 1, THEME_DIM, &info);
        let _ = (THEME_ACTIVE, THEME_TEXT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_colors_are_distinct_for_common_tiles() {
        let set: Vec<u32> = b"#.hcpPELMX".iter().map(|&c| tile_color(c)).collect();
        for (i, a) in set.iter().enumerate() {
            assert!(!set[i + 1..].contains(a));
        }
    }
}
