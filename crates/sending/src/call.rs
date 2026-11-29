//! Call engine: microphone frames in -> denoise/VAD -> Opus -> encrypted
//! UDP, and encrypted UDP -> jitter buffer -> speaker. No audio devices here,
//! so it is fully testable.

use crate::codec::{Encoder, FRAME};
use crate::dsp::{rms, Denoiser, VoiceGate};
use crate::jitter::JitterBuffer;
use crate::transfer::{Direction, Transfers};
use sending_proto::session::{Connection, Event};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// If nothing authenticated arrives for this long, the call is over.
pub const DEAD_AFTER: Duration = Duration::from_secs(15);

/// Live call controls, shared with the UI.
pub struct Controls {
    pub muted: AtomicBool,
    /// "Sound off": incoming voice is received but not played.
    pub deafened: AtomicBool,
    /// Remove the speaker's sound from the mic (lets you skip headphones).
    pub echo_cancel: AtomicBool,
    /// Push-to-talk mode (otherwise voice-activated).
    pub ptt_mode: AtomicBool,
    /// PTT key currently held (or toggled on).
    pub talk: AtomicBool,
    pub denoise: AtomicBool,
    pub stop: AtomicBool,
    /// Status out: are we transmitting voice right now.
    pub transmitting: AtomicBool,
    /// Status out: mic peak level (f32 bits).
    pub mic_level: AtomicU32,
    /// Your character card, sent a few times at the start of the call (set it
    /// before `Call::start`). `None` shares nothing.
    pub card: Mutex<Option<String>>,
}

/// Mic frames (20 ms each) at which the card is (re)sent: 0 s, 0.5 s, 2 s, 5 s.
/// Repeats only because UDP is lossy; the receiver keeps the first good one.
const CARD_FRAMES: [u64; 4] = [0, 25, 100, 250];

