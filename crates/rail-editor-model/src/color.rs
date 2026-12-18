//! Colors for the Inspector's color picker: HSV conversion, hex text with
//! alpha, a list of recently used colors and the project palette (named
//! swatches saved in `project.rail`).

use rail_assets::Value;

/// A color with alpha, each channel 0..=1 (sRGB, like the scene stores it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }

    pub fn rgb(r: f32, g: f32, b: f32) -> Rgba {
        Rgba { r, g, b, a: 1.0 }
    }

    pub fn clamped(self) -> Rgba {
        let c = |x: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
        Rgba { r: c(self.r), g: c(self.g), b: c(self.b), a: c(self.a) }
    }

    /// 0..=255 per channel.
    pub fn to_u8(self) -> [u8; 4] {
        let c = self.clamped();
        let f = |x: f32| (x * 255.0).round() as u8;
        [f(c.r), f(c.g), f(c.b), f(c.a)]
    }

    pub fn from_u8(v: [u8; 4]) -> Rgba {
        let f = |x: u8| x as f32 / 255.0;
        Rgba { r: f(v[0]), g: f(v[1]), b: f(v[2]), a: f(v[3]) }
    }

    /// `#RRGGBB`, or `#RRGGBBAA` when not fully opaque.
    pub fn to_hex(self) -> String {
        let [r, g, b, a] = self.to_u8();
        if a == 255 {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }

    /// Parse `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA` (the `#` is optional).
    pub fn parse_hex(s: &str) -> Option<Rgba> {
        let s = s.trim().trim_start_matches('#');
        if !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let nib = |i: usize| u8::from_str_radix(&s[i..i + 1], 16).ok().map(|v| v * 17);
        let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        let v = match s.len() {
            3 => [nib(0)?, nib(1)?, nib(2)?, 255],
            4 => [nib(0)?, nib(1)?, nib(2)?, nib(3)?],
            6 => [byte(0)?, byte(2)?, byte(4)?, 255],
            8 => [byte(0)?, byte(2)?, byte(4)?, byte(6)?],
            _ => return None,
        };
        Some(Rgba::from_u8(v))
    }

    /// Hue 0..1, saturation 0..1, value 0..1.
    pub fn to_hsv(self) -> [f32; 3] {
        let c = self.clamped();
        let max = c.r.max(c.g).max(c.b);
        let min = c.r.min(c.g).min(c.b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == c.r {
            ((c.g - c.b) / d).rem_euclid(6.0) / 6.0
        } else if max == c.g {
            ((c.b - c.r) / d + 2.0) / 6.0
        } else {
            ((c.r - c.g) / d + 4.0) / 6.0
        };
        let s = if max <= f32::EPSILON { 0.0 } else { d / max };
        [h, s, max]
    }

    pub fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Rgba {
        let h = h.rem_euclid(1.0) * 6.0;
        let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
        let c = v * s;
        let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Rgba { r: r + m, g: g + m, b: b + m, a }
    }

    /// Same color when compared as 8-bit values.
    pub fn same_as(self, other: Rgba) -> bool {
        self.to_u8() == other.to_u8()
    }
}

/// Recently picked colors, newest first, without duplicates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentColors {
    pub colors: Vec<Rgba>,
}

impl RecentColors {
    pub const MAX: usize = 16;

    pub fn push(&mut self, c: Rgba) {
        self.colors.retain(|x| !x.same_as(c));
        self.colors.insert(0, c.clamped());
        self.colors.truncate(Self::MAX);
    }

    /// Stored as hex values separated by spaces.
    pub fn to_text(&self) -> String {
        self.colors.iter().map(|c| c.to_hex()).collect::<Vec<_>>().join(" ")
    }

    pub fn from_text(s: &str) -> RecentColors {
        let mut colors: Vec<Rgba> = s.split_whitespace().filter_map(Rgba::parse_hex).collect();
        colors.truncate(Self::MAX);
        RecentColors { colors }
    }
}

/// A named color in the project palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Swatch {
    pub name: String,
    pub color: Rgba,
}

/// The project's color palette, saved in `project.rail` as
/// `palette: [("Brand Red", "#E0302A"), ...]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette {
    pub swatches: Vec<Swatch>,
}

impl Palette {
    /// Add a swatch; the name is made unique ("Color", "Color 2", ...).
    pub fn add(&mut self, name: &str, color: Rgba) -> usize {
        let name = self.unique_name(name.trim(), None);
        self.swatches.push(Swatch { name, color: Rgba::from_u8(color.to_u8()) });
        self.swatches.len() - 1
    }

    pub fn remove(&mut self, i: usize) -> Option<Swatch> {
        (i < self.swatches.len()).then(|| self.swatches.remove(i))
    }

