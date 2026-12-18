//! The color picker popup (opened by clicking a color property):
//! saturation/value square, hue and alpha bars, hex text, RGB and HSV
//! number fields, an eyedropper that picks any color on screen, recently
//! used colors, and the project palette (named swatches saved in the
//! project, with add, rename, update and remove).

use crate::{icons, theme};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use rail_editor_model::color::{Palette, RecentColors, Rgba};

/// Which property the picker edits.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorTarget {
    /// A node's own color (mesh tint, sprite color, light color).
    Node(rail_scene::NodeId),
    /// An exported Color variable of the node's script.
    Export(rail_scene::NodeId, String),
}

pub struct ColorPopup {
    pub target: ColorTarget,
    /// Working color as HSV, so the hue stays put on greys.
    pub hsv: [f32; 3],
    pub alpha: f32,
    pub has_alpha: bool,
    /// The color when the picker opened (shown for comparison).
    pub start: Rgba,
    pub hex: String,
    /// Where the swatch is, to place the popup next to it.
    pub anchor: Pos2,
    /// The row was drawn this frame (the popup closes when it disappears).
    pub seen: bool,
    pub new_swatch: String,
    pub renaming: Option<(usize, String)>,
}

impl ColorPopup {
    pub fn new(target: ColorTarget, c: Rgba, has_alpha: bool, anchor: Pos2) -> ColorPopup {
        ColorPopup { target, hsv: c.to_hsv(), alpha: c.a, has_alpha, start: c, hex: c.to_hex(), anchor, seen: true, new_swatch: String::new(), renaming: None }
    }

    pub fn color(&self) -> Rgba {
        Rgba::from_hsv(self.hsv[0], self.hsv[1], self.hsv[2], if self.has_alpha { self.alpha } else { 1.0 })
    }

    pub fn set(&mut self, c: Rgba) {
        let [h, s, v] = c.to_hsv();
        // Keep the hue when the new color is grey, and the saturation when black.
        self.hsv = [if s < 1e-4 || v < 1e-4 { self.hsv[0] } else { h }, if v < 1e-4 { self.hsv[1] } else { s }, v];
        self.alpha = c.a;
        self.hex = self.color().to_hex();
    }
}

/// Eyedropper: waiting for a click, then for the screenshot of that frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eyedrop {
    Waiting,
    Shot(Pos2),
}

/// Result of one frame of the picker.
#[derive(Default)]
pub struct PickerOut {
    /// The color changed (apply it to the property).
    pub color: Option<Rgba>,
    /// A drag or a typed value finished: end the undo step.
    pub finished: bool,
    pub close: bool,
    /// Something in the project palette changed: save the project.
    pub palette_changed: bool,
}

pub fn c32(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.to_u8();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn checker(painter: &egui::Painter, rect: Rect) {
    let s = 6.0;
    painter.rect_filled(rect, 2.0, Color32::from_gray(200));
    let (nx, ny) = ((rect.width() / s).ceil() as i32, (rect.height() / s).ceil() as i32);
    for y in 0..ny {
        for x in 0..nx {
            if (x + y) % 2 == 0 {
                let r = Rect::from_min_size(rect.min + Vec2::new(x as f32 * s, y as f32 * s), Vec2::splat(s)).intersect(rect);
                painter.rect_filled(r, 0.0, Color32::from_gray(140));
            }
        }
    }
}

/// A color swatch button (with a checkerboard behind transparent colors).
pub fn swatch(ui: &mut egui::Ui, c: Rgba, size: Vec2, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    if c.a < 0.999 {
        checker(p, rect);
    }
    p.rect_filled(rect, 3.0, c32(c));
    let stroke = if selected || resp.hovered() { Stroke::new(2.0_f32, theme::accent()) } else { Stroke::new(1.0_f32, theme::border()) };
    p.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Inside);
    resp
}