impl Controls {
    pub fn new(ptt: bool, denoise: bool) -> Arc<Self> {
        Arc::new(Controls {
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            echo_cancel: AtomicBool::new(true),
            ptt_mode: AtomicBool::new(ptt),
            talk: AtomicBool::new(false),
            denoise: AtomicBool::new(denoise),
            stop: AtomicBool::new(false),
            transmitting: AtomicBool::new(false),
            mic_level: AtomicU32::new(0),
            card: Mutex::new(None),
        })
    }
    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level.load(Ordering::Relaxed))
    }
    pub fn toggle(flag: &AtomicBool) {
        flag.fetch_xor(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    Text(String),
    /// The peer's character card (raw; parse with `hero::PeerCard`).
    Card(String),
    PeerHungUp,
    TimedOut,
    Error(String),
    /// The peer wants to send a file; accept or decline it via `Call::files`.
    FileOffered {
        id: u32,
        name: String,
        size: u64,
    },
    FileReceived {
        name: String,
        path: PathBuf,
    },
    FileSent {
        name: String,
    },
    FileFailed {
        dir: Direction,
        name: String,
        reason: String,
    },
}

pub struct Call {
    pub conn: Arc<Connection>,
    pub controls: Arc<Controls>,
    pub jitter: Arc<Mutex<JitterBuffer>>,
    pub files: Arc<Transfers>,
    pub events: Receiver<CallEvent>,
    threads: Vec<JoinHandle<()>>,
}

impl Call {
    /// Start transmitting `capture` frames (48 kHz mono, FRAME samples each) and
    /// receiving into `jitter`. Pull audio for the speaker from `jitter`.
    /// Files the peer sends (once accepted) are saved into `save_dir`.
    pub fn start(
        conn: Arc<Connection>,
        capture: Receiver<Vec<f32>>,
        controls: Arc<Controls>,
        bitrate: i32,
        jitter_frames: usize,
        save_dir: PathBuf,
    ) -> anyhow::Result<Call> {
        let jitter = Arc::new(Mutex::new(JitterBuffer::new(jitter_frames)));
        let (ev_tx, events) = mpsc::channel();
        let files = Transfers::new(conn.clone(), save_dir, ev_tx.clone());
        // What the speaker plays, for the echo canceller on the send path.
        let (render_tx, render_rx) = mpsc::sync_channel::<Vec<f32>>(64);
        jitter.lock().unwrap().tap = Some(render_tx);
        let mut threads = Vec::new();

        // --- file transfer timers (sending chunks, retransmits, acks) ---
        {
            let files = files.clone();
            let ctl = controls.clone();
            threads.push(thread::Builder::new().name("files".into()).spawn(move || {
                while !ctl.stop.load(Ordering::Relaxed) {
                    files.tick();
                    thread::sleep(Duration::from_millis(2));
                }
            })?);
        }

        // --- send path ---
        {
            let conn = conn.clone();
            let ctl = controls.clone();
            let ev_tx = ev_tx.clone();
            let mut enc = Encoder::new(bitrate)?;
            threads.push(thread::Builder::new().name("tx".into()).spawn(move || {
                let mut den = Denoiser::new();
                let mut aec = crate::echo::EchoCanceller::new().ok();
                let mut gate = VoiceGate::default();
                let mut last_send = Instant::now();
                let mut last_route = Instant::now();
                let mut frames: u64 = 0;
                while !ctl.stop.load(Ordering::Relaxed) {
                    if conn.is_relayed() && last_route.elapsed() > Duration::from_secs(5) {
                        let _ = conn.refresh_route();
                        last_route = Instant::now();
                    }
                    let mut frame = match capture.recv_timeout(Duration::from_millis(100)) {
                        Ok(f) if f.len() == FRAME => f,
                        Ok(_) => continue,
                        Err(RecvTimeoutError::Timeout) => {
                            if last_send.elapsed() > Duration::from_secs(1) {
                                let _ = conn.send_keepalive();
                                last_send = Instant::now();
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    if CARD_FRAMES.contains(&frames) {
                        if let Some(card) = ctl.card.lock().unwrap().as_deref() {
                            let _ = conn.send_card(card);
                        }
                    }
                    frames += 1;
                    // Echo first (it needs the raw mic), then noise suppression.
                    while let Ok(r) = render_rx.try_recv() {
                        if let Some(a) = aec.as_mut() {
                            a.render(&r);
                        }
                    }
                    if ctl.echo_cancel.load(Ordering::Relaxed) {
                        if let Some(a) = aec.as_mut() {
                            a.capture(&mut frame);
                        }
                    }
                    let score = if ctl.denoise.load(Ordering::Relaxed) {
                        den.process(&mut frame)
                    } else {
                        (rms(&frame) * 20.0).min(1.0)
                    };
                    let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                    ctl.mic_level.store(peak.to_bits(), Ordering::Relaxed);
                    let voice = gate.update(score);
                    let tx = !ctl.muted.load(Ordering::Relaxed)
                        && if ctl.ptt_mode.load(Ordering::Relaxed) {
                            ctl.talk.load(Ordering::Relaxed)
                        } else {
                            voice
                        };
                    ctl.transmitting.store(tx, Ordering::Relaxed);
                    if !tx {
                        // Keep transmitting (silent) frames: a constant packet
                        // stream hides *when* you talk from network observers.
                        frame.fill(0.0);
                    }
                    match enc.encode(&frame) {
                        Ok(pkt) => {
                            if let Err(e) = conn.send_audio(&pkt) {
                                let _ = ev_tx.send(CallEvent::Error(e.to_string()));
                                break;
                            }
                            last_send = Instant::now();
                        }
                        Err(e) => {
                            let _ = ev_tx.send(CallEvent::Error(format!("opus: {e}")));
                            break;
                        }
                    }
                }
            })?);
        }

        // --- receive path ---
        {
            let conn = conn.clone();
            let ctl = controls.clone();
            let jitter = jitter.clone();
            let files = files.clone();
            threads.push(thread::Builder::new().name("rx".into()).spawn(move || {
                while !ctl.stop.load(Ordering::Relaxed) {
                    match conn.recv() {
                        Ok(Some(Event::Audio { seq, data })) => {
                            jitter.lock().unwrap().push(seq, data)
                        }
                        Ok(Some(Event::Text(t))) => {
                            let _ = ev_tx.send(CallEvent::Text(t));
                        }
                        Ok(Some(Event::Card(c))) => {
                            let _ = ev_tx.send(CallEvent::Card(c));
                        }
                        Ok(Some(Event::Bye)) => {
                            let _ = ev_tx.send(CallEvent::PeerHungUp);
                            ctl.stop.store(true, Ordering::Relaxed);
                        }
                        Ok(Some(Event::File(m))) => files.on_message(m),
                        Ok(Some(Event::Keepalive)) => {}
                        Ok(None) => {
                            if conn.idle() > DEAD_AFTER {
                                let _ = ev_tx.send(CallEvent::TimedOut);
                                ctl.stop.store(true, Ordering::Relaxed);
                            }
                        }
                        Err(e) => {
                            let _ = ev_tx.send(CallEvent::Error(e.to_string()));
                            ctl.stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
            })?);
        }

        Ok(Call {
            conn,
            controls,
            jitter,
            files,
            events,
            threads,
        })
    }

    /// Hang up (politely) and wait for the worker threads.
    pub fn hang_up(self) {
        let _ = self.conn.send_bye();
        self.controls.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
        self.files.shutdown();
    }
}
