//! Audio devices via cpal (CoreAudio on macOS, ALSA/PipeWire on Linux).
//!
//! The call pipeline (echo cancellation, noise suppression, gain, Opus) is
//! 48 kHz mono. The hardware is not. Bluetooth headsets in particular pick
//! their own rate: AirPods sit at 48 kHz while idle and drop to 16 or 24 kHz
//! when the microphone opens (the headset switches from music to the call
//! profile). Asking CoreAudio to retune them to 48 kHz makes it wait on
//! `kAudioDevicePropertyNominalSampleRate`, and that wait ends with
//! "Sample rate update timed out".
//!
//! So a stream is opened at the device's current format
//! (`default_input_config` / `default_output_config`), whatever the rate and
//! channel count. [`InputPump`] / [`OutputPump`] resample in software.
//! The speaker pulls 48 kHz frames from the jitter buffer *before* resampling,
//! and that pull is what the echo canceller hears as the far end, so the
//! reference stays aligned with the microphone frames even when the two
//! devices run at different rates.
//!
//! If the rate changes mid-call, or the headset is unplugged, the stream
//! errors or the next poll sees a different format and the stream is rebuilt.
//! A device that cannot be opened does not end the call: the other direction
//! keeps going, and a note names the device that failed.

use crate::codec::{FRAME, SAMPLE_RATE};
use crate::dsp::{downmix, Resampler};
use crate::jitter::JitterBuffer;
use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// How often a healthy stream is checked, and how long to wait after a
/// failure so a headset can publish its new rate before we open again.
const POLL: Duration = Duration::from_millis(200);
const SETTLE: Duration = Duration::from_millis(250);
/// Bound a mistaken hardware rate change. A matching rate returns at once.
const OPEN_TIMEOUT: Duration = Duration::from_millis(300);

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

fn to_cands(iter: impl Iterator<Item = cpal::SupportedStreamConfigRange>) -> Vec<Cand> {
    iter.map(|r| Cand {
        channels: r.channels(),
        min_hz: r.min_sample_rate(),
        max_hz: r.max_sample_rate(),
        format: r.sample_format(),
    })
    .collect()
}

fn format_ok(f: SampleFormat) -> bool {
    matches!(
        f,
        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::I32 | SampleFormat::U16
    )
}

/// One supported (or current) layout. The rate is whatever the device is
/// using, never a rate we wish it used.
#[derive(Clone, Copy, Debug)]
struct Cand {
    channels: u16,
    min_hz: u32,
    max_hz: u32,
    format: SampleFormat,
}

