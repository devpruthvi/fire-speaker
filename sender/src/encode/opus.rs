//! Opus (RFC 7587): 10 ms frames in CELT low-delay mode, for Wi-Fi.

use super::{Codec, Encoder};
use anyhow::{Context, Result};
use opus::{Application, Bitrate, Channels};

/// Transparent for music; about a sixth of L16's 1.5 Mbit/s.
const BITRATE: i32 = 256_000;

pub struct Opus {
    encoder: opus::Encoder,
}

impl Opus {
    pub fn new() -> Result<Self> {
        // LowDelay = CELT only: 2.5 ms look-ahead, no speech-mode switching.
        let mut encoder = opus::Encoder::new(crate::capture::SAMPLE_RATE, Channels::Stereo, Application::LowDelay)
            .context("cannot create the Opus encoder")?;
        encoder.set_bitrate(Bitrate::Bits(BITRATE))?;
        Ok(Self { encoder })
    }
}

impl Encoder for Opus {
    fn codec(&self) -> Codec {
        Codec::Opus
    }

    fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize> {
        Ok(self.encoder.encode_float(pcm, out)?)
    }

    fn reset(&mut self) {
        let _ = self.encoder.reset_state();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::MAX_PAYLOAD;

    #[test]
    fn ten_ms_frames_round_trip() {
        let frames = Codec::Opus.frames_per_packet();
        assert_eq!(frames, 480);
        let mut enc = Opus::new().unwrap();
        let mut dec = opus::Decoder::new(48_000, Channels::Stereo).unwrap();
        let mut packet = [0u8; MAX_PAYLOAD];
        let mut decoded = vec![0f32; frames * 2];
        let mut energy = 0.0;
        for block in 0..20 {
            let pcm: Vec<f32> = (0..frames)
                .flat_map(|i| {
                    let t = (block * frames + i) as f32 / 48_000.0;
                    let s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
                    [s, s]
                })
                .collect();
            let n = enc.encode(&pcm, &mut packet).unwrap();
            assert!(n > 0 && n <= MAX_PAYLOAD, "packet size {n}");
            assert_eq!(dec.decode_float(&packet[..n], &mut decoded, false).unwrap(), frames);
            if block >= 10 {
                energy += decoded.iter().map(|s| s * s).sum::<f32>();
            }
        }
        // A 0.5 sine has RMS 0.354; expect roughly that after the codec settles.
        let rms = (energy / (10 * frames * 2) as f32).sqrt();
        assert!((rms - 0.354).abs() < 0.03, "rms {rms}");
    }
}
