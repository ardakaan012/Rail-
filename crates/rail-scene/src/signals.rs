//! Signals: nodes emit named signals; connections route them to target
//! nodes with a game-defined method id. Emissions are queued (fixed
//! capacity) and dispatched once per frame with `SceneTree::dispatch_signals`,
//! whose handler gets `&mut SceneTree`, so handlers may edit the tree and
//! emit more signals (delivered on the next dispatch).

use crate::tree::{NodeId, SceneTree};
use rail_math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SignalId(pub u16);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignalArg {
    None,
    Bool(bool),
    Int(i64),
    Float(f32),
    Vec3(Vec3),
    Node(NodeId),
}

#[derive(Clone, Copy, Debug)]
pub struct Emission {
    pub source: NodeId,
    pub signal: SignalId,
    pub arg: SignalArg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection {
    pub source: NodeId,
    pub signal: SignalId,
    pub target: NodeId,
    /// Game-defined handler id ("method" in Godot terms).
    pub method: u16,
}

pub struct Signals {
    names: Vec<String>,
    connections: Vec<Connection>,
    queue: Vec<Emission>,
    batch: Vec<Emission>,
    max_connections: usize,
    /// Emissions dropped because the queue was full.
    pub dropped: u64,
}

impl Signals {
    pub fn new(max_queued: usize, max_connections: usize) -> Self {
        Self {
            names: Vec::new(),
            connections: Vec::with_capacity(max_connections),
            queue: Vec::with_capacity(max_queued),
            batch: Vec::with_capacity(max_queued),
            max_connections,
            dropped: 0,
        }
    }

    /// Register a signal name (setup time). Idempotent.
    pub fn register(&mut self, name: &str) -> SignalId {
        if let Some(s) = self.find(name) {
            return s;
        }
        self.names.push(name.to_string());
        SignalId((self.names.len() - 1) as u16)
    }

    pub fn find(&self, name: &str) -> Option<SignalId> {
        self.names.iter().position(|n| n == name).map(|i| SignalId(i as u16))
    }

    pub fn name(&self, s: SignalId) -> &str {
        self.names.get(s.0 as usize).map_or("", |n| n.as_str())
    }

    /// Connect; false when the connection table is full or it already exists.
    pub fn connect(&mut self, source: NodeId, signal: SignalId, target: NodeId, method: u16) -> bool {
        let c = Connection { source, signal, target, method };
        if self.connections.len() >= self.max_connections || self.connections.contains(&c) {
            return false;
        }
        self.connections.push(c);
        true
    }

    pub fn disconnect(&mut self, source: NodeId, signal: SignalId, target: NodeId, method: u16) -> bool {
        let c = Connection { source, signal, target, method };
        match self.connections.iter().position(|x| *x == c) {
            Some(i) => {
                self.connections.swap_remove(i);
                true
            }
            None => false,
        }
    }

    /// Drop every connection that touches `node` (call after removing it).
    pub fn disconnect_node(&mut self, node: NodeId) {
        self.connections.retain(|c| c.source != node && c.target != node);
    }

    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    /// Queue an emission. Returns false (and counts a drop) when full.
    pub fn emit(&mut self, source: NodeId, signal: SignalId, arg: SignalArg) -> bool {
        if self.queue.len() >= self.queue.capacity() {
            self.dropped += 1;
            return false;
        }
        self.queue.push(Emission { source, signal, arg });
        true
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub(crate) fn capacities(&self) -> usize {
        self.queue.capacity() + self.batch.capacity() + self.connections.capacity()
    }
}

impl SceneTree {
    /// Deliver queued emissions to their connections. Handlers receive the
    /// tree (to edit nodes or emit more), the connection and the emission.
    /// Connections to removed nodes are skipped. Returns handler calls.
    pub fn dispatch_signals(&mut self, mut handler: impl FnMut(&mut SceneTree, &Connection, &Emission)) -> usize {
        let mut batch = std::mem::take(&mut self.signals.batch);
        std::mem::swap(&mut batch, &mut self.signals.queue);
        let mut calls = 0;
        for em in batch.iter() {
            let mut i = 0;
            while i < self.signals.connections.len() {
                let c = self.signals.connections[i];
                i += 1;
                if c.source != em.source || c.signal != em.signal || !self.contains(c.target) {
                    continue;
                }
                handler(self, &c, em);
                calls += 1;
            }
        }
        batch.clear();
        self.signals.batch = batch;
        calls
    }
}

#[cfg(test)]
mod tests {
    use crate::tree::{NodeKind, SceneTree, Transform};

    use super::*;

    #[test]
    fn emit_connect_dispatch_and_chain() {
        let mut t = SceneTree::new(16);
        let button = t.add(t.root(), "button", NodeKind::Node, Transform::IDENTITY).unwrap();
        let door = t.add(t.root(), "door", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let pressed = t.signals.register("pressed");
        let opened = t.signals.register("opened");
        assert_eq!(t.signals.register("pressed"), pressed);
        const OPEN: u16 = 1;
        const LOG: u16 = 2;
        assert!(t.signals.connect(button, pressed, door, OPEN));
        assert!(t.signals.connect(door, opened, button, LOG));
        t.signals.emit(button, pressed, SignalArg::Int(7));
        let mut log = Vec::new();
        let calls = t.dispatch_signals(|tree, c, e| {
            if c.method == OPEN {
                tree.set_local(c.target, Transform::from_pos(Vec3::new(0.0, 3.0, 0.0)));
                tree.signals.emit(c.target, opened, SignalArg::None);
            }
            log.push((c.method, e.arg));
        });
        assert_eq!(calls, 1);
        assert_eq!(log, vec![(OPEN, SignalArg::Int(7))]);
        assert_eq!(t.signals.queued(), 1, "chained emission waits for next dispatch");
        t.dispatch_signals(|_, c, _| log.push((c.method, SignalArg::None)));
        assert_eq!(log.last().unwrap().0, LOG);
        // Removed targets are skipped.
        t.remove(door);
        t.signals.emit(button, pressed, SignalArg::None);
        assert_eq!(t.dispatch_signals(|_, _, _| {}), 0);
        t.signals.disconnect_node(door);
        assert_eq!(t.signals.connections().len(), 0);
    }

    #[test]
    fn queue_is_capped() {
        let mut s = Signals::new(2, 4);
        let mut t = SceneTree::new(2);
        let r = t.root();
        let sig = s.register("x");
        assert!(s.emit(r, sig, SignalArg::None));
        assert!(s.emit(r, sig, SignalArg::None));
        assert!(!s.emit(r, sig, SignalArg::None));
        assert_eq!(s.dropped, 1);
        t.signals = s;
    }
}
