//! Automatic gain, so a quiet microphone comes up to a steady level and a
//! loud one does not clip.
//!
//! This is WebRTC's AGC2 (adaptive digital gain plus a limiter), from the
//! same pure-Rust `aec3` port as the echo canceller. It runs on 10 ms frames
//! at 48 kHz. Echo cancellation and noise suppression stay separate: this
//! stage only changes level, and either of the others can be off while this
//! stays on.

use crate::codec::{FRAME, SAMPLE_RATE};
use aec3::audio_processing::agc2::input_volume_controller::Config as InputVolumeConfig;
use aec3::audio_processing::audio_buffer::AudioBuffer;
use aec3::audio_processing::gain_controller2::{GainController2, GainController2Config};

const HALF: usize = FRAME / 2;

pub struct AutoGain {
    agc: GainController2,
    buf: AudioBuffer,
}

impl AutoGain {
    pub fn new() -> Self {
        let mut config = GainController2Config::default();
        // We do not steer the hardware volume knob. Digital gain only.
        config.input_volume_controller.enabled = false;
        config.adaptive_digital.enabled = true;
        let agc = GainController2::new(
            config,
            InputVolumeConfig::default(),
            SAMPLE_RATE as usize,
            1,
            true,
        );
        AutoGain {
            agc,
            buf: AudioBuffer::from_sample_rates(
                SAMPLE_RATE as usize,
                1,
                SAMPLE_RATE as usize,
                1,
                SAMPLE_RATE as usize,
            ),
        }
    }

    /// Bring one 20 ms, 48 kHz frame toward a speech level. Peaks stay in
    /// `-1.0..=1.0`. Silence stays silence.
    pub fn process(&mut self, frame: &mut [f32]) {
        if frame.len() != FRAME {
            return;
        }
        for half in frame.chunks_mut(HALF) {
            {
                let ch = self.buf.channel_mut(0);
                debug_assert_eq!(ch.len(), HALF, "AGC frame is {} samples", ch.len());
                for (d, s) in ch.iter_mut().zip(half.iter()) {
                    *d = s * 32768.0;
                }
            }
            self.agc.process(false, &mut self.buf);
            let ch = self.buf.channel(0);
            for (d, s) in half.iter_mut().zip(ch.iter()) {
                *d = (s / 32768.0).clamp(-1.0, 1.0);
            }
        }
    }
}

impl Default for AutoGain {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::rms;

    /// Voiced pulses the WebRTC VAD accepts as speech, with a pause every
    /// other 200 ms so the noise-floor estimate can fall. A pure tone never
    /// crosses the VAD threshold, and a signal with no pause is treated as
    /// noise, which is the controller refusing to boost it.
    fn voiced(k: usize, amp: f32) -> Vec<f32> {
        if (k / 10) % 2 == 1 {
            return vec![0.0; FRAME];
        }
        (0..FRAME)
            .map(|i| {
                let n = k * FRAME + i;
                let period = 150 + ((n / 2400) % 50);
                let phase = n % period;
                let gate = if phase < 36 {
                    (1.0 - phase as f32 / 36.0).powi(2)
                } else {
                    0.0
                };
                let t = n as f32 / SAMPLE_RATE as f32;
                let v = (t * 700.0 * std::f32::consts::TAU).sin()
                    + 0.55 * (t * 1220.0 * std::f32::consts::TAU).sin()
                    + 0.28 * (t * 2600.0 * std::f32::consts::TAU).sin();
                amp * gate * v
            })
            .collect()
    }

    #[test]
    fn raises_a_quiet_voice_and_does_not_clip() {
        let mut g = AutoGain::new();
        let mut before = 0.0f32;
        let mut after = 0.0f32;
        let mut peak = 0.0f32;
        let frames = 400;
        for k in 0..frames {
            let mut frame = voiced(k, 0.02);
            let raw = rms(&frame);
            g.process(&mut frame);
            peak = peak.max(frame.iter().fold(0.0f32, |m, s| m.max(s.abs())));
            // Last second, and only the bursts (the pauses are silence).
            if k >= frames - 50 && raw > 1e-4 {
                before += raw;
                after += rms(&frame);
            }
        }
        assert!(
            after > before * 2.0,
            "quiet speech was not raised: {after} vs {before}"
        );
        assert!(peak <= 1.0, "clipped at {peak}");
    }

    #[test]
    fn leaves_digital_silence_alone() {
        let mut g = AutoGain::new();
        let mut frame = vec![0.0f32; FRAME];
        for _ in 0..100 {
            g.process(&mut frame);
        }
        let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 1e-4, "silence became {peak}");
    }

    #[test]
    fn a_loud_voice_stays_inside_the_range() {
        let mut g = AutoGain::new();
        let mut peak = 0.0f32;
        for k in 0..150 {
            let mut frame = voiced(k, 0.55);
            g.process(&mut frame);
            peak = peak.max(frame.iter().fold(0.0f32, |m, s| m.max(s.abs())));
        }
        assert!(peak <= 1.0, "loud speech clipped at {peak}");
    }
}
