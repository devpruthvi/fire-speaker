//! L16: big-endian signed 16-bit PCM (RFC 3551 section 4.5.11).

use super::{Codec, Encoder};
use anyhow::{Result, ensure};

pub struct L16;

/// Converts a float sample to 16-bit with rounding and clipping.
#[inline]
pub fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

impl Encoder for L16 {
    fn codec(&self) -> Codec {
        Codec::L16
    }

    fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize> {
        let len = pcm.len() * 2;
        ensure!(out.len() >= len, "output buffer too small");
        for (bytes, &s) in out.as_chunks_mut::<2>().0.iter_mut().zip(pcm) {
            *bytes = to_i16(s).to_be_bytes();
        }
        Ok(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_endian_with_clipping() {
        let mut out = [0u8; 10];
        let n = L16.encode(&[0.0, 1.0, -1.0, 2.0, 0.5], &mut out).unwrap();
        assert_eq!(n, 10);
        assert_eq!(
            out,
            [0x00, 0x00, 0x7F, 0xFF, 0x80, 0x01, 0x7F, 0xFF, 0x40, 0x00]
        );
    }

    #[test]
    fn five_ms_packet_is_960_bytes() {
        let frames = Codec::L16.frames_per_packet();
        assert_eq!(frames, 240);
        let pcm = vec![0.0; frames * 2];
        let mut out = vec![0u8; super::super::MAX_PAYLOAD];
        assert_eq!(L16.encode(&pcm, &mut out).unwrap(), 960);
    }
}
