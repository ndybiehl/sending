//! Audio devices via cpal (CoreAudio on macOS, ALSA/PipeWire on Linux).

use crate::codec::{FRAME, SAMPLE_RATE};
use crate::dsp::{downmix, Resampler};
use crate::jitter::JitterBuffer;
use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig,
    SupportedStreamConfigRange,
};
use std::collections::VecDeque;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

pub fn list_devices() -> Result<(Vec<String>, Vec<String>)> {
    let host = cpal::default_host();
    let ins = host.input_devices()?.map(|d| d.to_string()).collect();
    let outs = host.output_devices()?.map(|d| d.to_string()).collect();
    Ok((ins, outs))
}

fn find(input: bool, name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match name {
        None => if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| {
            anyhow!(
                "no default {} device",
                if input { "input" } else { "output" }
            )
        }),
        Some(want) => {
            let mut devs: Box<dyn Iterator<Item = cpal::Device>> = if input {
                Box::new(host.input_devices()?)
            } else {
                Box::new(host.output_devices()?)
            };
            let want_l = want.to_lowercase();
            devs.find(|d| d.to_string().to_lowercase().contains(&want_l))
                .ok_or_else(|| {
                    anyhow!(
                        "no audio device matching `{want}` (see `{} devices`)",
                        crate::APP_NAME
                    )
                })
        }
    }
}

fn format_ok(f: SampleFormat) -> bool {
    matches!(
        f,
        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::I32 | SampleFormat::U16
    )
}

/// Prefer a native 48 kHz config (no resampling), fewest channels, f32.
fn pick(
    ranges: Vec<SupportedStreamConfigRange>,
    default: SupportedStreamConfig,
) -> SupportedStreamConfig {
    ranges
        .into_iter()
        .filter(|r| {
            format_ok(r.sample_format())
                && r.min_sample_rate() <= SAMPLE_RATE
                && r.max_sample_rate() >= SAMPLE_RATE
        })
        .min_by_key(|r| (r.channels(), r.sample_format() != SampleFormat::F32))
        .map(|r| r.with_sample_rate(SAMPLE_RATE))
        .unwrap_or(default)
}

pub struct Opened {
    pub stream: Stream,
    pub name: String,
    pub rate: u32,
    pub channels: u16,
}

/// Open the microphone; sends 48 kHz mono frames of `FRAME` samples to `tx`.
pub fn open_input(name: Option<&str>, tx: SyncSender<Vec<f32>>) -> Result<Opened> {
    let dev = find(true, name)?;
    let cfg = pick(
        dev.supported_input_configs()?.collect(),
        dev.default_input_config()?,
    );
    let fmt = cfg.sample_format();
    let sc: StreamConfig = cfg.config();
    let stream = match fmt {
        SampleFormat::F32 => build_input::<f32>(&dev, sc, tx)?,
        SampleFormat::I16 => build_input::<i16>(&dev, sc, tx)?,
        SampleFormat::I32 => build_input::<i32>(&dev, sc, tx)?,
        SampleFormat::U16 => build_input::<u16>(&dev, sc, tx)?,
        other => return Err(anyhow!("unsupported input sample format {other:?}")),
    };
    stream.play().context("starting microphone")?;
    Ok(Opened {
        stream,
        name: dev.to_string(),
        rate: sc.sample_rate,
        channels: sc.channels,
    })
}

fn build_input<T>(dev: &cpal::Device, sc: StreamConfig, tx: SyncSender<Vec<f32>>) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = sc.channels as usize;
    let mut rs = Resampler::new(sc.sample_rate, SAMPLE_RATE);
    let mut as_f32: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    let mut acc: Vec<f32> = Vec::with_capacity(FRAME * 4);
    let stream = dev.build_input_stream(
        sc,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            as_f32.clear();
            as_f32.extend(data.iter().map(|s| s.to_sample::<f32>()));
            mono.clear();
            downmix(&as_f32, ch, &mut mono);
            rs.process(&mono, &mut acc);
            while acc.len() >= FRAME {
                let frame: Vec<f32> = acc.drain(..FRAME).collect();
                let _ = tx.try_send(frame); // drop rather than block the audio thread
            }
        },
        |e| eprintln!("\r\nmicrophone error: {e}\r"),
        None,
    )?;
    Ok(stream)
}

/// Open the speaker, pulling 20 ms frames from the jitter buffer.
pub fn open_output(name: Option<&str>, jitter: Arc<Mutex<JitterBuffer>>) -> Result<Opened> {
    let dev = find(false, name)?;
    let cfg = pick(
        dev.supported_output_configs()?.collect(),
        dev.default_output_config()?,
    );
    let fmt = cfg.sample_format();
    let sc: StreamConfig = cfg.config();
    let stream = match fmt {
        SampleFormat::F32 => build_output::<f32>(&dev, sc, jitter)?,
        SampleFormat::I16 => build_output::<i16>(&dev, sc, jitter)?,
        SampleFormat::I32 => build_output::<i32>(&dev, sc, jitter)?,
        SampleFormat::U16 => build_output::<u16>(&dev, sc, jitter)?,
        other => return Err(anyhow!("unsupported output sample format {other:?}")),
    };
    stream.play().context("starting speaker")?;
    Ok(Opened {
        stream,
        name: dev.to_string(),
        rate: sc.sample_rate,
        channels: sc.channels,
    })
}

fn build_output<T>(
    dev: &cpal::Device,
    sc: StreamConfig,
    jitter: Arc<Mutex<JitterBuffer>>,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let ch = sc.channels as usize;
    let mut rs = Resampler::new(SAMPLE_RATE, sc.sample_rate);
    let mut queue: VecDeque<f32> = VecDeque::with_capacity(FRAME * 4);
    let mut frame = vec![0.0f32; FRAME];
    let mut resampled: Vec<f32> = Vec::with_capacity(FRAME * 2);
    let stream = dev.build_output_stream(
        sc,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let need = out.len() / ch;
            while queue.len() < need {
                match jitter.lock() {
                    Ok(mut j) => {
                        j.pop(&mut frame);
                    }
                    Err(_) => frame.fill(0.0),
                }
                resampled.clear();
                rs.process(&frame, &mut resampled);
                queue.extend(resampled.iter().copied());
            }
            for f in out.chunks_mut(ch) {
                let s = queue.pop_front().unwrap_or(0.0);
                for c in f.iter_mut() {
                    *c = T::from_sample(s);
                }
            }
        },
        |e| eprintln!("\r\nspeaker error: {e}\r"),
        None,
    )?;
    Ok(stream)
}
