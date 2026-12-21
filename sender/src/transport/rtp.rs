//! RTP packetization (RFC 3550).

pub const HEADER_LEN: usize = 12;

/// Writes RTP headers for one stream (one SSRC).
pub struct Packetizer {
    ssrc: u32,
    seq: u16,
    payload_type: u8,
}

impl Packetizer {
    pub fn new(ssrc: u32, initial_seq: u16, payload_type: u8) -> Self {
        Self {
            ssrc,
            seq: initial_seq,
            payload_type: payload_type & 0x7F,
        }
    }

    /// Writes the 12-byte header of the next packet and advances the sequence number.
    pub fn write_header(&mut self, buf: &mut [u8; HEADER_LEN], timestamp: u32, marker: bool) {
        buf[0] = 0x80; // version 2, no padding, no extension, no CSRC
        buf[1] = (u8::from(marker) << 7) | self.payload_type;
        buf[2..4].copy_from_slice(&self.seq.to_be_bytes());
        buf[4..8].copy_from_slice(&timestamp.to_be_bytes());
        buf[8..12].copy_from_slice(&self.ssrc.to_be_bytes());
        self.seq = self.seq.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_layout() {
        let mut p = Packetizer::new(0xDEAD_BEEF, 0x1234, 96);
        let mut h = [0u8; HEADER_LEN];
        p.write_header(&mut h, 0x0102_0304, true);
        assert_eq!(
            h,
            [
                0x80,
                0x80 | 96,
                0x12,
                0x34,
                1,
                2,
                3,
                4,
                0xDE,
                0xAD,
                0xBE,
                0xEF
            ]
        );
        p.write_header(&mut h, 0, false);
        assert_eq!(h[1], 96);
        assert_eq!(&h[2..4], &[0x12, 0x35]);
    }

    #[test]
    fn sequence_wraps() {
        let mut p = Packetizer::new(1, u16::MAX, 97);
        let mut h = [0u8; HEADER_LEN];
        p.write_header(&mut h, 0, false);
        assert_eq!(&h[2..4], &[0xFF, 0xFF]);
        p.write_header(&mut h, 0, false);
        assert_eq!(&h[2..4], &[0, 0]);
    }
}