/// Draw the picker window. `palette` is the open project's palette (None
/// when no project is open).
pub fn picker(ctx: &egui::Context, st: &mut ColorPopup, recent: &RecentColors, palette: Option<&mut Palette>, eyedrop: &mut Option<Eyedrop>) -> PickerOut {
    let mut out = PickerOut::default();
    let mut open = true;
    egui::Window::new(format!("{}  Pick a Color", icons::PALETTE))
        .id(egui::Id::new("color_picker_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::RIGHT_TOP)
        .default_pos(st.anchor - Vec2::new(12.0, 0.0))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            let w = 236.0;
            // ---- saturation / value square
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 160.0), Sense::click_and_drag());
            let mut mesh = egui::Mesh::default();
            let n = 12;
            for yi in 0..=n {
                for xi in 0..=n {
                    let (sx, vy) = (xi as f32 / n as f32, yi as f32 / n as f32);
                    let col = c32(Rgba::from_hsv(st.hsv[0], sx, 1.0 - vy, 1.0));
                    mesh.colored_vertex(rect.min + Vec2::new(sx * rect.width(), vy * rect.height()), col);
                }
            }
            for yi in 0..n {
                for xi in 0..n {
                    let i = (yi * (n + 1) + xi) as u32;
                    let j = i + (n + 1) as u32;
                    mesh.add_triangle(i, i + 1, j);
                    mesh.add_triangle(i + 1, j + 1, j);
                }
            }
            ui.painter().add(egui::Shape::mesh(mesh));
            let knob = rect.min + Vec2::new(st.hsv[1] * rect.width(), (1.0 - st.hsv[2]) * rect.height());
            ui.painter().circle_stroke(knob, 6.0, Stroke::new(2.0_f32, Color32::WHITE));
            ui.painter().circle_stroke(knob, 7.5, Stroke::new(1.0_f32, Color32::BLACK));
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
                st.hsv[1] = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                st.hsv[2] = 1.0 - ((p.y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
                out.color = Some(st.color());
            }
            if resp.drag_stopped() || resp.clicked() {
                out.finished = true;
            }
            resp.on_hover_text("Saturation (left to right) and brightness (bottom to top). Drag to pick.");

            // ---- hue bar
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 16.0), Sense::click_and_drag());
            let mut mesh = egui::Mesh::default();
            let segs = 24;
            for i in 0..=segs {
                let t = i as f32 / segs as f32;
                let col = c32(Rgba::from_hsv(t, 1.0, 1.0, 1.0));
                mesh.colored_vertex(Pos2::new(rect.min.x + t * rect.width(), rect.min.y), col);
                mesh.colored_vertex(Pos2::new(rect.min.x + t * rect.width(), rect.max.y), col);
            }
            for i in 0..segs as u32 {
                mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
                mesh.add_triangle(2 * i + 1, 2 * i + 3, 2 * i + 2);
            }
            ui.painter().add(egui::Shape::mesh(mesh));
            let x = rect.min.x + st.hsv[0] * rect.width();
            ui.painter().rect_stroke(Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(5.0, rect.height() + 4.0)), 2.0, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Middle);
            if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
                st.hsv[0] = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 0.9999);
                out.color = Some(st.color());
            }
            if resp.drag_stopped() || resp.clicked() {
                out.finished = true;
            }
            resp.on_hover_text("Hue: drag to pick the color family.");

            // ---- alpha bar
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 16.0), if st.has_alpha { Sense::click_and_drag() } else { Sense::hover() });
            checker(ui.painter(), rect);
            let base = Rgba::from_hsv(st.hsv[0], st.hsv[1], st.hsv[2], 1.0);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(rect.left_top(), c32(Rgba { a: 0.0, ..base }));
            mesh.colored_vertex(rect.left_bottom(), c32(Rgba { a: 0.0, ..base }));
            mesh.colored_vertex(rect.right_top(), c32(base));
            mesh.colored_vertex(rect.right_bottom(), c32(base));
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 3, 2);
            ui.painter().add(egui::Shape::mesh(mesh));
            if st.has_alpha {
                let x = rect.min.x + st.alpha * rect.width();
                ui.painter().rect_stroke(Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(5.0, rect.height() + 4.0)), 2.0, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Middle);
                if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
                    st.alpha = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                    out.color = Some(st.color());
                }
                if resp.drag_stopped() || resp.clicked() {
                    out.finished = true;
                }
                resp.on_hover_text("Alpha (transparency): left is see-through, right is solid.");
            } else {
                ui.painter().rect_filled(rect, 2.0, theme::panel().gamma_multiply(0.75));
                resp.on_hover_text("This property has no transparency.");
            }

            // ---- before / after, hex, eyedropper
            ui.horizontal(|ui| {
                if swatch(ui, st.start, Vec2::new(26.0, 22.0), false).on_hover_text("The color before you opened the picker. Click to go back to it.").clicked() {
                    st.set(st.start);
                    out.color = Some(st.color());
                    out.finished = true;
                }
                swatch(ui, st.color(), Vec2::new(26.0, 22.0), false).on_hover_text("The new color.");
                ui.label("Hex");
                let r = ui.add(egui::TextEdit::singleline(&mut st.hex).desired_width(86.0).font(egui::TextStyle::Monospace)).on_hover_text("Type a color like #FFA11F (or #FFA11F80 with transparency) and press Enter.");
                if r.lost_focus() {
                    match Rgba::parse_hex(&st.hex) {
                        Some(c) => {
                            st.set(c);
                            out.color = Some(st.color());
                            out.finished = true;
                        }
                        None => st.hex = st.color().to_hex(),
                    }
                } else if !r.has_focus() {
                    st.hex = st.color().to_hex();
                }
                let active = eyedrop.is_some();
                let r = ui.add(egui::Button::new(icons::EYEDROPPER).selected(active)).on_hover_text("Eyedropper: click anywhere in the editor to take that color. Esc cancels.");
                if r.clicked() {
                    *eyedrop = if active { None } else { Some(Eyedrop::Waiting) };
                }
            });

            // ---- RGB and HSV numbers
            egui::Grid::new("color_numbers").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
                let mut u = st.color().to_u8();
                let mut changed_rgb = false;
                let mut done = false;
                for (i, name) in ["R", "G", "B"].iter().enumerate() {
                    if i == 0 {
                        ui.label(RichText::new("RGB").color(theme::text_dim())).on_hover_text("Red, green and blue, 0 to 255.");
                    }
                    let mut v = u[i] as i32;
                    let r = ui.add(egui::DragValue::new(&mut v).range(0..=255).prefix(format!("{name} "))).on_hover_text(format!("{name}: 0 to 255. Drag or type."));
                    if r.changed() {
                        u[i] = v as u8;
                        changed_rgb = true;
                    }
                    done |= r.drag_stopped() || r.lost_focus();
                }
                ui.end_row();
                if changed_rgb {
                    st.set(Rgba::from_u8(u));
                    out.color = Some(st.color());
                }
                ui.label(RichText::new("HSV").color(theme::text_dim())).on_hover_text("Hue in degrees, saturation and value in percent.");
                let mut h = (st.hsv[0] * 360.0) as f64;
                let mut s = (st.hsv[1] * 100.0) as f64;
                let mut v = (st.hsv[2] * 100.0) as f64;
                let rh = ui.add(egui::DragValue::new(&mut h).range(0.0..=359.9).max_decimals(0).prefix("H ").suffix("°"));
                let rs = ui.add(egui::DragValue::new(&mut s).range(0.0..=100.0).max_decimals(0).prefix("S ").suffix("%"));
                let rv = ui.add(egui::DragValue::new(&mut v).range(0.0..=100.0).max_decimals(0).prefix("V ").suffix("%"));
                if rh.changed() || rs.changed() || rv.changed() {
                    st.hsv = [(h / 360.0) as f32, (s / 100.0) as f32, (v / 100.0) as f32];
                    out.color = Some(st.color());
                }
                for r in [&rh, &rs, &rv] {
                    done |= r.drag_stopped() || r.lost_focus();
                }
                ui.end_row();
                out.finished |= done;
            });

            // ---- recent colors
            if !recent.colors.is_empty() {
                ui.label(RichText::new("Recent").color(theme::text_dim()));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    for c in &recent.colors {
                        if swatch(ui, *c, Vec2::splat(18.0), c.same_as(st.color())).on_hover_text(c.to_hex()).clicked() {
                            st.set(*c);
                            out.color = Some(st.color());
                            out.finished = true;
                        }
                    }
                });
            }

            // ---- project palette
            ui.separator();
            ui.label(RichText::new(format!("{}  Project Palette", icons::PALETTE)).family(theme::bold())).on_hover_text("Colors saved with this project. Click a swatch to use it; right-click to rename, update or remove it.");
            match palette {
                None => {
                    ui.label(RichText::new("Open a project to keep a palette.").color(theme::text_dim()));
                }
                Some(p) => {
                    if p.swatches.is_empty() {
                        ui.label(RichText::new("No colors yet. Give the current color a name and click Add.").color(theme::text_dim()));
                    }
                    let mut remove = None;
                    let mut update = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                        for (i, s) in p.swatches.iter().enumerate() {
                            let r = swatch(ui, s.color, Vec2::splat(22.0), s.color.same_as(st.color())).on_hover_text(format!("{}  {}", s.name, s.color.to_hex()));
                            if r.clicked() {
                                st.set(s.color);
                                out.color = Some(st.color());
                                out.finished = true;
                            }
                            r.context_menu(|ui| {
                                ui.label(RichText::new(&s.name).family(theme::bold()));
                                if ui.button(format!("{}  Rename…", icons::RENAME)).clicked() {
                                    st.renaming = Some((i, s.name.clone()));
                                    ui.close_menu();
                                }
                                if ui.button(format!("{}  Set to Current Color", icons::PALETTE)).clicked() {
                                    update = Some(i);
                                    ui.close_menu();
                                }
                                if ui.button(format!("{}  Remove", icons::DELETE)).clicked() {
                                    remove = Some(i);
                                    ui.close_menu();
                                }
                            });
                        }
                    });
                    if let Some(i) = update {
                        p.set_color(i, st.color());
                        out.palette_changed = true;
                    }
                    if let Some(i) = remove {
                        p.remove(i);
                        out.palette_changed = true;
                    }
                    let mut finish_rename = None;
                    if let Some((i, name)) = &mut st.renaming {
                        ui.horizontal(|ui| {
                            ui.label("Name");
                            let r = ui.add(egui::TextEdit::singleline(name).desired_width(130.0));
                            r.request_focus();
                            if r.lost_focus() || ui.button("OK").clicked() {
                                finish_rename = Some((*i, name.clone()));
                            }
                        });
                    }
                    if let Some((i, name)) = finish_rename {
                        p.rename(i, &name);
                        st.renaming = None;
                        out.palette_changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut st.new_swatch).hint_text("Name, e.g. Brand Red").desired_width(132.0)).on_hover_text("Name for the new swatch.");
                        if ui.button(format!("{}  Add", icons::ADD)).on_hover_text("Save the current color in the project palette.").clicked() {
                            let name = if st.new_swatch.trim().is_empty() { "Color".to_string() } else { st.new_swatch.clone() };
                            p.add(&name, st.color());
                            st.new_swatch.clear();
                            out.palette_changed = true;
                        }
                    });
                }
            }
        });
    if !open {
        out.close = true;
    }
    out
}

