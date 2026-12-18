//! Rules behind the Inspector's property editors, without any UI: units,
//! typed values (with units or simple math), drag speeds for Ctrl (fine) and
//! Shift (coarse), default values for "reset", and bitmask helpers.

use crate::nodes::{initial_kind, NewNode};
use rail_scene::NodeKind;

/// Unit shown after a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    None,
    Meters,
    Degrees,
    Percent,
    Seconds,
    Pixels,
}

impl Unit {
    pub fn suffix(self) -> &'static str {
        match self {
            Unit::None => "",
            Unit::Meters => " m",
            Unit::Degrees => "°",
            Unit::Percent => " %",
            Unit::Seconds => " s",
            Unit::Pixels => " px",
        }
    }

    /// Words a user may type after a number for this unit.
    fn words(self) -> &'static [&'static str] {
        match self {
            Unit::None => &[],
            Unit::Meters => &["m", "meter", "meters"],
            Unit::Degrees => &["°", "deg", "degree", "degrees"],
            Unit::Percent => &["%", "percent"],
            Unit::Seconds => &["s", "sec", "second", "seconds"],
            Unit::Pixels => &["px", "pixel", "pixels"],
        }
    }
}

/// Parse what was typed into a number field: `2`, `1.5 m`, `90°`, `-3e2`,
/// or simple math such as `2*3+1` or `(10 - 4) / 3`.
pub fn parse_number(text: &str, unit: Unit) -> Option<f64> {
    let mut t = text.trim().to_ascii_lowercase();
    for w in unit.words() {
        if let Some(rest) = t.strip_suffix(w) {
            t = rest.trim_end().to_string();
            break;
        }
    }
    let t = t.replace(',', ".");
    let mut p = Expr { s: t.as_bytes(), i: 0 };
    let v = p.sum()?;
    p.ws();
    (p.i == p.s.len() && v.is_finite()).then_some(v)
}

struct Expr<'a> {
    s: &'a [u8],
    i: usize,
}

impl Expr<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat(b'+') {
                v += self.product()?;
            } else if self.eat(b'-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat(b'*') {
                v *= self.unary()?;
            } else if self.eat(b'/') {
                let d = self.unary()?;
                if d == 0.0 {
                    return None;
                }
                v /= d;
            } else {
                return Some(v);
            }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        if self.eat(b'-') {
            return self.unary().map(|v| -v);
        }
        if self.eat(b'+') {
            return self.unary();
        }
        if self.eat(b'(') {
            let v = self.sum()?;
            return self.eat(b')').then_some(v);
        }
        self.ws();
        let start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.i += 1;
        }
        if self.i < self.s.len() && (self.s[self.i] == b'e') && self.i > start {
            let save = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'-') | Some(b'+')) {
                self.i += 1;
            }
            let digits = self.i;
            while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit()) {
                self.i += 1;
            }
            if self.i == digits {
                self.i = save;
            }
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }
}

/// Drag speed for a number field: Ctrl = 10× finer, Shift = 10× coarser.
pub fn scrub_speed(base: f64, fine: bool, coarse: bool) -> f64 {
    let mut s = base;
    if fine {
        s *= 0.1;
    }
    if coarse {
        s *= 10.0;
    }
    s
}

/// Round `v` to the nearest multiple of `step` (step <= 0 leaves it alone).
pub fn snap_to_step(v: f64, step: f64) -> f64 {
    if step > 0.0 {
        (v / step).round() * step
    } else {
        v
    }
}

/// Scale with the "linked" lock on: changing one axis from `old` to `new`
/// scales the other axes by the same factor. An axis at 0 is set directly.
pub fn linked_scale(old: [f32; 3], axis: usize, new: f32) -> [f32; 3] {
    let o = old[axis];
    if o.abs() < 1e-6 {
        let mut out = old;
        out[axis] = new;
        return out;
    }
    let k = new / o;
    [old[0] * k, old[1] * k, old[2] * k]
}

/// The values a fresh node of the same type has (used by "reset to default").
/// Things that identify the node (its mesh, texture, sound, slots) are kept.
pub fn default_kind(kind: &NodeKind) -> NodeKind {
    match *kind {
        NodeKind::MeshInstance { mesh, .. } => match initial_kind(NewNode::MeshInstance3D(crate::Primitive::Box)) {
            NodeKind::MeshInstance { tint, shading, .. } => NodeKind::MeshInstance { mesh, tint, shading },
            k => k,
        },
        NodeKind::Camera { .. } => initial_kind(NewNode::Camera3D),
        NodeKind::Light { range, .. } => initial_kind(if range > 0.0 { NewNode::OmniLight3D } else { NewNode::DirectionalLight3D }),
        NodeKind::Area { .. } => initial_kind(NewNode::Area3D),
        NodeKind::Sprite2D { texture, .. } => match initial_kind(NewNode::Sprite2D) {
            NodeKind::Sprite2D { size, color, .. } => NodeKind::Sprite2D { texture, size, color },
            k => k,
        },
        NodeKind::AudioSource { sound, .. } => match initial_kind(NewNode::AudioSource) {
            NodeKind::AudioSource { volume, .. } => NodeKind::AudioSource { sound, volume },
            k => k,
        },
        k => k,
    }
}

