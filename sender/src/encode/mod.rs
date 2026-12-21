//! Audio encoders: L16 (RFC 3551) and, later, Opus (RFC 7587).
//!
//! An encoder turns one packet's worth of interleaved stereo `f32` samples into
//! an RTP payload, writing into a caller-provided buffer so the hot path never
//! allocates.

mod l16;

use crate::capture::SAMPLE_RATE;
use anyhow::Result;

/// Largest payload any encoder produces; keeps RTP packets under a typical MTU.
pub const MAX_PAYLOAD: usize = 1400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    L16,
    Opus,
}

impl Codec {
    /// Name on the control channel.
    pub fn name(self) -> &'static str {
        match self {
            Codec::L16 => "l16",
            Codec::Opus => "opus",
        }
    }

    /// Dynamic RTP payload type.
    pub fn payload_type(self) -> u8 {
        match self {
            Codec::L16 => 96,
            Codec::Opus => 97,
        }
    }

    /// Packet duration: 5 ms for L16, 10 ms for Opus.
    pub fn ptime_ms(self) -> u32 {
        match self {
            Codec::L16 => 5,
            Codec::Opus => 10,
        }
    }

    pub fn frames_per_packet(self) -> usize {
        (SAMPLE_RATE / 1000 * self.ptime_ms()) as usize
    }
}

pub trait Encoder: Send {
    fn codec(&self) -> Codec;

    /// Encodes exactly `codec().frames_per_packet()` interleaved stereo frames
    /// into `out`, returning the payload length.
    fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize>;

    /// Forgets codec state, called when a new talkspurt starts.
    fn reset(&mut self) {}
}

pub fn new(codec: Codec) -> Result<Box<dyn Encoder>> {
    match codec {
        Codec::L16 => Ok(Box::new(l16::L16)),
        Codec::Opus => anyhow::bail!("the Opus codec is not available yet"),
    }
}
