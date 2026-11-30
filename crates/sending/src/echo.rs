//! Acoustic echo cancellation, so you can use speakers instead of headphones.
//!
//! Your friend's voice comes out of your speakers and back into your
//! microphone. Without this, they hear themselves a moment later (or the
//! call howls). We feed WebRTC's AEC3 (a pure-Rust port) the audio we are
//! about to play (the "render" signal), and it removes that from what the
//! microphone picks up before we encode it.
//!
//! AEC3 works on 10 ms frames at 48 kHz; our frames are 20 ms, so each is
//! split in two. Its own noise suppressor is off (RNNoise already does that).

use crate::codec::{FRAME, SAMPLE_RATE};
use aec3::nodes::audio::AudioFormat;
use aec3::pipelines::linear::{self, LinearPipeline};

const HALF: usize = FRAME / 2;

pub struct EchoCanceller {
    pipe: LinearPipeline,
    out: Vec<f32>,
}

impl EchoCanceller {
    pub fn new() -> anyhow::Result<Self> {
        let format = AudioFormat::ten_ms(SAMPLE_RATE, 1);
        let pipe = linear::builder(format, format)
            // A typical speaker-to-mic round trip; AEC3 refines it on its own.
            .initial_delay_ms(60)
            .enable_noise_suppression(false)
            .enable_gain_controller2(false)
            .enable_high_pass_filter(true)
            .build()
            .map_err(|e| anyhow::anyhow!("echo canceller: {e:?}"))?;
        Ok(EchoCanceller {
            pipe,
            out: vec![0.0; HALF],
        })
    }

    /// Tell it what is about to be played (one 20 ms, 48 kHz frame).
    pub fn render(&mut self, frame: &[f32]) {
        if frame.len() != FRAME {
            return;
        }
        for half in frame.as_chunks::<HALF>().0 {
            let _ = self.pipe.handle_render_frame(half);
        }
    }

    /// Remove the echo from one 20 ms, 48 kHz microphone frame, in place.
    /// If the canceller is not ready yet, the frame is left as it was.
    pub fn capture(&mut self, frame: &mut [f32]) {
        if frame.len() != FRAME {
            return;
        }
        for half in frame.as_chunks_mut::<HALF>().0 {
            if let Ok(true) = self.pipe.process_capture_frame(half, &mut self.out) {
                half.copy_from_slice(&self.out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::rms;

    /// Speech-like far-end signal: broadband noise, coloured towards the
    /// voice band, with a syllable-rate envelope. (Pure tones are the classic
    /// worst case for any adaptive echo canceller and don't resemble speech.)
    fn far_end(k: usize) -> Vec<f32> {
        let mut x: u64 = 0x2545_F491_4F6C_DD1D ^ (k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut lp = 0.0f32;
        (0..FRAME)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let white = (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
                lp += 0.35 * (white - lp);
                let t = (k * FRAME + i) as f32 / SAMPLE_RATE as f32;
                let env = 0.55 + 0.45 * (t * 4.0 * std::f32::consts::TAU).sin();
                0.6 * env * lp
            })
            .collect()
    }

    #[test]
    fn removes_a_speaker_echo() {
        let mut aec = EchoCanceller::new().unwrap();
        // The "room": the mic hears the speaker 40 ms later at 60% volume.
        let delay = 40 * SAMPLE_RATE as usize / 1000;
        let mut played: Vec<f32> = vec![0.0; delay];
        let (mut before, mut after) = (0.0f32, 0.0f32);
        let frames = 400; // 8 seconds
        for k in 0..frames {
            let far = far_end(k);
            aec.render(&far);
            played.extend_from_slice(&far);
            let mut mic: Vec<f32> = played[k * FRAME..k * FRAME + FRAME]
                .iter()
                .map(|s| s * 0.6)
                .collect();
            let echo_level = rms(&mic);
            aec.capture(&mut mic);
            // Judge only after it has had a few seconds to converge.
            if k >= frames - 100 {
                before += echo_level;
                after += rms(&mic);
            }
        }
        let reduction_db = 20.0 * (before / after.max(1e-9)).log10();
        assert!(
            reduction_db > 15.0,
            "echo only reduced by {reduction_db:.1} dB"
        );
    }

    #[test]
    fn leaves_your_voice_when_nothing_is_playing() {
        let mut aec = EchoCanceller::new().unwrap();
        let mut kept = 0.0f32;
        let mut sent = 0.0f32;
        for k in 0..200 {
            aec.render(&vec![0.0; FRAME]);
            let mut mic = far_end(k);
            let level = rms(&mic);
            aec.capture(&mut mic);
            if k >= 100 {
                sent += level;
                kept += rms(&mic);
            }
        }
        assert!(
            kept > 0.7 * sent,
            "near-end speech was eaten: {kept} of {sent}"
        );
    }
}