    /// Rename swatch `i`; returns the name it got (made unique).
    pub fn rename(&mut self, i: usize, name: &str) -> Option<String> {
        if i >= self.swatches.len() {
            return None;
        }
        let n = self.unique_name(name.trim(), Some(i));
        self.swatches[i].name = n.clone();
        Some(n)
    }

    pub fn set_color(&mut self, i: usize, color: Rgba) {
        if let Some(s) = self.swatches.get_mut(i) {
            s.color = Rgba::from_u8(color.to_u8());
        }
    }

    fn unique_name(&self, base: &str, except: Option<usize>) -> String {
        let base = if base.is_empty() { "Color" } else { base };
        let taken = |n: &str| self.swatches.iter().enumerate().any(|(j, s)| Some(j) != except && s.name.eq_ignore_ascii_case(n));
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).expect("some name is free")
    }

    pub fn to_value(&self) -> Value {
        Value::List(self.swatches.iter().map(|s| Value::Tuple(None, vec![Value::str(&s.name), Value::str(&s.color.to_hex())])).collect())
    }

    pub fn from_value(v: Option<&Value>) -> Palette {
        let mut p = Palette::default();
        if let Some(Value::List(items)) = v {
            for it in items {
                if let Value::Tuple(_, parts) = it {
                    let name = parts.first().and_then(|x| x.as_str());
                    let color = parts.get(1).and_then(|x| x.as_str()).and_then(Rgba::parse_hex);
                    if let (Some(n), Some(c)) = (name, color) {
                        p.add(n, c);
                    }
                }
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_with_and_without_alpha() {
        let c = Rgba::parse_hex("#FFA11F").unwrap();
        assert_eq!(c.to_u8(), [255, 161, 31, 255]);
        assert_eq!(c.to_hex(), "#FFA11F");
        let t = Rgba::parse_hex("28c8e080").unwrap();
        assert_eq!(t.to_hex(), "#28C8E080");
        assert_eq!(Rgba::parse_hex("#f80").unwrap().to_hex(), "#FF8800");
        assert!(Rgba::parse_hex("#12345").is_none() && Rgba::parse_hex("zz0000").is_none() && Rgba::parse_hex("").is_none());
    }

    #[test]
    fn hsv_round_trips() {
        for hex in ["#FF0000", "#00FF00", "#0000FF", "#FFA11F", "#28C8E0", "#808080", "#000000", "#FFFFFF", "#7A3BC2"] {
            let c = Rgba::parse_hex(hex).unwrap();
            let [h, s, v] = c.to_hsv();
            assert!(Rgba::from_hsv(h, s, v, 1.0).same_as(c), "{hex} -> {h} {s} {v}");
        }
        assert_eq!(Rgba::rgb(1.0, 0.0, 0.0).to_hsv(), [0.0, 1.0, 1.0]);
        let [h, _, _] = Rgba::rgb(0.0, 0.0, 1.0).to_hsv();
        assert!((h - 2.0 / 3.0).abs() < 1e-5);
    }

    #[test]
    fn recent_colors_are_unique_newest_first_and_capped() {
        let mut r = RecentColors::default();
        for i in 0..20 {
            r.push(Rgba::rgb(i as f32 / 20.0, 0.0, 0.0));
        }
        assert_eq!(r.colors.len(), RecentColors::MAX);
        let red = Rgba::rgb(1.0, 0.0, 0.0);
        r.push(red);
        r.push(Rgba::rgb(0.0, 1.0, 0.0));
        r.push(red);
        assert!(r.colors[0].same_as(red));
        assert_eq!(r.colors.iter().filter(|c| c.same_as(red)).count(), 1);
        assert_eq!(RecentColors::from_text(&r.to_text()).to_text(), r.to_text());
    }

    #[test]
    fn palette_add_rename_remove_and_save() {
        let mut p = Palette::default();
        assert_eq!(p.add("Brand", Rgba::rgb(1.0, 0.0, 0.0)), 0);
        p.add("Brand", Rgba::rgb(0.0, 1.0, 0.0));
        p.add("", Rgba::rgb(0.0, 0.0, 1.0));
        let names: Vec<_> = p.swatches.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Brand", "Brand 2", "Color"]);
        assert_eq!(p.rename(1, "brand").as_deref(), Some("brand 2"), "names stay unique, ignoring case");
        assert_eq!(p.rename(1, "Grass").as_deref(), Some("Grass"));
        let back = Palette::from_value(Some(&p.to_value()));
        assert_eq!(back, p);
        assert_eq!(p.remove(0).map(|s| s.name), Some("Brand".into()));
        assert!(p.remove(9).is_none());
        assert_eq!(p.swatches.len(), 2);
        let text = rail_assets::to_ron(&p.to_value());
        assert!(text.contains("\"Grass\"") && text.contains("#00FF00"), "{text}");
    }
}
