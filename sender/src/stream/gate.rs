//! Silence suppression: stop sending packets after a stretch of digital silence.

/// Peak below this counts as silence (-80 dBFS).
pub const SILENCE_THRESHOLD: f32 = 1e-4;
/// Keep sending this long into silence, so tails and short pauses aren't cut.
pub const HOLD_MS: usize = 500;

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Send the packet; `marker` flags the first packet of a talkspurt (RFC 3551).
    Send {
        marker: bool,
    },
    Skip,
}

pub struct SilenceGate {
    hold_frames: usize,
    silent_frames: usize,
    open: bool,
}

impl SilenceGate {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            hold_frames: sample_rate as usize * HOLD_MS / 1000,
            silent_frames: 0,
            open: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn process(&mut self, peak: f32, frames: usize) -> Decision {
        if peak > SILENCE_THRESHOLD {
            let marker = !self.open;
            self.open = true;
            self.silent_frames = 0;
            return Decision::Send { marker };
        }
        if !self.open {
            return Decision::Skip;
        }
        self.silent_frames += frames;
        if self.silent_frames >= self.hold_frames {
            self.open = false;
            Decision::Skip
        } else {
            Decision::Send { marker: false }
        }
    }
}
