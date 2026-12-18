//! Trigger volumes with enter / exit events (Godot's `Area`).
//!
//! Bodies are identified by a caller-chosen key `< max_bodies` (a prop index,
//! a character slot...). Each `update` takes the current body boxes, compares
//! occupancy with the previous update (one bitset per trigger) and records
//! `Enter` / `Exit` events. Fixed capacity, no allocation after `new`.

use crate::shapes::Aabb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerEvent {
    Enter { trigger: u16, body: u32 },
    Exit { trigger: u16, body: u32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Trigger {
    pub bounds: Aabb,
    /// Only bodies whose layer bits intersect this mask are reported.
    pub mask: u32,
    pub enabled: bool,
    pub user: u32,
}

pub struct TriggerSet {
    triggers: Vec<Trigger>,
    words: usize,
    max_bodies: usize,
    inside: Vec<u64>,
    now: Vec<u64>,
    events: Vec<TriggerEvent>,
    /// Events lost because the buffer was full (raise `max_events`).
    pub dropped: u32,
}

impl TriggerSet {
    pub fn new(max_triggers: usize, max_bodies: usize, max_events: usize) -> Self {
        let words = max_bodies.div_ceil(64).max(1);
        Self {
            triggers: Vec::with_capacity(max_triggers),
            words,
            max_bodies,
            inside: vec![0; words * max_triggers],
            now: vec![0; words * max_triggers],
            events: Vec::with_capacity(max_events),
            dropped: 0,
        }
    }

    /// Add a trigger; `None` when full.
    pub fn add(&mut self, bounds: Aabb, mask: u32, user: u32) -> Option<u16> {
        if self.triggers.len() == self.triggers.capacity() {
            return None;
        }
        self.triggers.push(Trigger { bounds, mask, enabled: true, user });
        Some(self.triggers.len() as u16 - 1)
    }

    pub fn get(&self, i: u16) -> Option<&Trigger> {
        self.triggers.get(i as usize)
    }

    pub fn get_mut(&mut self, i: u16) -> Option<&mut Trigger> {
        self.triggers.get_mut(i as usize)
    }

    pub fn len(&self) -> usize {
        self.triggers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }

    /// Is `body` inside `trigger` (as of the last update)?
    pub fn contains(&self, trigger: u16, body: u32) -> bool {
        let b = body as usize;
        b < self.max_bodies && self.inside[trigger as usize * self.words + b / 64] & (1 << (b % 64)) != 0
    }

    /// Recompute occupancy from `(key, bounds, layer)` of every body.
    pub fn update(&mut self, bodies: impl Iterator<Item = (u32, Aabb, u32)>) {
        self.events.clear();
        let n = self.triggers.len() * self.words;
        self.now[..n].fill(0);
        for (key, bb, layer) in bodies {
            let k = key as usize;
            if k >= self.max_bodies {
                continue;
            }
            for (t, tr) in self.triggers.iter().enumerate() {
                if tr.enabled && tr.mask & layer != 0 && tr.bounds.overlaps(&bb) {
                    self.now[t * self.words + k / 64] |= 1 << (k % 64);
                }
            }
        }
        for t in 0..self.triggers.len() {
            for w in 0..self.words {
                let i = t * self.words + w;
                let (was, is) = (self.inside[i], self.now[i]);
                let push = |bits: u64, enter: bool, ev: &mut Vec<TriggerEvent>, dropped: &mut u32| {
                    let mut b = bits;
                    while b != 0 {
                        let bit = b.trailing_zeros();
                        b &= b - 1;
                        let body = (w * 64) as u32 + bit;
                        let e = if enter { TriggerEvent::Enter { trigger: t as u16, body } } else { TriggerEvent::Exit { trigger: t as u16, body } };
                        if ev.len() < ev.capacity() {
                            ev.push(e);
                        } else {
                            *dropped += 1;
                        }
                    }
                };
                push(is & !was, true, &mut self.events, &mut self.dropped);
                push(was & !is, false, &mut self.events, &mut self.dropped);
                self.inside[i] = is;
            }
        }
    }

    pub fn events(&self) -> &[TriggerEvent] {
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::Vec3;

    #[test]
    fn enter_stay_exit_with_masks() {
        let mut ts = TriggerSet::new(4, 100, 16);
        let zone = ts.add(Aabb::from_center_half(Vec3::ZERO, Vec3::splat(1.0)), 0b01, 7).unwrap();
        let other = ts.add(Aabb::from_center_half(Vec3::new(10.0, 0.0, 0.0), Vec3::splat(1.0)), 0b10, 0).unwrap();
        let bx = |x: f32| Aabb::from_center_half(Vec3::new(x, 0.0, 0.0), Vec3::splat(0.25));
        ts.update([(70, bx(0.5), 0b01), (3, bx(10.0), 0b01)].into_iter());
        assert_eq!(ts.events(), &[TriggerEvent::Enter { trigger: zone, body: 70 }], "body 3 is masked out of trigger 1");
        assert!(ts.contains(zone, 70));
        ts.update([(70, bx(0.6), 0b01)].into_iter());
        assert!(ts.events().is_empty(), "staying inside is silent");
        ts.update([(70, bx(5.0), 0b01), (3, bx(10.0), 0b10)].into_iter());
        assert_eq!(ts.events(), &[TriggerEvent::Exit { trigger: zone, body: 70 }, TriggerEvent::Enter { trigger: other, body: 3 }]);
        assert!(ts.contains(other, 3));
        assert_eq!(ts.get(zone).unwrap().user, 7);
    }

    #[test]
    fn event_overflow_is_counted() {
        let mut ts = TriggerSet::new(1, 64, 2);
        ts.add(Aabb::from_center_half(Vec3::ZERO, Vec3::splat(5.0)), u32::MAX, 0);
        ts.update((0..5).map(|k| (k, Aabb::from_center_half(Vec3::ZERO, Vec3::ONE), 1)));
        assert_eq!(ts.events().len(), 2);
        assert_eq!(ts.dropped, 3);
    }
}