/// Bit `i` of a layer mask (layers are numbered 1..=32 in the UI).
pub fn layer_on(mask: u32, layer: u32) -> bool {
    (1..=32).contains(&layer) && mask & (1 << (layer - 1)) != 0
}

pub fn set_layer(mask: u32, layer: u32, on: bool) -> u32 {
    if !(1..=32).contains(&layer) {
        return mask;
    }
    let bit = 1 << (layer - 1);
    if on {
        mask | bit
    } else {
        mask & !bit
    }
}

/// Text that describes a mask: "All", "None" or "1, 2, 5".
pub fn layers_text(mask: u32) -> String {
    match mask {
        u32::MAX => "All".into(),
        0 => "None".into(),
        m => (1..=32).filter(|l| layer_on(m, *l)).map(|l| l.to_string()).collect::<Vec<_>>().join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::Vec3;

    #[test]
    fn typed_numbers_accept_units_and_math() {
        assert_eq!(parse_number("2", Unit::None), Some(2.0));
        assert_eq!(parse_number(" 1.5 m", Unit::Meters), Some(1.5));
        assert_eq!(parse_number("90°", Unit::Degrees), Some(90.0));
        assert_eq!(parse_number("45 deg", Unit::Degrees), Some(45.0));
        assert_eq!(parse_number("50%", Unit::Percent), Some(50.0));
        assert_eq!(parse_number("2*3+1", Unit::None), Some(7.0));
        assert_eq!(parse_number("(10 - 4) / 3", Unit::None), Some(2.0));
        assert_eq!(parse_number("-3e2", Unit::None), Some(-300.0));
        assert_eq!(parse_number("1,5", Unit::None), Some(1.5));
        assert_eq!(parse_number("--2", Unit::None), Some(2.0));
        for bad in ["", "abc", "2 +", "1/0", "(2", "3 kg"] {
            assert_eq!(parse_number(bad, Unit::Meters), None, "{bad}");
        }
    }

    #[test]
    fn modifiers_change_the_drag_speed() {
        assert_eq!(scrub_speed(1.0, false, false), 1.0);
        assert!((scrub_speed(1.0, true, false) - 0.1).abs() < 1e-12);
        assert_eq!(scrub_speed(1.0, false, true), 10.0);
        assert_eq!(snap_to_step(0.74, 0.5), 0.5);
        assert_eq!(snap_to_step(0.76, 0.5), 1.0);
    }

    #[test]
    fn linked_scale_keeps_proportions() {
        assert_eq!(linked_scale([1.0, 2.0, 4.0], 0, 2.0), [2.0, 4.0, 8.0]);
        assert_eq!(linked_scale([0.0, 2.0, 4.0], 0, 3.0), [3.0, 2.0, 4.0]);
    }

    #[test]
    fn defaults_keep_identity() {
        let k = NodeKind::MeshInstance { mesh: rail_render::MeshHandle(7), tint: Vec3::new(1.0, 0.0, 0.0), shading: rail_render::Shading::Unlit };
        match default_kind(&k) {
            NodeKind::MeshInstance { mesh, tint, shading } => {
                assert_eq!(mesh, rail_render::MeshHandle(7));
                assert_eq!(tint, Vec3::splat(0.85));
                assert_eq!(shading, rail_render::Shading::Flat);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(default_kind(&NodeKind::Light { color: Vec3::ZERO, intensity: 3.0, range: 9.0 }), NodeKind::Light { range, .. } if range == 5.0));
    }

    #[test]
    fn layer_masks() {
        let m = set_layer(set_layer(0, 1, true), 5, true);
        assert_eq!(m, 0b10001);
        assert!(layer_on(m, 5) && !layer_on(m, 2));
        assert_eq!(layers_text(m), "1, 5");
        assert_eq!(layers_text(u32::MAX), "All");
        assert_eq!(set_layer(m, 33, true), m);
        assert_eq!(set_layer(m, 1, false), 0b10000);
    }
}
