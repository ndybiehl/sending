//! Small DSP helpers: resampling, channel mixing, noise suppression + VAD.

use crate::codec::FRAME;

/// Band-limited sample-rate converter: a Kaiser-windowed sinc filter
/// (32 taps at the output rate, 256 interpolated phases). Unlike linear
/// interpolation it does not alias: when converting down, everything above
/// the new Nyquist frequency is filtered out first, and when converting up
/// no mirror images are created. Delay is about 16 samples at the slower
/// rate (well under 1 ms at 16 kHz and up).
pub struct Resampler {
    bypass: bool,
    /// Input samples advanced per output sample.
    step: f64,
    /// Taps on each side of the output position.
    half: usize,
    /// Filter table: `PHASES + 1` rows of `2 * half` taps.
    table: Vec<f32>,
    /// Unconsumed input, including `half - 1` samples of history.
    buf: Vec<f32>,
    /// Position of the next output sample in `buf`.
    pos: f64,
}

const PHASES: usize = 256;
const HALF_TAPS: f64 = 16.0;
const KAISER_BETA: f64 = 8.0;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        let bypass = from_hz == to_hz;
        let step = from_hz as f64 / to_hz as f64;
        // Cutoff relative to the input rate: just under the lower Nyquist.
        let scale = (to_hz as f64 / from_hz as f64).min(1.0);
        let fc = 0.97 * scale;
        let half = (HALF_TAPS / scale).ceil() as usize;
        let width = 2 * half;
        let mut table = vec![0f32; (PHASES + 1) * width];
        let norm = bessel_i0(KAISER_BETA);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * width..(p + 1) * width];
            let mut sum = 0.0;
            for (j, tap) in row.iter_mut().enumerate() {
                // Distance from the output position to input sample j.
                let d = frac + (half - 1) as f64 - j as f64;
                let x = d / half as f64;
                let w = if x.abs() >= 1.0 {
                    0.0
                } else {
                    bessel_i0(KAISER_BETA * (1.0 - x * x).sqrt()) / norm
                };
                let arg = std::f64::consts::PI * fc * d;
                let sinc = if arg.abs() < 1e-9 {
                    1.0
                } else {
                    arg.sin() / arg
                };
                let v = fc * sinc * w;
                *tap = v as f32;
                sum += v;
            }
            // Unity gain at DC for every phase (no level wobble).
            for tap in row.iter_mut() {
                *tap = (*tap as f64 / sum) as f32;
            }
        }
        Resampler {
            bypass,
            step,
            half,
            table,
            buf: vec![0.0; half - 1],
            pos: (half - 1) as f64,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.bypass {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let width = 2 * self.half;
        loop {
            let i = self.pos.floor() as usize;
            if i + self.half >= self.buf.len() {
                break;
            }
            let frac = self.pos - i as f64;
            let ph = frac * PHASES as f64;
            let p0 = (ph.floor() as usize).min(PHASES - 1);
            let w = (ph - p0 as f64) as f32;
            let a = &self.table[p0 * width..(p0 + 1) * width];
            let b = &self.table[(p0 + 1) * width..(p0 + 2) * width];
            let src = &self.buf[i + 1 - self.half..=i + self.half];
            let mut acc = 0.0f32;
            for j in 0..width {
                acc += src[j] * (a[j] + (b[j] - a[j]) * w);
            }
            out.push(acc);
            self.pos += self.step;
        }
        // Drop input that no future output needs.
        let keep_from = (self.pos.floor() as usize).saturating_sub(self.half - 1);
        if keep_from > 0 {
            let keep_from = keep_from.min(self.buf.len());
            self.buf.drain(..keep_from);
            self.pos -= keep_from as f64;
        }
    }
}

/// Average interleaved channels down to mono.
pub fn downmix(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    for f in interleaved.chunks_exact(channels) {
        out.push(f.iter().sum::<f32>() / channels as f32);
    }
}

/// Copy mono samples onto every channel of an interleaved buffer.
pub fn upmix(mono: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(mono);
        return;
    }
    out.reserve(mono.len().saturating_mul(channels));
    for s in mono {
        for _ in 0..channels {
            out.push(*s);
        }
    }
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

/// RNNoise-based noise suppression (pure-Rust port, no network, no models
/// downloaded at runtime) that also yields a voice-activity probability.
pub struct Denoiser {
    state: Box<nnnoiseless::DenoiseState<'static>>,
    buf_in: [f32; nnnoiseless::FRAME_SIZE],
    buf_out: [f32; nnnoiseless::FRAME_SIZE],
}

impl Default for Denoiser {
    fn default() -> Self {
        Self::new()
    }
}

impl Denoiser {
    pub fn new() -> Self {
        Denoiser {
            state: nnnoiseless::DenoiseState::new(),
            buf_in: [0.0; nnnoiseless::FRAME_SIZE],
            buf_out: [0.0; nnnoiseless::FRAME_SIZE],
        }
    }

    /// Denoise one 20 ms frame in place; returns voice probability 0..1.
    pub fn process(&mut self, frame: &mut [f32]) -> f32 {
        assert_eq!(frame.len(), FRAME);
        let mut vad: f32 = 0.0;
        for chunk in frame.chunks_mut(nnnoiseless::FRAME_SIZE) {
            for (d, s) in self.buf_in.iter_mut().zip(chunk.iter()) {
                *d = s * 32768.0;
            }
            vad = vad.max(self.state.process_frame(&mut self.buf_out, &self.buf_in));
            for (d, s) in chunk.iter_mut().zip(self.buf_out.iter()) {
                *d = (s / 32768.0).clamp(-1.0, 1.0);
            }
        }
        vad
    }
}

