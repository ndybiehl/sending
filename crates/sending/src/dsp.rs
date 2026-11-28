//! Small DSP helpers: resampling, channel mixing, noise suppression + VAD.

use crate::codec::FRAME;

/// Streaming linear-interpolation resampler. Only used when a device can't
/// run at 48 kHz (most can), so simplicity wins over ultimate quality.
pub struct Resampler {
    step: f64,
    pos: f64,
    prev: f32,
    bypass: bool,
}

impl Resampler {
    pub fn new(from_hz: u32, to_hz: u32) -> Self {
        Resampler {
            step: from_hz as f64 / to_hz as f64,
            pos: 0.0,
            prev: 0.0,
            bypass: from_hz == to_hz,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.bypass {
            out.extend_from_slice(input);
            return;
        }
        if input.is_empty() {
            return;
        }
        // Virtual signal v[0] = prev, v[k + 1] = input[k].
        let n = input.len() as f64;
        let v = |i: usize| if i == 0 { self.prev } else { input[i - 1] };
        while self.pos < n {
            let i = self.pos.floor() as usize;
            let f = (self.pos - i as f64) as f32;
            out.push(v(i) * (1.0 - f) + v(i + 1) * f);
            self.pos += self.step;
        }
        self.pos -= n;
        self.prev = input[input.len() - 1];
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
        let expect = 48_000.0;
        assert!((out.len() as f64 - expect).abs() < 3.0, "{}", out.len());
        let mut b = Resampler::new(48_000, 48_000);
        let mut o2 = Vec::new();
        b.process(&[1.0, 2.0], &mut o2);
        assert_eq!(o2, vec![1.0, 2.0]);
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