/// Channel count and sample format to open at `current_hz`.
///
/// The returned rate is not in this function: it is always `current_hz`.
/// A supported range that merely *contains* 48 kHz must not win, or CoreAudio
/// will try to retune the hardware.
fn resolve(
    current_hz: u32,
    current_ch: u16,
    current_fmt: SampleFormat,
    ranges: &[Cand],
) -> Result<(u16, SampleFormat), String> {
    if current_hz == 0 || current_ch == 0 {
        return Err("the device has no current format".into());
    }
    if format_ok(current_fmt) {
        return Ok((current_ch, current_fmt));
    }
    let mut best: Option<&Cand> = None;
    for r in ranges {
        if !format_ok(r.format) || r.min_hz > current_hz || r.max_hz < current_hz {
            continue;
        }
        let better = match best {
            None => true,
            Some(b) => {
                let same = r.channels == current_ch;
                let best_same = b.channels == current_ch;
                if same != best_same {
                    same
                } else if (r.format == SampleFormat::F32) != (b.format == SampleFormat::F32) {
                    r.format == SampleFormat::F32
                } else {
                    r.channels < b.channels
                }
            }
        };
        if better {
            best = Some(r);
        }
    }
    match best {
        Some(r) => Ok((r.channels, r.format)),
        None => Err(format!(
            "no supported format at the device's current {current_hz} Hz"
        )),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Format {
    name: String,
    rate: u32,
    channels: u16,
    sample_format: SampleFormat,
}

#[derive(Clone, Debug)]
struct Snap {
    format: Format,
    /// Set when `preferred` was not connected and this is the default device.
    fell_back_from: Option<String>,
}

/// `probe` failed. `device` is the name to show the user.
struct Miss {
    device: String,
    detail: String,
}

fn miss(detail: String, preferred: Option<&str>, fallback: &str) -> Miss {
    let device = preferred
        .map(str::to_string)
        .or_else(|| {
            detail
                .split_once(": ")
                .map(|(name, _)| name.to_string())
                .filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| fallback.to_string());
    Miss { device, detail }
}

#[derive(Clone, Copy, Debug)]
enum Role {
    Mic,
    Speaker,
}

impl Role {
    fn noun(self) -> &'static str {
        match self {
            Role::Mic => "microphone",
            Role::Speaker => "speaker",
        }
    }

    fn missing(self) -> &'static str {
        match self {
            Role::Mic => "the default microphone",
            Role::Speaker => "the default speaker",
        }
    }
}

fn short_reason(err: &str) -> String {
    let lower = err.to_lowercase();
    if lower.contains("sample rate") {
        return "it would not change sample rate, so the hardware rate was left alone".into();
    }
    if lower.contains("not available")
        || lower.contains("disconnected")
        || lower.contains("unavailable")
    {
        return "it disconnected".into();
    }
    let one = err.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 140 {
        let cut: String = one.chars().take(140).collect();
        format!("{cut}...")
    } else if one.is_empty() {
        "it could not be opened".into()
    } else {
        one
    }
}

fn notice_down(role: Role, device: &str, err: &str) -> String {
    let why = short_reason(err);
    match role {
        Role::Mic => {
            format!("No microphone ({device}): {why}. You can still hear the call.")
        }
        Role::Speaker => {
            format!("No speaker ({device}): {why}. You can still talk.")
        }
    }
}

fn notice_up(role: Role, prev: Option<&Snap>, now: &Snap, was_down: bool) -> Option<String> {
    if let Some(prev) = prev {
        if prev.format.name == now.format.name
            && (prev.format.rate != now.format.rate || prev.format.channels != now.format.channels)
        {
            return Some(format!(
                "{} changed to {} Hz, {} ch. The call kept going.",
                now.format.name, now.format.rate, now.format.channels
            ));
        }
        if prev.format.name != now.format.name {
            if let Some(from) = &now.fell_back_from {
                return Some(format!(
                    "{from} is unavailable. Using {} ({} Hz) for the {}.",
                    now.format.name,
                    now.format.rate,
                    role.noun()
                ));
            }
            return Some(format!(
                "Using {} for the {} now ({} Hz).",
                now.format.name,
                role.noun(),
                now.format.rate
            ));
        }
    } else if let Some(from) = &now.fell_back_from {
        return Some(format!(
            "{from} is unavailable. Using {} ({} Hz) for the {}.",
            now.format.name,
            now.format.rate,
            role.noun()
        ));
    }
    if was_down {
        return Some(format!(
            "{} is back ({} Hz).",
            now.format.name, now.format.rate
        ));
    }
    None
}

/// Device-rate interleaved samples in, 48 kHz mono frames of [`FRAME`] out.
struct InputPump {
    channels: usize,
    resampler: Resampler,
    mono: Vec<f32>,
    pending: Vec<f32>,
}

impl InputPump {
    fn new(rate: u32, channels: u16) -> Self {
        InputPump {
            channels: usize::from(channels.max(1)),
            resampler: Resampler::new(rate.max(1), SAMPLE_RATE),
            mono: Vec::new(),
            pending: Vec::with_capacity(FRAME * 4),
        }
    }

    /// `emit` receives one pipeline frame and must not keep the slice.
    fn push(&mut self, interleaved: &[f32], mut emit: impl FnMut(&[f32])) {
        self.mono.clear();
        downmix(interleaved, self.channels, &mut self.mono);
        self.resampler.process(&self.mono, &mut self.pending);
        while self.pending.len() >= FRAME {
            emit(&self.pending[..FRAME]);
            self.pending.drain(..FRAME);
        }
    }
}

/// 48 kHz mono frames in, device-rate interleaved samples out.
///
/// `pull` is handed a pipeline frame (the far-end reference) and only then
/// are those samples resampled to the device rate.
struct OutputPump {
    channels: usize,
    resampler: Resampler,
    queue: VecDeque<f32>,
    frame: Vec<f32>,
    resampled: Vec<f32>,
}

impl OutputPump {
    fn new(rate: u32, channels: u16) -> Self {
        OutputPump {
            channels: usize::from(channels.max(1)),
            resampler: Resampler::new(SAMPLE_RATE, rate.max(1)),
            queue: VecDeque::with_capacity(FRAME * 4),
            frame: vec![0.0; FRAME],
            resampled: Vec::with_capacity(FRAME * 2),
        }
    }

    fn fill_device<T>(&mut self, out: &mut [T], mut pull: impl FnMut(&mut [f32]))
    where
        T: SizedSample + FromSample<f32>,
    {
        let ch = self.channels;
        let need = out.len().div_ceil(ch);
        while self.queue.len() < need {
            pull(&mut self.frame);
            self.resampled.clear();
            self.resampler.process(&self.frame, &mut self.resampled);
            self.queue.extend(self.resampled.iter().copied());
        }
        for frame in out.chunks_mut(ch) {
            let s = self.queue.pop_front().unwrap_or(0.0);
            for c in frame.iter_mut() {
                *c = T::from_sample(s);
            }
        }
    }
}

struct Wake {
    flag: Mutex<bool>,
    cv: Condvar,
}

impl Wake {
    fn new() -> Self {
        Wake {
            flag: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn poke(&self) {
        let mut guard = self.flag.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        self.cv.notify_one();
    }

    /// `false` when `stop` is set.
    fn wait(&self, stop: &AtomicBool, dur: Duration) -> bool {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let mut guard = self.flag.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + dur;
        while !*guard && !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next, status) = self
                .cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
            if status.timed_out() {
                break;
            }
        }
        *guard = false;
        !stop.load(Ordering::Relaxed)
    }
}

struct Ready {
    flag: Mutex<bool>,
    cv: Condvar,
}

impl Ready {
    fn new() -> Self {
        Ready {
            flag: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn signal(&self) {
        let mut guard = self.flag.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        self.cv.notify_all();
    }

    fn wait(&self, dur: Duration) {
        let mut guard = self.flag.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + dur;
        while !*guard {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next, status) = self
                .cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next;
            if status.timed_out() {
                break;
            }
        }
    }
}

/// A stream error tagged with the generation that opened the stream, so a
/// late callback from a stream we already dropped is ignored.
struct Fault {
    gen: AtomicU64,
    slot: Mutex<Option<(u64, String)>>,
    wake: Arc<Wake>,
}

impl Fault {
    fn new(wake: Arc<Wake>) -> Self {
        Fault {
            gen: AtomicU64::new(0),
            slot: Mutex::new(None),
            wake,
        }
    }

    fn bump(&self) -> u64 {
        let gen = self.gen.fetch_add(1, Ordering::AcqRel) + 1;
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
        gen
    }

    fn raise(&self, gen: u64, msg: String) {
        if self.gen.load(Ordering::Acquire) != gen {
            return;
        }
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if self.gen.load(Ordering::Acquire) != gen {
            return;
        }
        *slot = Some((gen, msg));
        drop(slot);
        self.wake.poke();
    }

    fn take(&self, gen: u64) -> Option<String> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        match slot.take() {
            Some((g, msg)) if g == gen => Some(msg),
            other => {
                *slot = other;
                None
            }
        }
    }
}

#[derive(Clone)]
struct Surface {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    label: Arc<Mutex<String>>,
    warning: Arc<Mutex<Option<String>>>,
    notices: Arc<Mutex<VecDeque<String>>>,
}

impl Surface {
    fn push(&self, msg: String) {
        let mut q = self.notices.lock().unwrap_or_else(|e| e.into_inner());
        if q.back().is_some_and(|last| last == &msg) {
            return;
        }
        q.push_back(msg);
        while q.len() > 32 {
            q.pop_front();
        }
    }

    fn set_down(&self, device: &str, msg: String) {
        *self.warning.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
        *self.label.lock().unwrap_or_else(|e| e.into_inner()) = format!("unavailable ({device})");
        self.push(msg);
    }

    fn set_up(&self, snap: &Snap) {
        *self.warning.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.label.lock().unwrap_or_else(|e| e.into_inner()) =
            format!("{} ({} Hz)", snap.format.name, snap.format.rate);
    }
}

#[derive(Clone, Copy)]
struct Timing {
    poll: Duration,
    settle: Duration,
}

const LIVE: Timing = Timing {
    poll: POLL,
    settle: SETTLE,
};

trait Backend: Send {
    type Running;
    fn probe(&mut self) -> Result<Snap, Miss>;
    fn start(&mut self, fault: &Arc<Fault>, gen: u64) -> Result<(Snap, Self::Running), String>;
    /// One silent pipeline frame. Used while the microphone stream is down so
    /// the call still sends a steady packet stream (receive-only, but the
    /// wire shape matches a muted mic).
    fn idle(&mut self) {}
}

/// Wait `dur`, sending microphone silence every 20 ms when `idle` is set.
/// `false` when the call is ending.
fn pause<B: Backend>(
    role: Role,
    backend: &mut B,
    surface: &Surface,
    dur: Duration,
    idle: bool,
) -> bool {
    if !(idle && matches!(role, Role::Mic)) {
        return surface.wake.wait(&surface.stop, dur);
    }
    let end = Instant::now() + dur;
    loop {
        let now = Instant::now();
        if now >= end {
            return !surface.stop.load(Ordering::Relaxed);
        }
        backend.idle();
        let slice = Duration::from_millis(20).min(end - now);
        if !surface.wake.wait(&surface.stop, slice) {
            return false;
        }
    }
}

fn watch<B: Backend>(
    role: Role,
    mut backend: B,
    timing: Timing,
    ready: Arc<Ready>,
    surface: Surface,
    fault: Arc<Fault>,
) {
    let mut current: Option<Snap> = None;
    let mut running: Option<B::Running> = None;
    let mut open_gen = 0u64;
    let mut attempts = 0u32;
    let mut was_down = false;
    let mut ready_sent = false;
    let mut pending_fault: Option<String> = None;
    let mut backoff = timing.settle;

    while !surface.stop.load(Ordering::Relaxed) {
        if let Some(msg) = fault.take(open_gen) {
            running = None;
            pending_fault = Some(msg);
            if !pause(role, &mut backend, &surface, timing.settle, true) {
                break;
            }
            continue;
        }
        let snap = match backend.probe() {
            Ok(snap) => snap,
            Err(missed) => {
                running = None;
                let device = current
                    .take()
                    .map(|s| s.format.name)
                    .unwrap_or(missed.device);
                let msg = notice_down(
                    role,
                    &device,
                    &pending_fault.take().unwrap_or(missed.detail),
                );
                surface.set_down(&device, msg);
                was_down = true;
                signal_ready(&ready, &mut ready_sent);
                if !pause(role, &mut backend, &surface, backoff, true) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(1));
                continue;
            }
        };
        let changed = current
            .as_ref()
            .map(|c| c.format != snap.format)
            .unwrap_or(true);
        if running.is_some() && !changed {
            backoff = timing.settle;
            if !surface.wake.wait(&surface.stop, timing.poll) {
                break;
            }
            continue;
        }
        running = None;
        let gen = fault.bump();
        match backend.start(&fault, gen) {
            Ok((actual, hold)) => {
                let announce = attempts > 0 || actual.fell_back_from.is_some();
                if announce {
                    let prev = if attempts > 0 { current.as_ref() } else { None };
                    if let Some(msg) = notice_up(role, prev, &actual, was_down) {
                        surface.push(msg);
                    }
                }
                attempts += 1;
                was_down = false;
                pending_fault = None;
                backoff = timing.settle;
                surface.set_up(&actual);
                current = Some(actual);
                running = Some(hold);
                open_gen = gen;
                signal_ready(&ready, &mut ready_sent);
                if !surface.wake.wait(&surface.stop, timing.poll) {
                    break;
                }
            }
            Err(e) => {
                let why = pending_fault.take().unwrap_or(e);
                let msg = notice_down(role, &snap.format.name, &why);
                surface.set_down(&snap.format.name, msg);
                was_down = true;
                attempts += 1;
                current = None;
                open_gen = gen;
                signal_ready(&ready, &mut ready_sent);
                if !pause(role, &mut backend, &surface, backoff, true) {
                    break;
                }
                backoff = (backoff * 2).min(Duration::from_secs(1));
            }
        }
    }
    signal_ready(&ready, &mut ready_sent);
    drop(running);
}

