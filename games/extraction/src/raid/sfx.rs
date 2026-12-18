//! The raid's sound list (engine audio takes plain `SoundId`s).

use rail_audio::SoundId;

pub const SHOT: SoundId = SoundId(0);
pub const HIT: SoundId = SoundId(1);
pub const GIB: SoundId = SoundId(2);
pub const PICKUP: SoundId = SoundId(3);
pub const EXTRACT: SoundId = SoundId(4);
pub const DEATH: SoundId = SoundId(5);
#[allow(dead_code)]
pub const FOOTSTEP: SoundId = SoundId(6);
