//! Fixed-capacity entity pool with generational handles. Storage is
//! allocated once; insert/remove never allocate. Stale handles are rejected.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle {
    pub index: u32,
    pub gen: u32,
}

pub struct Pool<T> {
    items: Vec<Option<T>>,
    gens: Vec<u32>,
    free: Vec<u32>,
}

impl<T> Pool<T> {
    pub fn with_capacity(cap: usize) -> Self {
        let mut items = Vec::with_capacity(cap);
        items.resize_with(cap, || None);
        Self { items, gens: vec![0; cap], free: (0..cap as u32).rev().collect() }
    }

    pub fn capacity(&self) -> usize {
        self.items.len()
    }

    pub fn len(&self) -> usize {
        self.items.len() - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Insert; `None` when full (hard cap).
    pub fn insert(&mut self, v: T) -> Option<Handle> {
        let i = self.free.pop()?;
        self.gens[i as usize] = self.gens[i as usize].wrapping_add(1);
        self.items[i as usize] = Some(v);
        Some(Handle { index: i, gen: self.gens[i as usize] })
    }

    pub fn remove(&mut self, h: Handle) -> Option<T> {
        if self.gens.get(h.index as usize) != Some(&h.gen) {
            return None;
        }
        let v = self.items[h.index as usize].take()?;
        self.free.push(h.index);
        Some(v)
    }

    pub fn get(&self, h: Handle) -> Option<&T> {
        if self.gens.get(h.index as usize) != Some(&h.gen) {
            return None;
        }
        self.items[h.index as usize].as_ref()
    }

    pub fn get_mut(&mut self, h: Handle) -> Option<&mut T> {
        if self.gens.get(h.index as usize) != Some(&h.gen) {
            return None;
        }
        self.items[h.index as usize].as_mut()
    }

    pub fn iter(&self) -> impl Iterator<Item = (Handle, &T)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|v| (Handle { index: i as u32, gen: self.gens[i] }, v)))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Handle, &mut T)> {
        let gens = &self.gens;
        self.items
            .iter_mut()
            .enumerate()
            .filter_map(move |(i, v)| v.as_mut().map(|v| (Handle { index: i as u32, gen: gens[i] }, v)))
    }

    /// Remove everything (keeps capacity).
    pub fn clear(&mut self) {
        self.free.clear();
        for i in (0..self.items.len()).rev() {
            self.items[i] = None;
            self.free.push(i as u32);
        }
    }

    /// Remove all items for which `keep` returns false.
    pub fn retain(&mut self, mut keep: impl FnMut(&mut T) -> bool) {
        for i in 0..self.items.len() {
            if let Some(v) = self.items[i].as_mut() {
                if !keep(v) {
                    self.items[i] = None;
                    self.free.push(i as u32);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_generations_and_no_growth() {
        let mut p: Pool<u32> = Pool::with_capacity(3);
        let a = p.insert(1).unwrap();
        let b = p.insert(2).unwrap();
        let _c = p.insert(3).unwrap();
        assert!(p.insert(4).is_none());
        assert_eq!(p.remove(a), Some(1));
        assert!(p.get(a).is_none());
        let d = p.insert(5).unwrap();
        assert_eq!(d.index, a.index);
        assert_ne!(d.gen, a.gen);
        assert!(p.remove(a).is_none(), "stale handle");
        assert_eq!(*p.get(b).unwrap(), 2);
        p.retain(|v| *v != 2);
        assert_eq!(p.len(), 2);
        let cap = p.free.capacity();
        for _ in 0..100 {
            p.clear();
        }
        assert_eq!(p.free.capacity(), cap);
    }
}