fn signal_ready(ready: &Ready, sent: &mut bool) {
    if !*sent {
        ready.signal();
        *sent = true;
    }
}

/// A live microphone or speaker. Dropping it stops the stream.
///
/// Opening does not fail the call. While the device is down, [`warning`]
/// names it and the other direction keeps running. [`take_notices`] is the
/// one-line history (rate changes, hot-swap, recovery).
pub struct Opened {
    stop: Arc<AtomicBool>,
    wake: Arc<Wake>,
    thread: Option<JoinHandle<()>>,
    label: Arc<Mutex<String>>,
    warning: Arc<Mutex<Option<String>>>,
    notices: Arc<Mutex<VecDeque<String>>>,
    /// Keeps the capture channel open for the whole call, including while
    /// the microphone is down or the stream is being rebuilt.
    _tx: Option<SyncSender<Vec<f32>>>,
}

impl Opened {
    /// Device name, plus the rate while it is open (`AirPods Pro (24000 Hz)`).
    pub fn name(&self) -> String {
        self.label.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Set while this side cannot run. The call should stay up.
    pub fn warning(&self) -> Option<String> {
        self.warning
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn take_notices(&self) -> Vec<String> {
        let mut q = self.notices.lock().unwrap_or_else(|e| e.into_inner());
        q.drain(..).collect()
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.wake.poke();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn spawn_watch<B: Backend + 'static>(
    role: Role,
    backend: B,
    timing: Timing,
    tx: Option<SyncSender<Vec<f32>>>,
) -> Opened {
    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(Wake::new());
    let label = Arc::new(Mutex::new(role.missing().to_string()));
    let warning: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let notices = Arc::new(Mutex::new(VecDeque::new()));
    let surface = Surface {
        stop: stop.clone(),
        wake: wake.clone(),
        label: label.clone(),
        warning: warning.clone(),
        notices: notices.clone(),
    };
    let fault = Arc::new(Fault::new(wake.clone()));
    let ready = Arc::new(Ready::new());
    let ready_for_thread = ready.clone();
    let thread = thread::Builder::new()
        .name(role.noun().into())
        .spawn(move || watch(role, backend, timing, ready_for_thread, surface, fault))
        .ok();
    if thread.is_some() {
        ready.wait(Duration::from_secs(2));
    } else {
        let msg = notice_down(role, role.missing(), "the audio thread did not start");
        *warning.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg.clone());
        *label.lock().unwrap_or_else(|e| e.into_inner()) =
            format!("unavailable ({})", role.missing());
        let mut q = notices.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(msg);
    }
    Opened {
        stop,
        wake,
        thread,
        label,
        warning,
        notices,
        _tx: tx,
    }
}

fn locate(input: bool, preferred: Option<&str>) -> Result<(cpal::Device, Option<String>), String> {
    if let Some(want) = preferred {
        if let Ok(dev) = find(input, Some(want)) {
            return Ok((dev, None));
        }
        return match find(input, None) {
            Ok(dev) => Ok((dev, Some(want.to_string()))),
            Err(e) => Err(format!(
                "{want} is unavailable, and no other {} is connected ({e})",
                if input { "microphone" } else { "speaker" }
            )),
        };
    }
    find(input, None)
        .map(|dev| (dev, None))
        .map_err(|e| e.to_string())
}

/// The device's current format. The sample rate on the returned config is
/// that current rate, never [`SAMPLE_RATE`], unless the hardware is already
/// there.
fn current_config(dev: &cpal::Device, input: bool) -> Result<(Format, StreamConfig), String> {
    let name = dev.to_string();
    let def = if input {
        dev.default_input_config()
    } else {
        dev.default_output_config()
    }
    .map_err(|e| format!("{name}: {e}"))?;
    if def.sample_rate() == 0 || def.channels() == 0 {
        return Err(format!("{name}: the device has no current format"));
    }
    if format_ok(def.sample_format()) {
        let format = Format {
            name,
            rate: def.sample_rate(),
            channels: def.channels(),
            sample_format: def.sample_format(),
        };
        return Ok((format, def.config()));
    }
    let ranges = if input {
        dev.supported_input_configs()
            .map(to_cands)
            .unwrap_or_default()
    } else {
        dev.supported_output_configs()
            .map(to_cands)
            .unwrap_or_default()
    };
    let (channels, sample_format) = resolve(
        def.sample_rate(),
        def.channels(),
        def.sample_format(),
        &ranges,
    )
    .map_err(|e| format!("{name}: {e}"))?;
    let format = Format {
        name,
        rate: def.sample_rate(),
        channels,
        sample_format,
    };
    // Same rate the device reported. `with_sample_rate(48_000)` is what
    // timed out on AirPods.
    let config = StreamConfig {
        channels,
        sample_rate: def.sample_rate(),
        buffer_size: cpal::BufferSize::Default,
    };
    Ok((format, config))
}

fn inspect(
    input: bool,
    preferred: Option<&str>,
) -> Result<(cpal::Device, Snap, StreamConfig), String> {
    let (dev, fell_back_from) = locate(input, preferred)?;
    let (format, mut config) = current_config(&dev, input)?;
    config.sample_rate = format.rate;
    config.channels = format.channels;
    Ok((
        dev,
        Snap {
            format,
            fell_back_from,
        },
        config,
    ))
}

fn on_error(fault: Arc<Fault>, gen: u64) -> impl FnMut(cpal::Error) + Send + 'static {
    move |err| fault.raise(gen, err.to_string())
}

struct HostIn {
    preferred: Option<String>,
    tx: SyncSender<Vec<f32>>,
}

impl Backend for HostIn {
    type Running = Stream;

