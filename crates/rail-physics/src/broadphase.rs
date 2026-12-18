//! Spatial hash broadphase.
//!
//! Built with a counting sort into flat arrays (no per-cell vectors), so a
//! rebuild every physics step allocates nothing. Queries use `Cell` stamps to
//! dedupe objects spanning several cells, so they work through `&self`.
//! Objects spanning too many cells go to a small "large" list that every
//! query checks.

use crate::shapes::Aabb;
use rail_math::Vec3;
use std::cell::Cell;

const MAX_SPAN_CELLS: usize = 64;

pub struct SpatialHash {
    cell: f32,
    inv_cell: f32,
    mask: usize,
    starts: Vec<u32>,
    cursor: Vec<u32>,
    entries: Vec<u32>,
    large: Vec<u32>,
    stamps: Vec<Cell<u32>>,
    stamp: Cell<u32>,
}

#[inline]
fn hash(x: i32, y: i32, z: i32) -> usize {
    ((x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663) ^ (z as u32).wrapping_mul(83_492_791)) as usize
}

impl SpatialHash {
    /// `table` is rounded up to a power of two. Capacities are fixed here.
    pub fn new(cell: f32, table: usize, max_objects: usize, max_entries: usize) -> Self {
        let table = table.next_power_of_two();
        Self {
            cell,
            inv_cell: 1.0 / cell,
            mask: table - 1,
            starts: vec![0; table + 1],
            cursor: vec![0; table],
            entries: Vec::with_capacity(max_entries),
            large: Vec::with_capacity(max_objects),
            stamps: (0..max_objects).map(|_| Cell::new(0)).collect(),
            stamp: Cell::new(0),
        }
    }

    pub fn cell_size(&self) -> f32 {
        self.cell
    }

    #[inline]
    fn coord(&self, v: f32) -> i32 {
        (v * self.inv_cell).floor() as i32
    }

    #[inline]
    fn range(&self, b: &Aabb) -> ([i32; 3], [i32; 3]) {
        (
            [self.coord(b.min.x), self.coord(b.min.y), self.coord(b.min.z)],
            [self.coord(b.max.x), self.coord(b.max.y), self.coord(b.max.z)],
        )
    }

    fn span(lo: &[i32; 3], hi: &[i32; 3]) -> usize {
        (0..3).map(|a| (hi[a] - lo[a] + 1).max(0) as usize).product()
    }

