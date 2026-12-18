//! Fixed-capacity, double-buffered event queues.
//!
//! Systems `send` during a frame; `swap` at the frame boundary makes those
//! events readable for exactly one frame (`read`) while new ones collect.
//! Both buffers are allocated once; overflow is counted and dropped, never
//! grown, so steady-state frames do not allocate.

pub struct Events<T: Copy> {
    front: Vec<T>,
    back: Vec<T>,
    cap: usize,
    /// Events dropped because the queue was full (since creation).
    pub dropped: u64,
}

impl<T: Copy> Events<T> {
    pub fn with_capacity(cap: usize) -> Self {
        Self { front: Vec::with_capacity(cap), back: Vec::with_capacity(cap), cap, dropped: 0 }
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Queue an event for next frame's readers. Returns false when full.
    pub fn send(&mut self, e: T) -> bool {
        if self.back.len() >= self.cap {
            self.dropped += 1;
            return false;
        }
        self.back.push(e);
        true
    }

    /// Frame boundary: last frame's sent events become readable.
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.front, &mut self.back);
        self.back.clear();
    }

    /// Events sent during the previous frame.
    pub fn read(&self) -> &[T] {
        &self.front
    }

    /// Events sent so far this frame (not yet swapped).
    pub fn pending(&self) -> &[T] {
        &self.back
    }

    pub fn clear(&mut self) {
        self.front.clear();
        self.back.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_live_one_frame_and_never_grow() {
        let mut ev: Events<u32> = Events::with_capacity(4);
        let caps = (ev.front.capacity(), ev.back.capacity());
        ev.send(1);
        ev.send(2);
        assert!(ev.read().is_empty(), "not visible before swap");
        ev.swap();
        assert_eq!(ev.read(), &[1, 2]);
        ev.swap();
        assert!(ev.read().is_empty(), "visible for one frame only");
        for i in 0..10 {
            ev.send(i);
        }
        assert_eq!(ev.dropped, 6);
        for _ in 0..100 {
            ev.swap();
            ev.send(7);
        }
        assert_eq!(caps, (ev.front.capacity(), ev.back.capacity()));
    }
}