    fn idle(&mut self) {
        let _ = self.tx.try_send(vec![0.0; FRAME]);
    }

    fn probe(&mut self) -> Result<Snap, Miss> {
        match inspect(true, self.preferred.as_deref()) {
            Ok((_dev, snap, _config)) => Ok(snap),
            Err(detail) => Err(miss(
                detail,
                self.preferred.as_deref(),
                "the default microphone",
            )),
        }
    }

    fn start(&mut self, fault: &Arc<Fault>, gen: u64) -> Result<(Snap, Stream), String> {
        let (dev, snap, config) = inspect(true, self.preferred.as_deref())?;
        let stream = match snap.format.sample_format {
            SampleFormat::F32 => {
                build_input::<f32>(&dev, &snap.format, &config, self.tx.clone(), fault, gen)?
            }
            SampleFormat::I16 => {
                build_input::<i16>(&dev, &snap.format, &config, self.tx.clone(), fault, gen)?
            }
            SampleFormat::I32 => {
                build_input::<i32>(&dev, &snap.format, &config, self.tx.clone(), fault, gen)?
            }
            SampleFormat::U16 => {
                build_input::<u16>(&dev, &snap.format, &config, self.tx.clone(), fault, gen)?
            }
            other => return Err(format!("unsupported input sample format {other:?}")),
        };
        stream
            .play()
            .map_err(|e| format!("{}: {e}", snap.format.name))?;
        Ok((snap, stream))
    }
}

fn build_input<T>(
    dev: &cpal::Device,
    fmt: &Format,
    config: &StreamConfig,
    tx: SyncSender<Vec<f32>>,
    fault: &Arc<Fault>,
    gen: u64,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut pump = InputPump::new(fmt.rate, fmt.channels);
    let mut as_f32 = Vec::new();
    let stream = dev
        .build_input_stream(
            *config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                as_f32.clear();
                as_f32.extend(data.iter().map(|s| s.to_sample::<f32>()));
                pump.push(&as_f32, |frame| {
                    let _ = tx.try_send(frame.to_vec());
                });
            },
            on_error(fault.clone(), gen),
            Some(OPEN_TIMEOUT),
        )
        .map_err(|e| e.to_string())?;
    Ok(stream)
}

