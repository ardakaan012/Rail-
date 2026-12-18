//! Grid navigation over the map tiles: 8-way BFS without corner cutting.
//! All buffers are allocated once; a generation stamp avoids clearing.

use crate::map::GridMap;
use rail_math::{Rng, Vec3};

pub const MAX_PATH: usize = 96;

#[derive(Clone, Copy)]
pub struct Path {
    pub cells: [u32; MAX_PATH],
    pub len: usize,
    pub idx: usize,
}

impl Default for Path {
    fn default() -> Self {
        Self { cells: [0; MAX_PATH], len: 0, idx: 0 }
    }
}

impl Path {
    pub fn clear(&mut self) {
        self.len = 0;
        self.idx = 0;
    }
    pub fn done(&self) -> bool {
        self.idx >= self.len
    }
}

pub struct NavGrid {
    pub w: usize,
    pub h: usize,
    walk: Vec<bool>,
    stamp: Vec<u32>,
    prev: Vec<u32>,
    queue: Vec<u32>,
    gen: u32,
    cell: f32,
    ox: f32,
    oz: f32,
}

const DIRS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

impl NavGrid {
    pub fn new(map: &GridMap, walkable: impl Fn(u8) -> bool) -> Self {
        let n = map.width * map.height;
        Self {
            w: map.width,
            h: map.height,
            walk: map.tiles.iter().map(|&t| walkable(t)).collect(),
            stamp: vec![0; n],
            prev: vec![0; n],
            queue: Vec::with_capacity(n),
            gen: 0,
            cell: map.cell,
            ox: -(map.width as f32) * map.cell * 0.5,
            oz: -(map.height as f32) * map.cell * 0.5,
        }
    }

    #[inline]
    pub fn walkable(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h && self.walk[y as usize * self.w + x as usize]
    }

    pub fn to_cell(&self, p: Vec3) -> (i32, i32) {
        (((p.x - self.ox) / self.cell).floor() as i32, ((p.z - self.oz) / self.cell).floor() as i32)
    }

    pub fn center(&self, idx: u32) -> Vec3 {
        let (x, y) = (idx as usize % self.w, idx as usize / self.w);
        Vec3::new(self.ox + (x as f32 + 0.5) * self.cell, 0.0, self.oz + (y as f32 + 0.5) * self.cell)
    }

    /// Nearest walkable cell (spiral search up to radius 4).
    pub fn nearest_walkable(&self, c: (i32, i32)) -> Option<(i32, i32)> {
        for r in 0..=4i32 {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) == r && self.walkable(c.0 + dx, c.1 + dy) {
                        return Some((c.0 + dx, c.1 + dy));
                    }
                }
            }
        }
        None
    }

    /// BFS from `to` back toward `from`, then walk the parents: the path
    /// comes out in travel order. Returns false if unreachable.
    pub fn find_path(&mut self, from: Vec3, to: Vec3, out: &mut Path) -> bool {
        out.clear();
        let (Some(s), Some(g)) = (self.nearest_walkable(self.to_cell(from)), self.nearest_walkable(self.to_cell(to))) else {
            return false;
        };
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.stamp.fill(0);
            self.gen = 1;
        }
        let w = self.w as i32;
        let gi = (g.1 * w + g.0) as u32;
        let si = (s.1 * w + s.0) as u32;
        self.queue.clear();
        self.queue.push(gi);
        self.stamp[gi as usize] = self.gen;
        self.prev[gi as usize] = gi;
        let mut head = 0;
        let mut found = si == gi;
        while head < self.queue.len() && !found {
            let cur = self.queue[head];
            head += 1;
            let (cx, cy) = (cur as i32 % w, cur as i32 / w);
            for (dx, dy) in DIRS {
                let (nx, ny) = (cx + dx, cy + dy);
                if !self.walkable(nx, ny) {
                    continue;
                }
                if dx != 0 && dy != 0 && (!self.walkable(cx + dx, cy) || !self.walkable(cx, cy + dy)) {
                    continue; // no corner cutting
                }
                let ni = (ny * w + nx) as usize;
                if self.stamp[ni] == self.gen {
                    continue;
                }
                self.stamp[ni] = self.gen;
                self.prev[ni] = cur;
                self.queue.push(ni as u32);
                if ni as u32 == si {
                    found = true;
                    break;
                }
            }
        }
        if !found {
            return false;
        }
        let mut c = si;
        while c != gi && out.len < MAX_PATH {
            c = self.prev[c as usize];
            out.cells[out.len] = c;
            out.len += 1;
        }
        true
    }

    /// Random walkable cell within `r` cells of `p`.
    pub fn random_near(&self, p: Vec3, r: i32, rng: &mut Rng) -> Option<Vec3> {
        let (cx, cy) = self.to_cell(p);
        for _ in 0..16 {
            let x = cx + (rng.next_u32() % (2 * r as u32 + 1)) as i32 - r;
            let y = cy + (rng.next_u32() % (2 * r as u32 + 1)) as i32 - r;
            if self.walkable(x, y) {
                return Some(self.center((y * self.w as i32 + x) as u32));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_goes_around_wall() {
        let map = GridMap::parse("#######\n#..#..#\n#..#..#\n#.....#\n#######\n", b'#').unwrap();
        let mut nav = NavGrid::new(&map, |t| t == b'.');
        let (ax, az) = map.cell_center(1, 1);
        let (bx, bz) = map.cell_center(5, 1);
        let mut p = Path::default();
        assert!(nav.find_path(Vec3::new(ax, 0.0, az), Vec3::new(bx, 0.0, bz), &mut p));
        // Must dip down to row 3 to pass under the wall.
        assert!((0..p.len).any(|i| p.cells[i] as usize / map.width == 3));
        assert_eq!(p.cells[p.len - 1] as usize, map.width + 5);
        let cap = nav.queue.capacity();
        for _ in 0..50 {
            nav.find_path(Vec3::new(ax, 0.0, az), Vec3::new(bx, 0.0, bz), &mut p);
        }
        assert_eq!(cap, nav.queue.capacity());
    }
}
