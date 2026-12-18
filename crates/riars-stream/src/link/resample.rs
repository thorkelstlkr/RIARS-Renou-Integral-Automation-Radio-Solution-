//! Linear resampling of the return (docs/udp-dj.md) to the 48 kHz of Opus. It is a
//! monitor for the DJ's ear, so linear is enough; the engine runs at 44.1 or 48 kHz.

pub(crate) struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// The next output, in input samples from the start of the next chunk; -1 is `prev`.
    at: f64,
    prev: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: f64::from(from.max(1)) / f64::from(to.max(1)), at: 0.0, prev: 0.0 }
    }

    /// Resample `input` onto the end of `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let Some(&last) = input.last() else { return };
        let n = input.len() as f64;
        while self.at < n - 1.0 {
            let i = self.at.floor();
            let frac = (self.at - i) as f32;
            let a = if i < 0.0 { self.prev } else { input[i as usize] };
            let b = input[(i + 1.0) as usize];
            out.push(a + (b - a) * frac);
            self.at += self.step;
        }
        self.at -= n;
        self.prev = last;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_rate_passes_through_in_any_chunks() {
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut r = Resampler::new(48_000, 48_000);
        let mut out = Vec::new();
        for chunk in input.chunks(7) {
            r.push(chunk, &mut out);
        }
        assert_eq!(out, input[..99]);
    }

    #[test]
    fn from_44100_gives_48000_and_follows_a_tone() {
        let tone = |t: f64| (std::f64::consts::TAU * 440.0 * t).sin() as f32;
        let input: Vec<f32> = (0..44_100).map(|i| tone(f64::from(i) / 44_100.0)).collect();
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        for chunk in input.chunks(441) {
            r.push(chunk, &mut out);
        }
        assert!((47_995..=48_000).contains(&out.len()), "{}", out.len());
        let worst = out.iter().enumerate().map(|(i, &y)| (y - tone(i as f64 / 48_000.0)).abs()).fold(0.0, f32::max);
        assert!(worst < 0.02, "{worst}");
    }
}