struct HostOut {
    preferred: Option<String>,
    jitter: Arc<Mutex<JitterBuffer>>,
}

impl Backend for HostOut {
    type Running = Stream;

    fn probe(&mut self) -> Result<Snap, Miss> {
        match inspect(false, self.preferred.as_deref()) {
            Ok((_dev, snap, _config)) => Ok(snap),
            Err(detail) => Err(miss(
                detail,
                self.preferred.as_deref(),
                "the default speaker",
            )),
        }
    }

    fn start(&mut self, fault: &Arc<Fault>, gen: u64) -> Result<(Snap, Stream), String> {
        let (dev, snap, config) = inspect(false, self.preferred.as_deref())?;
        let stream = match snap.format.sample_format {
            SampleFormat::F32 => {
                build_output::<f32>(&dev, &snap.format, &config, self.jitter.clone(), fault, gen)?
            }
            SampleFormat::I16 => {
                build_output::<i16>(&dev, &snap.format, &config, self.jitter.clone(), fault, gen)?
            }
            SampleFormat::I32 => {
                build_output::<i32>(&dev, &snap.format, &config, self.jitter.clone(), fault, gen)?
            }
            SampleFormat::U16 => {
                build_output::<u16>(&dev, &snap.format, &config, self.jitter.clone(), fault, gen)?
            }
            other => return Err(format!("unsupported output sample format {other:?}")),
        };
        stream
            .play()
            .map_err(|e| format!("{}: {e}", snap.format.name))?;
        Ok((snap, stream))
    }
}