    /// Rebuild from `bounds[i]` for every `i` where `active(i)`.
    pub fn build(&mut self, bounds: &[Aabb], active: impl Fn(usize) -> bool) {
        let n = bounds.len().min(self.stamps.len());
        self.starts.fill(0);
        self.large.clear();
        let cap = self.entries.capacity();
        let mut total = 0usize;
        // Pass 1: count per bucket (stored at starts[h + 1]).
        for (i, b) in bounds.iter().enumerate().take(n) {
            if !active(i) {
                continue;
            }
            let (lo, hi) = self.range(b);
            let s = Self::span(&lo, &hi);
            if s > MAX_SPAN_CELLS || total + s > cap {
                self.large.push(i as u32);
                continue;
            }
            total += s;
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        self.starts[(hash(x, y, z) & self.mask) + 1] += 1;
                    }
                }
            }
        }
        for i in 1..self.starts.len() {
            self.starts[i] += self.starts[i - 1];
        }
        self.cursor.copy_from_slice(&self.starts[..self.mask + 1]);
        self.entries.clear();
        self.entries.resize(total, 0); // within capacity: no allocation
        // Pass 2: fill.
        for (i, b) in bounds.iter().enumerate().take(n) {
            if !active(i) || self.large.contains(&(i as u32)) {
                continue;
            }
            let (lo, hi) = self.range(b);
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let h = hash(x, y, z) & self.mask;
                        self.entries[self.cursor[h] as usize] = i as u32;
                        self.cursor[h] += 1;
                    }
                }
            }
        }
    }

    #[inline]
    fn next_stamp(&self) -> u32 {
        let mut s = self.stamp.get().wrapping_add(1);
        if s == 0 {
            for c in &self.stamps {
                c.set(0);
            }
            s = 1;
        }
        self.stamp.set(s);
        s
    }

    #[inline]
    fn visit(&self, id: u32, s: u32, f: &mut impl FnMut(u32)) {
        let c = &self.stamps[id as usize];
        if c.get() != s {
            c.set(s);
            f(id);
        }
    }

    #[inline]
    fn bucket(&self, x: i32, y: i32, z: i32) -> &[u32] {
        let h = hash(x, y, z) & self.mask;
        &self.entries[self.starts[h] as usize..self.starts[h + 1] as usize]
    }

    /// Visit every object whose cells overlap `b` (each at most once).
    pub fn query(&self, b: &Aabb, mut f: impl FnMut(u32)) {
        let s = self.next_stamp();
        let (lo, hi) = self.range(b);
        if Self::span(&lo, &hi) <= 4096 {
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        for &id in self.bucket(x, y, z) {
                            self.visit(id, s, &mut f);
                        }
                    }
                }
            }
        } else {
            for &id in &self.entries {
                self.visit(id, s, &mut f);
            }
        }
        for &id in &self.large {
            self.visit(id, s, &mut f);
        }
    }

    /// Walk cells along a ray (3D DDA). `test(id)` returns the hit distance
    /// for that object, if any. Stops as soon as the closest hit found is
    /// nearer than the next cell boundary. Returns the best `(id, t)`.
    pub fn raycast(&self, o: Vec3, d: Vec3, max_t: f32, mut test: impl FnMut(u32) -> Option<f32>) -> Option<(u32, f32)> {
        let s = self.next_stamp();
        let mut best: Option<(u32, f32)> = None;
        let mut consider = |id: u32, best: &mut Option<(u32, f32)>| {
            if let Some(t) = test(id) {
                if t <= max_t && best.is_none_or(|b| t < b.1) {
                    *best = Some((id, t));
                }
            }
        };
        let mut cell = [self.coord(o.x), self.coord(o.y), self.coord(o.z)];
        let mut step = [0i32; 3];
        let mut t_max = [f32::INFINITY; 3];
        let mut t_delta = [f32::INFINITY; 3];
        for a in 0..3 {
            let da = d.get(a);
            if da > 1e-12 {
                step[a] = 1;
                t_max[a] = ((cell[a] + 1) as f32 * self.cell - o.get(a)) / da;
                t_delta[a] = self.cell / da;
            } else if da < -1e-12 {
                step[a] = -1;
                t_max[a] = (cell[a] as f32 * self.cell - o.get(a)) / da;
                t_delta[a] = -self.cell / da;
            }
        }
        let max_steps = (max_t * self.inv_cell * 3.0) as usize + 4;
        for _ in 0..max_steps {
            for &id in self.bucket(cell[0], cell[1], cell[2]) {
                let c = &self.stamps[id as usize];
                if c.get() != s {
                    c.set(s);
                    consider(id, &mut best);
                }
            }
            let a = if t_max[0] < t_max[1] {
                if t_max[0] < t_max[2] { 0 } else { 2 }
            } else if t_max[1] < t_max[2] {
                1
            } else {
                2
            };
            let t_next = t_max[a];
            if t_next > max_t || best.is_some_and(|b| b.1 <= t_next) {
                break;
            }
            cell[a] += step[a];
            t_max[a] += t_delta[a];
        }
        for &id in &self.large {
            let c = &self.stamps[id as usize];
            if c.get() != s {
                c.set(s);
                consider(id, &mut best);
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::ray_aabb;

    #[test]
    fn query_dedups_and_finds() {
        let bounds = vec![
            Aabb::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 1.0, 1.0)), // spans cells
            Aabb::new(Vec3::new(20.0, 0.0, 0.0), Vec3::new(21.0, 1.0, 1.0)),
            Aabb::new(Vec3::new(-500.0, -1.0, -500.0), Vec3::new(500.0, 0.0, 500.0)), // large
        ];
        let mut h = SpatialHash::new(2.0, 256, 16, 256);
        h.build(&bounds, |_| true);
        let mut seen = Vec::new();
        h.query(&Aabb::new(Vec3::new(1.0, 0.0, 0.0), Vec3::new(9.0, 0.5, 0.5)), |id| seen.push(id));
        seen.sort();
        assert_eq!(seen, vec![0, 2]);
    }

    #[test]
    fn dda_finds_nearest() {
        let mut bounds = Vec::new();
        for i in 0..50 {
            let x = 5.0 + i as f32 * 3.0;
            bounds.push(Aabb::new(Vec3::new(x, -0.5, -0.5), Vec3::new(x + 1.0, 0.5, 0.5)));
        }
        let mut h = SpatialHash::new(4.0, 512, 64, 1024);
        h.build(&bounds, |i| i != 0); // first box inactive
        let o = Vec3::new(0.0, 0.1, 0.0);
        let hit = h.raycast(o, Vec3::X, 1000.0, |id| ray_aabb(o, Vec3::X, &bounds[id as usize], 1000.0).map(|h| h.t));
        let (id, t) = hit.unwrap();
        assert_eq!(id, 1);
        assert!((t - 8.0).abs() < 1e-4);
    }

    #[test]
    fn rebuild_is_allocation_stable() {
        let bounds: Vec<Aabb> = (0..64).map(|i| Aabb::from_center_half(Vec3::new(i as f32, 0.0, 0.0), Vec3::splat(0.4))).collect();
        let mut h = SpatialHash::new(2.0, 256, 64, 512);
        let cap = h.entries.capacity();
        for _ in 0..10 {
            h.build(&bounds, |_| true);
        }
        assert_eq!(cap, h.entries.capacity());
    }
}
