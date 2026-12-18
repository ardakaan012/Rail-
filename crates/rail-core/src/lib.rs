//! rail-core: dependency-free foundation of the Rail engine — fixed timestep,
//! frame statistics, generational pools, event queues, the job system, the
//! frame profiler and
//! performance controls (quality tiers, adaptive resolution).
#![forbid(unsafe_code)]

pub mod events;
pub mod jobs;
pub mod perf;
pub mod pool;
pub mod profiler;
pub mod time;

pub use events::Events;
pub use jobs::{JobId, JobSystem};
pub use perf::{QualitySettings, QualityTier, ResolutionScaler, SCALE_STEPS};
pub use pool::{Handle, Pool};
pub use profiler::{Profiler, ZoneReport};
pub use time::{Ema, FixedTimestep, FrameStats, StatSummary};