fn build_output<T>(
    dev: &cpal::Device,
    fmt: &Format,
    config: &StreamConfig,
    jitter: Arc<Mutex<JitterBuffer>>,
    fault: &Arc<Fault>,
    gen: u64,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut pump = OutputPump::new(fmt.rate, fmt.channels);
    let stream = dev
        .build_output_stream(
            *config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                // pop() taps the 48 kHz mix for the echo canceller. Resample
                // only after that, so AEC never sees the device rate.
                pump.fill_device(out, |frame| match jitter.lock() {
                    Ok(mut j) => {
                        j.pop(frame);
                    }
                    Err(poisoned) => {
                        poisoned.into_inner().pop(frame);
                    }
                });
            },
            on_error(fault.clone(), gen),
            Some(OPEN_TIMEOUT),
        )
        .map_err(|e| e.to_string())?;
    Ok(stream)
}

/// Open the microphone. Frames written to `tx` are 48 kHz mono, [`FRAME`]
/// samples each, whatever rate and channel count the device is actually at.
///
/// This returns even when the device cannot be opened. The call stays up
/// (receive-only) and [`Opened::warning`] says which device failed. The
/// stream is rebuilt if the headset changes rate or is swapped.
pub fn open_input(name: Option<&str>, tx: SyncSender<Vec<f32>>) -> Opened {
    if fake_audio() {
        return fake_input(tx);
    }
    let hold = tx.clone();
    let backend = HostIn {
        preferred: name.map(str::to_string),
        tx,
    };
    spawn_watch(Role::Mic, backend, LIVE, Some(hold))
}

/// Open the speaker. It pulls 48 kHz frames from `jitter` and resamples to
/// the device's current rate. A failure leaves the call up (send-only).
pub fn open_output(name: Option<&str>, jitter: Arc<Mutex<JitterBuffer>>) -> Opened {
    if fake_audio() {
        return fake_output(jitter);
    }
    let backend = HostOut {
        preferred: name.map(str::to_string),
        jitter,
    };
    spawn_watch(Role::Speaker, backend, LIVE, None)
}

/// For developing and testing the app without touching any audio device
/// (no microphone permission, nothing played): `SENDING_FAKE_AUDIO=1`. The
/// "microphone" sends a quiet tone, the "speaker" drains the call's audio on
/// a 20 ms clock and discards it.
pub fn fake_audio() -> bool {
    std::env::var_os("SENDING_FAKE_AUDIO").is_some_and(|v| v == "1")
}

fn fake_input(tx: SyncSender<Vec<f32>>) -> Opened {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let hold = tx.clone();
    let thread = thread::Builder::new()
        .name("fake-microphone".into())
        .spawn(move || {
            let start = Instant::now();
            let mut k = 0u64;
            while !stop2.load(Ordering::Relaxed) {
                let frame: Vec<f32> = (0..FRAME)
                    .map(|i| {
                        let t = (k as usize * FRAME + i) as f32 / SAMPLE_RATE as f32;
                        (t * 220.0 * std::f32::consts::TAU).sin() * 0.05
                    })
                    .collect();
                let _ = tx.try_send(frame);
                k += 1;
                let next = start + Duration::from_millis(20 * k);
                if let Some(d) = next.checked_duration_since(Instant::now()) {
                    thread::sleep(d.min(Duration::from_millis(20)));
                }
            }
        })
        .ok();
    Opened {
        stop,
        wake: Arc::new(Wake::new()),
        thread,
        label: Arc::new(Mutex::new("fake microphone (SENDING_FAKE_AUDIO)".into())),
        warning: Arc::new(Mutex::new(None)),
        notices: Arc::new(Mutex::new(VecDeque::new())),
        _tx: Some(hold),
    }
}

