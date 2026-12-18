//! rail-audio: audio interface of the Rail engine.
//!
//! Audio stub. Gameplay calls `play` with a game-defined `SoundId` and a
//! position; a real backend (cpal, Android AAudio, iOS AVAudioEngine) can
//! replace this later without touching game code. Counts calls so tests can
//! assert on events.
#![forbid(unsafe_code)]

/// Opaque sound handle; games define their own constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundId(pub u16);

#[derive(Default)]
pub struct AudioStub {
    pub played: u64,
    pub last: Option<SoundId>,
}

impl AudioStub {
    pub fn play(&mut self, sound: SoundId, _pos: [f32; 3], _volume: f32) {
        self.played += 1;
        self.last = Some(sound);
    }
}

/// What every audio backend provides. `AudioStub` is the null backend.
pub trait AudioBackend {
    fn play(&mut self, sound: SoundId, pos: [f32; 3], volume: f32);
    /// Listener position and forward direction for 3D panning.
    fn set_listener(&mut self, _pos: [f32; 3], _forward: [f32; 3]) {}
    /// Sounds started since creation.
    fn played(&self) -> u64;
}

impl AudioBackend for AudioStub {
    fn play(&mut self, sound: SoundId, pos: [f32; 3], volume: f32) {
        AudioStub::play(self, sound, pos, volume);
    }
    fn played(&self) -> u64 {
        self.played
    }
}

/// Alias making the role explicit.
pub type NullAudio = AudioStub;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_backend_counts() {
        let mut a = NullAudio::default();
        let b: &mut dyn AudioBackend = &mut a;
        b.play(SoundId(3), [0.0; 3], 1.0);
        assert_eq!(b.played(), 1);
        assert_eq!(a.last, Some(SoundId(3)));
    }
}