/// Voice-activation gate with hangover so word endings aren't clipped.
pub struct VoiceGate {
    hang: u32,
    pub threshold: f32,
    pub hangover_frames: u32,
}

impl Default for VoiceGate {
    fn default() -> Self {
        VoiceGate {
            hang: 0,
            threshold: 0.6,
            hangover_frames: 20,
        }
    }
}

impl VoiceGate {
    /// `score`: VAD probability (with denoiser) or a scaled RMS level.
    pub fn update(&mut self, score: f32) -> bool {
        if score >= self.threshold {
            self.hang = self.hangover_frames;
            true
        } else if self.hang > 0 {
            self.hang -= 1;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_length_and_bypass() {
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = Vec::new();
        for _ in 0..100 {
            r.process(&[0.5; 441], &mut out);
        }
        // One second in, one second out, minus the filter's short delay.
        let expect = 48_000.0;
        assert!((out.len() as f64 - expect).abs() < 40.0, "{}", out.len());
        let mut b = Resampler::new(48_000, 48_000);
        let mut o2 = Vec::new();
        b.process(&[1.0, 2.0], &mut o2);
        assert_eq!(o2, vec![1.0, 2.0]);
    }

    fn tone(hz: f32, rate: u32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * 0.5)
            .collect()
    }

    fn convert(from: u32, to: u32, x: &[f32]) -> Vec<f32> {
        let mut r = Resampler::new(from, to);
        let mut out = Vec::new();
        // Odd chunk sizes, like real device callbacks.
        for c in x.chunks(441) {
            r.process(c, &mut out);
        }
        out
    }

    #[test]
    fn resampler_keeps_voice_clean() {
        // Rates a call actually meets: Bluetooth HFP (16 or 24 kHz), CD
        // (44.1), and the 48 kHz pipeline. Both directions.
        for (from, to) in [
            (16_000, 48_000),
            (24_000, 48_000),
            (44_100, 48_000),
            (48_000, 48_000),
            (48_000, 16_000),
            (48_000, 24_000),
            (48_000, 44_100),
            (16_000, 16_000),
            (24_000, 24_000),
            (44_100, 44_100),
        ] {
            let out = convert(from, to, &tone(1_000.0, from, from as usize));
            let tail = &out[out.len() / 4..];
            // Level preserved (0.5 peak sine -> RMS 0.354).
            let level = rms(tail);
            assert!((level - 0.3536).abs() < 0.01, "{from}->{to}: {level}");
            // Still 1 kHz: count zero crossings.
            let zc = tail
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count();
            let hz = zc as f32 / 2.0 / (tail.len() as f32 / to as f32);
            assert!((hz - 1_000.0).abs() < 5.0, "{from}->{to}: {hz} Hz");
        }
    }

    #[test]
    fn stereo_downmix_resample_upmix_keeps_the_tone() {
        // 24 kHz stereo in (an AirPods output shape, used here as the
        // capture side), 48 kHz mono in the pipeline, stereo back out.
        let frames = 24_000usize;
        let mut interleaved = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (i as f32 * 1_000.0 * std::f32::consts::TAU / 24_000.0).sin() * 0.5;
            interleaved.push(s);
            interleaved.push(s * 0.5);
        }
        let mut mono = Vec::new();
        downmix(&interleaved, 2, &mut mono);
        assert_eq!(mono.len(), frames);
        let mut at_48 = Vec::new();
        Resampler::new(24_000, 48_000).process(&mono, &mut at_48);
        let mut stereo = Vec::new();
        upmix(&at_48, 2, &mut stereo);
        assert_eq!(stereo.len(), at_48.len() * 2);
        let tail = &at_48[at_48.len() / 4..];
        let level = rms(tail);
        // (0.5 + 0.25) / 2 = 0.375 peak, RMS 0.265.
        assert!((level - 0.2652).abs() < 0.02, "{level}");
        assert!((stereo[200] - stereo[201]).abs() < 1e-6);
    }

    #[test]
    fn downmix_averages_and_upmix_copies() {
        let mut mono = Vec::new();
        downmix(&[0.0, 1.0, 0.2, 0.6], 2, &mut mono);
        assert_eq!(mono, vec![0.5, 0.4]);
        let mut stereo = Vec::new();
        upmix(&mono, 2, &mut stereo);
        assert_eq!(stereo, vec![0.5, 0.5, 0.4, 0.4]);
        let mut same = Vec::new();
        downmix(&[1.0, 2.0], 1, &mut same);
        assert_eq!(same, vec![1.0, 2.0]);
    }

    #[test]
    fn resampler_removes_what_cannot_be_represented() {
        // 18 kHz can't exist at 24 kHz (Nyquist 12 kHz). Linear interpolation
        // would fold it down to an audible 6 kHz whistle; this must not.
        let out = convert(48_000, 24_000, &tone(18_000.0, 48_000, 48_000));
        let level = rms(&out[out.len() / 4..]);
        assert!(level < 0.005, "aliasing leaked through: {level}");
    }

    #[test]
    fn gate_hangover() {
        let mut g = VoiceGate {
            threshold: 0.5,
            hangover_frames: 2,
            ..Default::default()
        };
        assert!(!g.update(0.1));
        assert!(g.update(0.9));
        assert!(g.update(0.1));
        assert!(g.update(0.1));
        assert!(!g.update(0.1));
    }
}
