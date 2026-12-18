//! Decals (blood splats by default): fixed ring buffer; a new decal overwrites the oldest.
//! Rendered as one or two small unlit quads hugging the surface.

use rail_math::{Vec3, TAU};
use rail_raster::Renderer;

#[derive(Clone, Copy, Debug, Default)]
pub struct Decal {
    pub pos: Vec3,
    pub normal: Vec3,
    pub size: f32,
    pub spin: f32,
    pub shade: f32,
    pub age: f32,
    pub alive: bool,
}

pub struct DecalPool {
    decals: Vec<Decal>,
    head: usize,
    pub merged: u32,
}

impl DecalPool {
    pub fn new(cap: usize) -> Self {
        Self { decals: vec![Decal::default(); cap.max(1)], head: 0, merged: 0 }
    }

    pub fn capacity(&self) -> usize {
        self.decals.len()
    }

    pub fn live(&self) -> usize {
        self.decals.iter().filter(|d| d.alive).count()
    }

    /// Add a decal. Very close to one of the last few? Grow that one instead
    /// (keeps the pool from filling with overlapping copies).
    pub fn add(&mut self, pos: Vec3, normal: Vec3, size: f32, spin: f32, shade: f32) {
        let cap = self.decals.len();
        for k in 1..=4.min(cap) {
            let d = &mut self.decals[(self.head + cap - k) % cap];
            if d.alive && d.normal.dot(normal) > 0.9 && (d.pos - pos).length_sq() < (d.size * 0.4).powi(2) {
                d.size = (d.size + size * 0.25).min(1.2);
                d.age = 0.0;
                self.merged += 1;
                return;
            }
        }
        self.decals[self.head] = Decal { pos, normal, size, spin: spin % TAU, shade, age: 0.0, alive: true };
        self.head = (self.head + 1) % cap;
    }

    pub fn update(&mut self, dt: f32, lifetime: f32) {
        for d in self.decals.iter_mut().filter(|d| d.alive) {
            d.age += dt;
            if d.age > lifetime {
                d.alive = false;
            }
        }
    }

    pub fn clear(&mut self) {
        for d in &mut self.decals {
            d.alive = false;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Decal> {
        self.decals.iter().filter(|d| d.alive)
    }

    /// `double` adds a second rotated quad for an irregular splat shape.
    pub fn render(&self, r: &mut Renderer, lifetime: f32, double: bool, color: Vec3) {
        for d in self.iter() {
            let n = d.normal;
            let t = if n.y.abs() < 0.9 { n.cross(Vec3::Y) } else { n.cross(Vec3::X) }.normalize();
            let b = n.cross(t);
            let (s, c) = d.spin.sin_cos();
            let u = (t * c + b * s) * d.size;
            let v = (b * c - t * s) * d.size;
            let fade = 1.0 - (d.age / lifetime).clamp(0.0, 1.0).powi(4);
            let col = Vec3::new(color.x * d.shade, color.y, color.z) * (0.4 + 0.6 * fade);
            let o = d.pos + n * 0.012;
            r.draw_quad([o - u - v, o + u - v, o + u + v, o - u + v], col, false);
            if double {
                let o2 = o + n * 0.002 + u * 0.35;
                let (u2, v2) = ((u + v) * 0.5, (v - u) * 0.5);
                r.draw_quad([o2 - u2 - v2, o2 + u2 - v2, o2 + u2 + v2, o2 - u2 + v2], col * 0.8, false);
            }
        }
    }
}
