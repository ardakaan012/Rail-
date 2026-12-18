//! rail-physics: Source-engine-style game physics for low-end CPUs.
//!
//! - `shapes`: AABB, OBB, ray and swept-box tests, OBB SAT with MTV.
//! - `broadphase`: allocation-free spatial hash with DDA raycasts.
//! - `world`: static colliders + fixed-capacity rigid-body prop pool.
//! - `character`: character controller (accel, friction, steps, slopes, crouch).
//! - `triggers`: trigger volumes with enter/exit events.
//! - `joints`: distance (rod/rope) and ball joints between props / world.
//!
//! Everything is stepped at a fixed timestep by the caller.
#![forbid(unsafe_code)]

pub mod broadphase;
pub mod character;
pub mod joints;
pub mod shapes;
pub mod triggers;
pub mod world;

pub use broadphase::SpatialHash;
pub use character::{CharacterController, MoveInput, MoveSettings};
pub use joints::{Joint, JointEnd, JointKind, JointSet};
pub use triggers::{Trigger, TriggerEvent, TriggerSet};
pub use shapes::{ray_aabb, ray_obb, sweep_aabb_aabb, sweep_aabb_obb, Aabb, Hit, Obb};
pub use world::{
    HitKind, PhysicsStats, PhysicsWorld, Prop, PropDesc, PropId, QueryFilter, RayHit, Shape, StaticBody,
    SweepHit, Q_PROPS, Q_SOLID_PROPS, Q_STATIC,
};
