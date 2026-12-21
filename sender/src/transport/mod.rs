//! RTP/UDP media transport and the UDP/JSON control channel.

pub mod control;
pub mod media;
pub mod rtp;

/// Receiver's control port (UDP, JSON).
pub const CONTROL_PORT: u16 = 5005;