/// Eyedropper overlay: eats the next click, then asks egui for a screenshot
/// and reads the pixel under the click. Returns a color once it has one.
pub fn eyedropper(ctx: &egui::Context, state: &mut Option<Eyedrop>) -> Option<Rgba> {
    let st = (*state)?;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *state = None;
        return None;
    }
    match st {
        Eyedrop::Waiting => {
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("eyedropper_overlay")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
                let resp = ui.allocate_rect(screen, Sense::click());
                ctx.set_cursor_icon(egui::CursorIcon::Cell);
                if let Some(p) = ctx.pointer_hover_pos() {
                    ui.painter().text(p + Vec2::new(14.0, 14.0), egui::Align2::LEFT_TOP, "Click to take this color (Esc cancels)", egui::FontId::proportional(13.0), theme::text());
                }
                if resp.clicked() {
                    if let Some(p) = resp.interact_pointer_pos() {
                        *state = Some(Eyedrop::Shot(p));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
                    }
                }
            });
            None
        }
        Eyedrop::Shot(p) => {
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            })?;
            *state = None;
            let ppp = ctx.pixels_per_point();
            let (x, y) = ((p.x * ppp) as usize, (p.y * ppp) as usize);
            let [w, h] = image.size;
            if x >= w || y >= h {
                return None;
            }
            let px = image.pixels[y * w + x];
            Some(Rgba::from_u8([px.r(), px.g(), px.b(), 255]))
        }
    }
}
