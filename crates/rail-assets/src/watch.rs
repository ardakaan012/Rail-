//! Hot reload: a polling file watcher (portable, no OS notification APIs).
//! Paths are registered once; `poll` checks modification times at most every
//! `interval` seconds and reports which files changed. Polling costs one
//! `metadata` call per file; meant for development builds.

use std::time::SystemTime;

pub struct FileWatcher {
    files: Vec<(String, Option<SystemTime>, u64)>,
    changed: Vec<usize>,
    interval: f64,
    since: f64,
}

/// Handle returned by `FileWatcher::watch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchId(pub usize);

fn stamp(path: &str) -> (Option<SystemTime>, u64) {
    match std::fs::metadata(path) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    }
}

impl FileWatcher {
    pub fn new(interval_secs: f64) -> Self {
        Self { files: Vec::new(), changed: Vec::with_capacity(16), interval: interval_secs, since: 0.0 }
    }

    pub fn watch(&mut self, path: &str) -> WatchId {
        if let Some(i) = self.files.iter().position(|f| f.0 == path) {
            return WatchId(i);
        }
        let (t, len) = stamp(path);
        self.files.push((path.to_string(), t, len));
        WatchId(self.files.len() - 1)
    }

    pub fn path(&self, id: WatchId) -> &str {
        &self.files[id.0].0
    }

    /// Advance by `dt` seconds; returns the files that changed since the
    /// previous check (empty between checks).
    pub fn poll(&mut self, dt: f64) -> &[usize] {
        self.changed.clear();
        self.since += dt;
        if self.since < self.interval {
            return &self.changed;
        }
        self.since = 0.0;
        self.check_now()
    }

    /// Check immediately.
    pub fn check_now(&mut self) -> &[usize] {
        self.changed.clear();
        for (i, f) in self.files.iter_mut().enumerate() {
            let (t, len) = stamp(&f.0);
            if (t, len) != (f.1, f.2) {
                f.1 = t;
                f.2 = len;
                self.changed.push(i);
            }
        }
        &self.changed
    }

    pub fn is_changed(&self, id: WatchId) -> bool {
        self.changed.contains(&id.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_change_and_respects_interval() {
        let dir = std::env::temp_dir().join(format!("rail-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        let ps = p.to_str().unwrap();
        std::fs::write(&p, "one").unwrap();
        let mut w = FileWatcher::new(0.5);
        let id = w.watch(ps);
        assert_eq!(w.watch(ps), id);
        assert!(w.poll(1.0).is_empty());
        std::fs::write(&p, "two, longer").unwrap(); // size changes even if mtime granularity is coarse
        assert!(w.poll(0.1).is_empty(), "interval not reached yet");
        assert_eq!(w.poll(0.5), &[0]);
        assert!(w.is_changed(id));
        assert!(w.check_now().is_empty());
        std::fs::remove_file(&p).unwrap();
        assert_eq!(w.check_now(), &[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