fn fake_output(jitter: Arc<Mutex<JitterBuffer>>) -> Opened {
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let thread = thread::Builder::new()
        .name("fake-speaker".into())
        .spawn(move || {
            let start = Instant::now();
            let mut k = 0u64;
            let mut frame = vec![0.0f32; FRAME];
            while !stop2.load(Ordering::Relaxed) {
                if let Ok(mut j) = jitter.lock() {
                    j.pop(&mut frame);
                }
                k += 1;
                let next = start + Duration::from_millis(20 * k);
                if let Some(d) = next.checked_duration_since(Instant::now()) {
                    thread::sleep(d.min(Duration::from_millis(20)));
                }
            }
        })
        .ok();
    Opened {
        stop,
        wake: Arc::new(Wake::new()),
        thread,
        label: Arc::new(Mutex::new("fake speaker (SENDING_FAKE_AUDIO)".into())),
        warning: Arc::new(Mutex::new(None)),
        notices: Arc::new(Mutex::new(VecDeque::new())),
        _tx: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn device_rate_is_kept_when_48k_is_also_supported() {
        // AirPods: the current format is 24 kHz mono, while the advertised
        // range still includes 48 kHz. Opening at 48 kHz is the timeout.
        let wide = [Cand {
            channels: 1,
            min_hz: 8_000,
            max_hz: 48_000,
            format: SampleFormat::F32,
        }];
        let (ch, fmt) = resolve(24_000, 1, SampleFormat::F32, &wide).unwrap();
        assert_eq!((ch, fmt), (1, SampleFormat::F32));
        let (ch, fmt) = resolve(16_000, 1, SampleFormat::I16, &wide).unwrap();
        assert_eq!((ch, fmt), (1, SampleFormat::I16));

        // Unusable current format: stay at 24 kHz. Do not jump to the 48 kHz row.
        let rows = [
            Cand {
                channels: 1,
                min_hz: 24_000,
                max_hz: 24_000,
                format: SampleFormat::I16,
            },
            Cand {
                channels: 1,
                min_hz: 48_000,
                max_hz: 48_000,
                format: SampleFormat::F32,
            },
        ];
        let (ch, fmt) = resolve(24_000, 1, SampleFormat::I8, &rows).unwrap();
        assert_eq!((ch, fmt), (1, SampleFormat::I16));
        assert!(resolve(
            24_000,
            1,
            SampleFormat::I8,
            &[Cand {
                channels: 1,
                min_hz: 48_000,
                max_hz: 48_000,
                format: SampleFormat::F32,
            }],
        )
        .is_err());
    }

    #[test]
    fn down_message_names_the_device_and_keeps_the_call() {
        let speaker = notice_down(Role::Speaker, "AirPods Pro", "Sample rate update timed out");
        assert!(speaker.contains("AirPods Pro"), "{speaker}");
        assert!(speaker.contains("still talk"), "{speaker}");
        assert!(!speaker.to_lowercase().contains("ended"), "{speaker}");
        let mic = notice_down(Role::Mic, "AirPods Pro", "Sample rate update timed out");
        assert!(mic.contains("AirPods Pro"), "{mic}");
        assert!(mic.contains("still hear"), "{mic}");
    }

    #[test]
    fn input_emits_pipeline_frames_from_device_rates() {
        for (rate, ch) in [
            (16_000, 1u16),
            (24_000, 1),
            (24_000, 2),
            (44_100, 2),
            (48_000, 1),
            (48_000, 2),
        ] {
            let mut pump = InputPump::new(rate, ch);
            let mut n = 0usize;
            let frames = rate as usize / 5;
            let mut data = Vec::with_capacity(frames * usize::from(ch));
            for i in 0..frames {
                let s = (i as f32 * 1_000.0 * std::f32::consts::TAU / rate as f32).sin() * 0.4;
                for _ in 0..ch {
                    data.push(s);
                }
            }
            pump.push(&data, |frame| {
                assert_eq!(frame.len(), FRAME);
                n += 1;
            });
            // 200 ms is 10 pipeline frames, minus the filter's short delay.
            assert!(
                (8..=10).contains(&n),
                "{rate} Hz, {ch} ch produced {n} frames"
            );
        }
    }

    #[test]
    fn output_pulls_pipeline_frames_at_each_device_rate() {
        for (rate, ch) in [(16_000, 1u16), (24_000, 1), (44_100, 2), (48_000, 2)] {
            let mut pump = OutputPump::new(rate, ch);
            let mut pulls = 0usize;
            let total = rate as usize / 5;
            let mut left = total;
            while left > 0 {
                let n = (rate as usize / 50).max(1).min(left);
                let mut buf = vec![0.0f32; n * usize::from(ch)];
                pump.fill_device(&mut buf, |frame| {
                    assert_eq!(frame.len(), FRAME);
                    frame.fill(0.1);
                    pulls += 1;
                });
                left -= n;
            }
            // 200 ms of device time is 10 frames at 48 kHz, plus at most a
            // couple for the resampler delay. Pulling once per device sample,
            // or forgetting to resample, lands far outside this.
            assert!(
                (9..=12).contains(&pulls),
                "{rate} Hz, {ch} ch pulled {pulls} pipeline frames"
            );
        }
    }

    struct FakeState {
        name: String,
        rate: u32,
        channels: u16,
        opens: Vec<(String, u32, u16)>,
        switches_left: u32,
        pipeline_after: usize,
        /// Probe fails while this is set (device cannot be opened).
        down: bool,
        idles: u32,
    }

    struct FakeIn {
        state: Arc<Mutex<FakeState>>,
        tx: SyncSender<Vec<f32>>,
    }

    struct FakeRun {
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for FakeRun {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    impl Backend for FakeIn {
        type Running = FakeRun;

        fn idle(&mut self) {
            self.state.lock().unwrap().idles += 1;
            let _ = self.tx.try_send(vec![0.0; FRAME]);
        }

        fn probe(&mut self) -> Result<Snap, Miss> {
            let state = self.state.lock().unwrap();
            if state.down {
                return Err(Miss {
                    device: state.name.clone(),
                    detail: format!("{} is unavailable", state.name),
                });
            }
            Ok(Snap {
                format: Format {
                    name: state.name.clone(),
                    rate: state.rate,
                    channels: state.channels,
                    sample_format: SampleFormat::F32,
                },
                fell_back_from: None,
            })
        }

        fn start(&mut self, fault: &Arc<Fault>, gen: u64) -> Result<(Snap, FakeRun), String> {
            let (name, rate, channels, arm) = {
                let mut state = self.state.lock().unwrap();
                let name = state.name.clone();
                let rate = state.rate;
                let channels = state.channels;
                let arm = state.switches_left > 0 && rate == 48_000;
                state.opens.push((name.clone(), rate, channels));
                (name, rate, channels, arm)
            };
            let stop = Arc::new(AtomicBool::new(false));
            let stop2 = stop.clone();
            let state = self.state.clone();
            let tx = self.tx.clone();
            let fault = fault.clone();
            let thread = thread::Builder::new()
                .name("fake-device".into())
                .spawn(move || {
                    let mut pump = InputPump::new(rate, channels);
                    let mut ticks = 0u32;
                    while !stop2.load(Ordering::Relaxed) {
                        let n = (rate as usize / 100).max(1);
                        let buf = vec![0.2f32; n * usize::from(channels)];
                        let at_new_rate = rate == 16_000;
                        pump.push(&buf, |frame| {
                            if at_new_rate {
                                state.lock().unwrap().pipeline_after += frame.len();
                            }
                            let _ = tx.try_send(frame.to_vec());
                        });
                        ticks += 1;
                        if arm && ticks >= 3 {
                            let mut shared = state.lock().unwrap();
                            shared.rate = 16_000;
                            shared.channels = 1;
                            shared.switches_left = shared.switches_left.saturating_sub(1);
                            drop(shared);
                            fault.raise(gen, "device rate changed".into());
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                })
                .expect("fake device thread");
            let snap = Snap {
                format: Format {
                    name,
                    rate,
                    channels,
                    sample_format: SampleFormat::F32,
                },
                fell_back_from: None,
            };
            Ok((
                snap,
                FakeRun {
                    stop,
                    thread: Some(thread),
                },
            ))
        }
    }

    #[test]
    fn fake_device_rebuilds_when_the_rate_changes_mid_stream() {
        let state = Arc::new(Mutex::new(FakeState {
            name: "Fake Mic".into(),
            rate: 48_000,
            channels: 2,
            opens: Vec::new(),
            switches_left: 1,
            pipeline_after: 0,
            down: false,
            idles: 0,
        }));
        let (tx, rx) = mpsc::sync_channel(64);
        let backend = FakeIn {
            state: state.clone(),
            tx,
        };
        let opened = spawn_watch(
            Role::Mic,
            backend,
            Timing {
                poll: Duration::from_millis(15),
                settle: Duration::from_millis(20),
            },
            None,
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let shared = state.lock().unwrap();
            let switched = shared
                .opens
                .iter()
                .any(|(_, rate, ch)| *rate == 16_000 && *ch == 1)
                && shared.pipeline_after >= FRAME;
            if switched {
                break;
            }
            if Instant::now() > deadline {
                panic!(
                    "rate change was not rebuilt: opens={:?} samples={}",
                    shared.opens, shared.pipeline_after
                );
            }
            drop(shared);
            thread::sleep(Duration::from_millis(10));
            while rx.try_recv().is_ok() {}
        }
        {
            let mut shared = state.lock().unwrap();
            shared.name = "Built-in Microphone".into();
            shared.rate = 48_000;
            shared.channels = 2;
            shared.switches_left = 0;
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let shared = state.lock().unwrap();
            let swapped = shared
                .opens
                .iter()
                .any(|(name, rate, _)| name == "Built-in Microphone" && *rate == 48_000);
            if swapped {
                break;
            }
            if Instant::now() > deadline {
                panic!("hot-swap was not rebuilt: {:?}", shared.opens);
            }
            drop(shared);
            thread::sleep(Duration::from_millis(10));
        }
        let notes = opened.take_notices();
        let joined = notes.join(" | ");
        assert!(
            notes
                .iter()
                .any(|n| n.contains("16000") && n.contains("kept going")),
            "{joined}"
        );
        assert!(
            notes.iter().any(|n| n.contains("Built-in Microphone")),
            "{joined}"
        );
        assert!(
            notes.iter().all(|n| !n.to_lowercase().contains("ended")),
            "{joined}"
        );
        let frame = rx.recv_timeout(Duration::from_secs(1));
        assert!(frame.is_ok(), "pipeline frames stopped after the rebuild");
        assert_eq!(frame.unwrap().len(), FRAME);
        drop(opened);
    }

    #[test]
    fn silence_flows_while_the_microphone_cannot_open() {
        let state = Arc::new(Mutex::new(FakeState {
            name: "AirPods Pro".into(),
            rate: 24_000,
            channels: 1,
            opens: Vec::new(),
            switches_left: 0,
            pipeline_after: 0,
            down: true,
            idles: 0,
        }));
        let (tx, rx) = mpsc::sync_channel(64);
        let opened = spawn_watch(
            Role::Mic,
            FakeIn {
                state: state.clone(),
                tx,
            },
            Timing {
                poll: Duration::from_millis(15),
                settle: Duration::from_millis(20),
            },
            None,
        );
        let warn = opened.warning().unwrap_or_default();
        assert!(warn.contains("AirPods Pro"), "{warn}");
        assert!(warn.contains("still hear"), "{warn}");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if state.lock().unwrap().idles >= 2 {
                break;
            }
            if Instant::now() > deadline {
                panic!("no silence while the microphone was down");
            }
            thread::sleep(Duration::from_millis(10));
        }
        while rx.try_recv().is_ok() {}
        {
            let mut shared = state.lock().unwrap();
            shared.down = false;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let shared = state.lock().unwrap();
            if shared.opens.iter().any(|(_, rate, _)| *rate == 24_000) {
                break;
            }
            if Instant::now() > deadline {
                panic!(
                    "did not open after the device came back: {:?}",
                    shared.opens
                );
            }
            drop(shared);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(opened.warning().is_none(), "{}", opened.warning().unwrap());
        drop(opened);
    }
}
