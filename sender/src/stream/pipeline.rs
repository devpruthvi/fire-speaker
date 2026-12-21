//! Turns fixed-size blocks of captured audio into RTP packets. Pure and
//! allocation-free per packet, so it can run on the real-time path and be unit-tested.

use super::gate::{Decision, SilenceGate};
use crate::capture::{CHANNELS, SAMPLE_RATE};
use crate::encode::Encoder;
use crate::transport::rtp::{HEADER_LEN, Packetizer};
use anyhow::Result;

pub struct PacketPipeline {
    encoder: Box<dyn Encoder>,
    packetizer: Packetizer,
    gate: SilenceGate,
    /// RTP timestamp of the next block; advances for skipped blocks too, so the
    /// receiver sees real elapsed time across silence.
    timestamp: u32,
}

impl PacketPipeline {
    pub fn new(
        encoder: Box<dyn Encoder>,
        ssrc: u32,
        initial_seq: u16,
        initial_timestamp: u32,
    ) -> Self {
        let pt = encoder.codec().payload_type();
        Self {
            encoder,
            packetizer: Packetizer::new(ssrc, initial_seq, pt),
            gate: SilenceGate::new(SAMPLE_RATE),
            timestamp: initial_timestamp,
        }
    }

    /// Interleaved samples per block.
    pub fn block_samples(&self) -> usize {
        self.encoder.codec().frames_per_packet() * CHANNELS
    }

    pub fn is_sending(&self) -> bool {
        self.gate.is_open()
    }

    /// Processes one block of [`Self::block_samples`] samples with peak level
    /// `peak`. Returns the packet length written to `packet`, or `None` when
    /// silence suppression skips the block.
    pub fn process(&mut self, pcm: &[f32], peak: f32, packet: &mut [u8]) -> Result<Option<usize>> {
        let frames = pcm.len() / CHANNELS;
        let timestamp = self.timestamp;
        self.timestamp = self.timestamp.wrapping_add(frames as u32);
        let Decision::Send { marker } = self.gate.process(peak, frames) else {
            return Ok(None);
        };
        if marker {
            self.encoder.reset();
        }
        let (header, payload) = packet.split_at_mut(HEADER_LEN);
        let len = self.encoder.encode(pcm, payload)?;
        self.packetizer
            .write_header(header.try_into()?, timestamp, marker);
        Ok(Some(HEADER_LEN + len))
    }
}

/// Peak absolute sample value.
pub fn peak(pcm: &[f32]) -> f32 {
    pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{self, Codec, MAX_PAYLOAD};

    struct Packet {
        seq: u16,
        ts: u32,
        marker: bool,
        len: usize,
    }

    fn run(blocks: &[f32]) -> Vec<Option<Packet>> {
        let mut p = PacketPipeline::new(encode::new(Codec::L16).unwrap(), 42, 65534, 1000);
        let mut buf = [0u8; HEADER_LEN + MAX_PAYLOAD];
        blocks
            .iter()
            .map(|&level| {
                let pcm = vec![level; p.block_samples()];
                p.process(&pcm, peak(&pcm), &mut buf)
                    .unwrap()
                    .map(|len| Packet {
                        seq: u16::from_be_bytes([buf[2], buf[3]]),
                        ts: u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]),
                        marker: buf[1] & 0x80 != 0,
                        len,
                    })
            })
            .collect()
    }

    #[test]
    fn l16_packets_are_5ms_with_240_frame_timestamps() {
        let packets: Vec<_> = run(&[0.5; 4]).into_iter().map(Option::unwrap).collect();
        assert!(packets.iter().all(|p| p.len == 12 + 960));
        assert_eq!(
            packets.iter().map(|p| p.ts).collect::<Vec<_>>(),
            [1000, 1240, 1480, 1720]
        );
        assert_eq!(
            packets.iter().map(|p| p.seq).collect::<Vec<_>>(),
            [65534, 65535, 0, 1]
        );
        assert_eq!(
            packets.iter().map(|p| p.marker).collect::<Vec<_>>(),
            [true, false, false, false]
        );
        // 200 packets per second at 48 kHz.
        assert_eq!(SAMPLE_RATE as usize / Codec::L16.frames_per_packet(), 200);
    }

    #[test]
    fn leading_silence_is_not_sent() {
        assert!(run(&[0.0; 10]).iter().all(Option::is_none));
    }

    #[test]
    fn silence_is_suppressed_after_the_hold_time_and_resumes_with_marker() {
        let hold_blocks = 500 / 5;
        let mut levels = vec![0.5];
        levels.extend(std::iter::repeat_n(0.0, hold_blocks + 20));
        levels.push(0.5);
        let out = run(&levels);

        let sent: Vec<_> = out.iter().flatten().collect();
        // First block, then the hold time (minus the block that closes the gate), then the resume.
        assert_eq!(sent.len(), 1 + (hold_blocks - 1) + 1);
        let resumed = sent.last().unwrap();
        assert!(resumed.marker);
        // Sequence numbers stay continuous; timestamps cover the skipped time.
        assert_eq!(resumed.seq, sent[sent.len() - 2].seq.wrapping_add(1));
        assert_eq!(resumed.ts, 1000 + 240 * (levels.len() as u32 - 1));
    }
}
