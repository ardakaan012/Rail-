//! rail-assets: resource management for the Rail engine.
//!
//! - `Assets<T>`: a typed store with generational `AssetId<T>` handles and
//!   optional path lookup (load once, refer by id).
//! - `value`: RON-subset and JSON parsing/writing into one `Value` model
//!   (scene, prefab and project files are RON).
//! - Importers, all dependency-free: `png` (read + write, via `inflate`),
//!   `obj` (+ MTL colors), `gltf` (.gltf / .glb), `wav`.
//! - `watch`: polling `FileWatcher` for hot reload.
//!
//! Loading allocates and runs outside the frame loop.
#![forbid(unsafe_code)]

pub mod gltf;
pub mod inflate;
pub mod obj;
pub mod png;
pub mod value;
pub mod watch;
pub mod wav;

pub use value::{parse_json, parse_ron, to_ron, ParseError, Value};
pub use watch::{FileWatcher, WatchId};
pub use wav::Sound;

use rail_core::{Handle, Pool};
use std::collections::HashMap;
use std::marker::PhantomData;

/// Typed handle to an asset in an `Assets<T>` store.
pub struct AssetId<T> {
    handle: Handle,
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for AssetId<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for AssetId<T> {}
impl<T> PartialEq for AssetId<T> {
    fn eq(&self, o: &Self) -> bool {
        self.handle == o.handle
    }
}
impl<T> Eq for AssetId<T> {}
impl<T> core::fmt::Debug for AssetId<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "AssetId({}:{})", self.handle.index, self.handle.gen)
    }
}

pub struct Assets<T> {
    pool: Pool<T>,
    by_path: HashMap<String, Handle>,
}

impl<T> Assets<T> {
    /// Store with a hard capacity.
    pub fn with_capacity(cap: usize) -> Self {
        Self { pool: Pool::with_capacity(cap), by_path: HashMap::new() }
    }

    /// Add an asset (optionally under a path). Returns the existing id when
    /// the path is already loaded. `None` when the store is full.
    pub fn add(&mut self, path: Option<&str>, value: T) -> Option<AssetId<T>> {
        if let Some(p) = path {
            if let Some(&h) = self.by_path.get(p) {
                return Some(AssetId { handle: h, _t: PhantomData });
            }
        }
        let h = self.pool.insert(value)?;
        if let Some(p) = path {
            self.by_path.insert(p.to_string(), h);
        }
        Some(AssetId { handle: h, _t: PhantomData })
    }

    /// Load through `load` unless `path` is already in the store.
    pub fn load_with<E>(&mut self, path: &str, load: impl FnOnce(&str) -> Result<T, E>) -> Result<Option<AssetId<T>>, E> {
        if let Some(id) = self.find(path) {
            return Ok(Some(id));
        }
        let v = load(path)?;
        Ok(self.add(Some(path), v))
    }

    pub fn find(&self, path: &str) -> Option<AssetId<T>> {
        self.by_path.get(path).map(|&h| AssetId { handle: h, _t: PhantomData })
    }

    pub fn get(&self, id: AssetId<T>) -> Option<&T> {
        self.pool.get(id.handle)
    }

    pub fn get_mut(&mut self, id: AssetId<T>) -> Option<&mut T> {
        self.pool.get_mut(id.handle)
    }

    pub fn remove(&mut self, id: AssetId<T>) -> Option<T> {
        self.by_path.retain(|_, h| *h != id.handle);
        self.pool.remove(id.handle)
    }

    pub fn len(&self) -> usize {
        self.pool.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pool.is_empty()
    }
}

/// Read a whole text file (load time).
pub fn read_text(path: &str) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}

/// Read a whole binary file (load time).
pub fn read_bytes(path: &str) -> std::io::Result<Vec<u8>> {
    std::fs::read(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_ids_paths_and_staleness() {
        let mut a: Assets<String> = Assets::with_capacity(2);
        let x = a.add(Some("maps/a.map"), "A".into()).unwrap();
        assert_eq!(a.add(Some("maps/a.map"), "again".into()), Some(x), "deduplicated by path");
        assert_eq!(a.get(x).map(|s| s.as_str()), Some("A"));
        let y = a.add(None, "B".into()).unwrap();
        assert!(a.add(None, "C".into()).is_none(), "hard capacity");
        assert_eq!(a.remove(x).as_deref(), Some("A"));
        assert!(a.get(x).is_none() && a.find("maps/a.map").is_none());
        let loaded = a.load_with("x.txt", |p| Ok::<_, ()>(format!("from {p}"))).unwrap().unwrap();
        assert_eq!(a.get(loaded).map(|s| s.as_str()), Some("from x.txt"));
        assert_eq!(a.len(), 2);
        let _ = y;
    }
}
