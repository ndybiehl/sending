//! Short tones for the desktop window (a die, a level, an incoming file).
//!
//! Played on the default speaker, mixed by the operating system, and only
//! when the user asked for sound cues. A failure to open the device is
//! ignored: the call itself is never blocked by a chime. `SENDING_FAKE_AUDIO`
//! plays nothing.

use crate::audio::fake_audio;
use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Dice,
    Level,
    Offer,
}

/// Start a chime and return. Never panics.
pub fn play(cue: Cue) {
    if fake_audio() {
        return;
    }
    let _ = thread::Builder::new().name("cue".into()).spawn(move || {
        let _ = tone(cue);
    });
}

fn tone(cue: Cue) -> Result<()> {
    let (hz, ms) = match cue {
        Cue::Dice => (660.0, 90),
        Cue::Level => (523.0, 220),
        Cue::Offer => (392.0, 160),
    };
    let host = cpal::default_host();
    let dev = host.default_output_device().context("no speaker")?;
    let cfg = dev.default_output_config()?;
    let rate = cfg.sample_rate();
    let channels = cfg.channels() as usize;
    let fmt = cfg.sample_format();
    let sc = cfg.config();
    let stream = match fmt {
        SampleFormat::F32 => build::<f32>(&dev, sc, rate, channels, hz, ms)?,
        SampleFormat::I16 => build::<i16>(&dev, sc, rate, channels, hz, ms)?,
        SampleFormat::I32 => build::<i32>(&dev, sc, rate, channels, hz, ms)?,
        SampleFormat::U16 => build::<u16>(&dev, sc, rate, channels, hz, ms)?,
        _ => return Ok(()),
    };
    stream.play().context("starting chime")?;
    thread::sleep(Duration::from_millis(ms + 50));
    drop(stream);
    Ok(())
}

fn build<T>(
    dev: &cpal::Device,
    sc: StreamConfig,
    rate: u32,
    channels: usize,
    hz: f32,
    ms: u64,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let mut n = 0u64;
    let total = rate as u64 * ms / 1000;
    let stream = dev.build_output_stream(
        sc,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            for frame in out.chunks_mut(channels.max(1)) {
                let t = n as f32 / rate as f32;
                let env = if total == 0 || n >= total {
                    0.0
                } else {
                    1.0 - n as f32 / total as f32
                };
                let s = (t * hz * std::f32::consts::TAU).sin() * 0.12 * env;
                n = n.saturating_add(1);
                for c in frame.iter_mut() {
                    *c = T::from_sample(s);
                }
            }
        },
        |_| {},
        None,
    )?;
    Ok(stream)
}
