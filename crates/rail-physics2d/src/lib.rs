//! rail-physics2d: 2D physics for the Rail engine.
//!
//! - `world`: `World2D` with static / dynamic / kinematic bodies (circles,
//!   axis-aligned boxes), sort-and-sweep broadphase, impulse solver with
//!   restitution and friction, sensors with enter/exit events, raycasts,
//!   box queries, distance joints, grid solids from tile maps.
//! - `platformer`: move-and-slide character controller with coyote time,
//!   jump buffering and variable jump height.
//!
//! Fixed timestep, fixed capacity, no allocation per step. +Y is up.
#![forbid(unsafe_code)]

pub mod platformer;
pub mod world;

pub use platformer::{PlatformerController, PlatformerInput, PlatformerSettings};
pub use world::{Body2D, BodyDesc, BodyId, BodyKind, Contact, DistanceJoint2D, RayHit2D, SensorEvent, Shape2D, Stats2D, World2D};
