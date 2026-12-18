//! Extraction: tactical sandbox extraction shooter built on the Rail engine.
//! Everything game-specific lives here: raid rules, weapons, enemy AI, loot,
//! humanoid actors, gore tuning, the map and the benchmark autopilot.
#![forbid(unsafe_code)]

pub mod actors;
pub mod gore_gallery;
pub mod raid;

pub use raid::{load_level_map, GameScene, MAP_SRC};
