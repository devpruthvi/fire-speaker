//! Stereo linear-interpolation resampler for capture backends that can't run at 48 kHz.

/// Stereo linear-interpolation resampler, allocation-free.
pub struct Linear {
    /// Input frames per output frame.
    step: f64,
    /// Position of the next output frame, in input frames relative to `prev`.
    pos: f64,
    prev: [f32; 2],
}

impl Linear {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: from as f64 / to as f64, pos: 0.0, prev: [0.0; 2] }
    }

    /// Resamples `input` (stereo) into `out`, returning the samples written.
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) -> usize {
        let frames = input.len() / 2;
        let at = |i: isize, ch: usize, prev: &[f32; 2]| if i < 0 { prev[ch] } else { input[i as usize * 2 + ch] };
        let mut written = 0;
        // Output frame k lies between input frames floor(pos)-1 and floor(pos), where index -1 is `prev`.
        while self.pos < frames as f64 && written + 2 <= out.len() {
            let i = self.pos.floor() as isize;
            let t = (self.pos - i as f64) as f32;
            for ch in 0..2 {
                let a = at(i - 1, ch, &self.prev);
                let b = at(i, ch, &self.prev);
                out[written + ch] = a + (b - a) * t;
            }
            written += 2;
            self.pos += self.step;
        }
        if frames > 0 {
            self.prev = [input[(frames - 1) * 2], input[(frames - 1) * 2 + 1]];
            self.pos -= frames as f64;
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_produces_the_right_number_of_frames() {
        let mut r = Linear::new(44_100, 48_000);
        let input = vec![0.25f32; 441 * 2];
        let mut out = vec![0.0; 2048];
        let mut total = 0;
        for _ in 0..100 {
            total += r.process(&input, &mut out) / 2;
        }
        // 100 x 10 ms at 44.1 kHz is one second: 48000 frames, give or take one.
        assert!((total as i64 - 48_000).abs() <= 1, "{total}");
        assert!(out[100..200].iter().all(|s| (*s - 0.25).abs() < 1e-6));
    }
}
