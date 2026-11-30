//! Call engine: microphone frames in -> echo cancel / denoise / gain / VAD -> Opus
//! -> encrypted UDP, and encrypted UDP -> per-speaker jitter buffers ->
//! mixed -> speaker. No audio devices here, so it is fully testable.
//!
//! A call has one or more *legs* (encrypted connections). In a 1:1 call, or
//! for a guest in a group call, there is one leg: to the other person, or to
//! the host. The host of a group call has one leg per guest; it sends its own
//! voice to every leg and forwards each guest's voice (the Opus frames as
//! they are, re-encrypted for each leg) to all the others, along with the
//! list of who is on the line. Every leg is end-to-end encrypted between its
//! two ends; the host, being in the call, hears everyone.

use crate::codec::{Encoder, FRAME};
use crate::dsp::{rms, Denoiser, VoiceGate};
use crate::gain::AutoGain;
use crate::jitter::JitterBuffer;
use crate::transfer::{Direction, Progress, TransferError, Transfers};
use sending_proto::identity::{JoinToken, PublicId};
use sending_proto::session::{Connection, Event, Hub, SessionError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// If nothing authenticated arrives for this long, a leg is gone.
pub const DEAD_AFTER: Duration = Duration::from_secs(15);
/// Most guests one host takes.
pub const MAX_GUESTS: usize = 12;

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
    /// Raise a quiet mic and limit a loud one (WebRTC AGC2).
    pub agc: AtomicBool,
    pub stop: AtomicBool,
    /// Status out: are we transmitting voice right now.
    pub transmitting: AtomicBool,
    /// Status out: mic peak level (f32 bits).
    pub mic_level: AtomicU32,
    /// Your character card, sent a few times at the start of each leg (set
    /// it before `Call::start`). `None` shares nothing.
    pub card: Mutex<Option<String>>,
}

/// Push-to-talk keeps sending this many 20 ms frames after the key is let
/// go. What you said just before letting go is still in the capture and
/// noise-suppression pipeline at that moment; without a tail its last
/// syllable is cut off. Mute (`m`) still cuts at once.
pub const PTT_TAIL_FRAMES: u32 = 6;

/// Mic frames (20 ms each) at which the card is (re)sent on a new leg:
/// 0 s, 0.5 s, 2 s, 5 s. Repeats only because UDP is lossy.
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
            agc: AtomicBool::new(true),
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
    /// A message from the other person (1:1) or the host.
    Text(String),
    /// A message from someone else in a group call.
    GroupText {
        from: String,
        text: String,
    },
    /// A character card from someone on this call (raw; parse with
    /// `hero::PeerCard`). The wire format is unchanged.
    Card(String),
    /// Host: someone joined the call. `code` is the join code they used, if
    /// they aren't in your party yet.
    Joined {
        id: u8,
        remote: PublicId,
        code: Option<JoinToken>,
    },
    /// Host: someone left (or their connection died).
    Left {
        name: String,
        reason: String,
    },
    PeerHungUp,
    TimedOut,
    Error(String),
    /// Someone wants to send a file; accept or decline it via the `Call`.
    FileOffered {
        leg: u8,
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

/// One encrypted connection in the call.
pub struct Leg {
    /// Speaker number: 1, 2, ... for a host's guests; 0 for a 1:1 peer or a
    /// guest's link to the host.
    pub id: u8,
    pub conn: Arc<Connection>,
    pub files: Arc<Transfers>,
    pub name: Mutex<String>,
    /// The safety number with this participant (computed once; it is a few
    /// thousand hash rounds).
    pub safety_number: String,
    /// The host named this guest from its own party list; their character
    /// card can't rename them after that.
    pinned: AtomicBool,
    frames: AtomicU64,
    gone: AtomicBool,
}

struct Shared {
    controls: Arc<Controls>,
    jitter: Arc<Mutex<JitterBuffer>>,
    legs: Mutex<Vec<Arc<Leg>>>,
    ev_tx: Mutex<Sender<CallEvent>>,
    hub: Option<Arc<Hub>>,
    my_name: Mutex<String>,
    /// Guest: who the host says is on the line, and which entry is us.
    roster: Mutex<Vec<(u8, String)>>,
    my_id: Mutex<Option<u8>>,
    roster_dirty: AtomicBool,
    next_id: AtomicU8,
    save_dir: Mutex<PathBuf>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Shared {
    fn host(&self) -> bool {
        self.hub.is_some()
    }
    fn emit(&self, e: CallEvent) {
        let _ = self.ev_tx.lock().unwrap().send(e);
    }
    fn legs(&self) -> Vec<Arc<Leg>> {
        self.legs.lock().unwrap().clone()
    }
    /// Host: everyone on the line, host first.
    fn host_roster(&self) -> Vec<(u8, String)> {
        let mut r = vec![(0, self.my_name.lock().unwrap().clone())];
        for l in self.legs() {
            r.push((l.id, l.name.lock().unwrap().clone()));
        }
        unique_names(&mut r);
        r
    }
    /// Host: the name everyone sees for speaker `id` (as in the roster).
    fn shown_name(&self, id: u8) -> String {
        self.host_roster()
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, n)| n)
            .unwrap_or_else(|| format!("guest {id}"))
    }
    fn name_of(&self, speaker: u8) -> String {
        self.roster
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| *id == speaker)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| format!("guest {speaker}"))
    }
}

/// Add a leg and start its receive thread.
fn add_leg(
    shared: &Arc<Shared>,
    conn: Arc<Connection>,
    inbound: Option<Receiver<Event>>,
) -> anyhow::Result<Arc<Leg>> {
    // A few thousand hash rounds: done before taking the lock.
    let safety_number = conn.safety_number();
    let mut legs = shared.legs.lock().unwrap();
    let id = if shared.host() {
        // Guests are numbered 1, 2, ... round and round, skipping numbers in
        // use and never 0 (the host's own voice), so a long call with people
        // coming and going never mixes two voices into one stream.
        (0..=u8::MAX)
            .map(|_| shared.next_id.fetch_add(1, Ordering::Relaxed))
            .find(|n| *n != 0 && !legs.iter().any(|l| l.id == *n))
            .ok_or_else(|| anyhow::anyhow!("no free speaker number"))?
    } else {
        0
    };
    let ev_tx = shared.ev_tx.lock().unwrap().clone();
    let save_dir = shared.save_dir.lock().unwrap().clone();
    let leg = Arc::new(Leg {
        id,
        conn: conn.clone(),
        files: Transfers::for_leg(id, conn, save_dir, ev_tx),
        name: Mutex::new(format!("guest {id}")),
        safety_number,
        pinned: AtomicBool::new(false),
        frames: AtomicU64::new(0),
        gone: AtomicBool::new(false),
    });
    legs.push(leg.clone());
    drop(legs);
    shared.roster_dirty.store(true, Ordering::Relaxed);
    let (s, l) = (shared.clone(), leg.clone());
    let h = thread::Builder::new()
        .name(format!("rx{id}"))
        .spawn(move || leg_rx(s, l, inbound))?;
    shared.threads.lock().unwrap().push(h);
    Ok(leg)
}

pub struct Call {
    /// The first leg's connection (the only one in a 1:1 call).
    pub conn: Arc<Connection>,
    pub controls: Arc<Controls>,
    pub jitter: Arc<Mutex<JitterBuffer>>,
    /// The first leg's file transfers (the only ones in a 1:1 call).
    pub files: Arc<Transfers>,
    pub events: Receiver<CallEvent>,
    shared: Arc<Shared>,
}

impl Call {
    /// Start a 1:1 call (or a guest's link to a group host) on `conn`, which
    /// reads its own socket. Transmits `capture` frames (48 kHz mono, FRAME
    /// samples each); pull speaker audio from `jitter`. Files the peer sends
    /// (once accepted) are saved into `save_dir`.
    pub fn start(
        conn: Arc<Connection>,
        capture: Receiver<Vec<f32>>,
        controls: Arc<Controls>,
        bitrate: i32,
        jitter_frames: usize,
        save_dir: PathBuf,
    ) -> anyhow::Result<Call> {
        Self::start_inner(
            conn,
            None,
            capture,
            controls,
            bitrate,
            jitter_frames,
            save_dir,
            String::new(),
        )
    }

    /// Start as the host of a (possibly group) call. `conn` is the first
    /// guest; datagrams come through `hub`, which shares the socket so more
    /// guests can join with [`Call::add_guest`]. `my_name` is shown to guests
    /// in the list of who is on the line.
    #[allow(clippy::too_many_arguments)]
    pub fn start_hosted(
        hub: Arc<Hub>,
        conn: Arc<Connection>,
        capture: Receiver<Vec<f32>>,
        controls: Arc<Controls>,
        bitrate: i32,
        jitter_frames: usize,
        save_dir: PathBuf,
        my_name: String,
    ) -> anyhow::Result<Call> {
        Self::start_inner(
            conn,
            Some(hub),
            capture,
            controls,
            bitrate,
            jitter_frames,
            save_dir,
            my_name,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_inner(
        conn: Arc<Connection>,
        hub: Option<Arc<Hub>>,
        capture: Receiver<Vec<f32>>,
        controls: Arc<Controls>,
        bitrate: i32,
        jitter_frames: usize,
        save_dir: PathBuf,
        my_name: String,
    ) -> anyhow::Result<Call> {
        let jitter = Arc::new(Mutex::new(JitterBuffer::new(jitter_frames)));
        let (ev_tx, events) = mpsc::channel();
        // What the speaker plays, for the echo canceller on the send path.
        let (render_tx, render_rx) = mpsc::sync_channel::<Vec<f32>>(64);
        jitter.lock().unwrap().tap = Some(render_tx);
        let host = hub.is_some();
        let shared = Arc::new(Shared {
            controls: controls.clone(),
            jitter: jitter.clone(),
            legs: Mutex::new(Vec::new()),
            ev_tx: Mutex::new(ev_tx),
            hub: hub.clone(),
            my_name: Mutex::new(my_name),
            roster: Mutex::new(Vec::new()),
            my_id: Mutex::new(None),
            roster_dirty: AtomicBool::new(false),
            next_id: AtomicU8::new(if host { 1 } else { 0 }),
            save_dir: Mutex::new(save_dir),
            threads: Mutex::new(Vec::new()),
        });
        let inbound = hub.as_ref().map(|h| h.add(conn.clone()));
        let first = add_leg(&shared, conn.clone(), inbound)?;

        // --- file transfer timers (sending chunks, retransmits, acks) ---
        {
            let s = shared.clone();
            let h = thread::Builder::new().name("files".into()).spawn(move || {
                while !s.controls.stop.load(Ordering::Relaxed) {
                    let mut busy = false;
                    for l in s.legs() {
                        l.files.tick();
                        busy |= l.files.busy();
                    }
                    // Fast only while a transfer is moving, so an idle call
                    // doesn't wake the CPU 500 times a second.
                    thread::sleep(Duration::from_millis(if busy { 2 } else { 50 }));
                }
            })?;
            shared.threads.lock().unwrap().push(h);
        }

        // --- send path: one encoding of your mic, sent on every leg ---
        {
            let s = shared.clone();
            let mut enc = Encoder::new(bitrate)?;
            let h = thread::Builder::new()
                .name("tx".into())
                .spawn(move || tx_loop(s, capture, render_rx, &mut enc))?;
            shared.threads.lock().unwrap().push(h);
        }
        Ok(Call {
            conn,
            controls,
            jitter,
            files: first.files.clone(),
            events,
            shared,
        })
    }

    /// Host: let another person into the call (accepted on the hub's
    /// socket, e.g. with `Connection::accept_queued`). Returns their speaker
    /// number.
    pub fn add_guest(&self, conn: Connection) -> anyhow::Result<u8> {
        match self.door() {
            Some(d) => d.admit(conn),
            None => anyhow::bail!("only the host can add people"),
        }
    }

    /// Host: a handle another thread can use to admit people.
    pub fn door(&self) -> Option<Door> {
        self.shared.hub.as_ref().map(|_| Door {
            shared: self.shared.clone(),
        })
    }

    /// Is this the host of the call?
    pub fn is_host(&self) -> bool {
        self.shared.host()
    }

    /// Everyone on the line, as (speaker number, name). For a host: itself
    /// (0) and its guests. For a guest: the host's list (empty in 1:1 until
    /// a host sends one).
    pub fn roster(&self) -> Vec<(u8, String)> {
        if self.shared.host() {
            self.shared.host_roster()
        } else {
            self.shared.roster.lock().unwrap().clone()
        }
    }

    /// The safety number with each person you're directly connected to, as
    /// (speaker number, name as shown, safety number): the host gets one per
    /// guest (each must be checked on its own), a guest or 1:1 caller one.
    pub fn safety_numbers(&self) -> Vec<(u8, String, String)> {
        let legs = self.shared.legs();
        legs.iter()
            .map(|l| {
                let name = if self.shared.host() {
                    self.shared.shown_name(l.id)
                } else {
                    l.name.lock().unwrap().clone()
                };
                (l.id, name, l.safety_number.clone())
            })
            .collect()
    }

    /// Your own number on the roster: 0 for the host; for a guest, what
    /// the host said (`None` with hosts too old to say, or before it has).
    pub fn my_id(&self) -> Option<u8> {
        if self.shared.host() {
            Some(0)
        } else {
            *self.shared.my_id.lock().unwrap()
        }
    }

    /// Host: how many guests are connected.
    pub fn guests(&self) -> usize {
        self.shared.legs().len()
    }

    /// Host: name a guest (from your party list).
    pub fn set_leg_name(&self, id: u8, name: &str) {
        if let Some(l) = self.shared.legs().into_iter().find(|l| l.id == id) {
            *l.name.lock().unwrap() = name.to_string();
            l.pinned.store(true, Ordering::Relaxed);
            self.shared.roster_dirty.store(true, Ordering::Relaxed);
        }
    }

    /// Send a message to everyone on the line.
    /// A message longer than one packet holds (1000 bytes: fewer letters
    /// with accents or emoji) goes as several, split between characters.
    pub fn send_text(&self, text: &str) -> Result<(), SessionError> {
        for part in split_text(text, sending_proto::packet::MAX_TEXT) {
            for l in self.shared.legs() {
                l.conn.send_text(part)?;
            }
        }
        Ok(())
    }

    /// Offer a file to everyone you're directly connected to (all guests if
    /// you host; the host if you're a guest). Returns how many got the offer.
    pub fn send_file(&self, path: &Path) -> Result<usize, TransferError> {
        let legs = self.shared.legs();
        for l in &legs {
            l.files.send_file(path)?;
        }
        Ok(legs.len())
    }

    /// Incoming offers still waiting for a yes or no, as (leg, offer).
    pub fn pending_offers(&self) -> Vec<(u8, Progress)> {
        self.shared
            .legs()
            .iter()
            .flat_map(|l| l.files.pending_offers().into_iter().map(move |p| (l.id, p)))
            .collect()
    }

    pub fn accept_file(&self, leg: u8, id: u32) -> Result<(), TransferError> {
        self.leg_files(leg)?.accept(id)
    }

    pub fn cancel_file(&self, leg: u8, id: u32) -> Result<(), TransferError> {
        self.leg_files(leg)?.cancel(id)
    }

    /// Folder for files accepted from here on, including people who join later.
    pub fn set_save_dir(&self, dir: PathBuf) {
        if dir.as_os_str().is_empty() {
            return;
        }
        *self.shared.save_dir.lock().unwrap() = dir.clone();
        for leg in self.shared.legs() {
            leg.files.set_save_dir(dir.clone());
        }
    }

    /// Every transfer in progress, on every leg.
    pub fn file_progress(&self) -> Vec<Progress> {
        self.shared
            .legs()
            .iter()
            .flat_map(|l| l.files.progress())
            .collect()
    }

    fn leg_files(&self, leg: u8) -> Result<Arc<Transfers>, TransferError> {
        self.shared
            .legs()
            .into_iter()
            .find(|l| l.id == leg)
            .map(|l| l.files.clone())
            .ok_or(TransferError::Unknown)
    }

    /// Hang up (politely) and wait for the worker threads.
    pub fn hang_up(self) {
        for l in self.shared.legs() {
            let _ = l.conn.send_bye();
        }
        self.controls.stop.store(true, Ordering::Relaxed);
        let threads = std::mem::take(&mut *self.shared.threads.lock().unwrap());
        for t in threads {
            let _ = t.join();
        }
        for l in self.shared.legs() {
            l.files.shutdown();
        }
        if let Some(h) = &self.shared.hub {
            h.stop();
        }
    }
}

/// Lets a background thread admit new guests into a hosted call.
#[derive(Clone)]
pub struct Door {
    shared: Arc<Shared>,
}

impl Door {
    pub fn admit(&self, conn: Connection) -> anyhow::Result<u8> {
        let hub = self
            .shared
            .hub
            .as_ref()
            .expect("door only exists for hosts");
        let conn = Arc::new(conn);
        // The same person handshaking again means their old leg is dead
        // (they dropped and called back, maybe from a new address). Retire it
        // now instead of after the 15 s timeout, so they don't show twice and
        // their voice isn't sent to a dead address meanwhile.
        let stale: Vec<Arc<Leg>> = self
            .shared
            .legs()
            .into_iter()
            .filter(|l| l.conn.remote == conn.remote)
            .collect();
        if self.shared.legs().len() - stale.len() >= MAX_GUESTS {
            let _ = conn.send_bye();
            anyhow::bail!("the call is full");
        }
        let inbound = hub.add(conn.clone());
        let (remote, code) = (conn.remote, conn.joined_with);
        // New leg first, so the call never looks empty in between.
        let id = add_leg(&self.shared, conn, Some(inbound))?.id;
        for old in stale {
            retire_leg(&self.shared, &old);
        }
        self.shared.emit(CallEvent::Joined { id, remote, code });
        Ok(id)
    }
}

fn tx_loop(
    shared: Arc<Shared>,
    capture: Receiver<Vec<f32>>,
    render_rx: Receiver<Vec<f32>>,
    enc: &mut Encoder,
) {
    let ctl = shared.controls.clone();
    let mut den = Denoiser::new();
    let mut gain = AutoGain::new();
    let mut aec = crate::echo::EchoCanceller::new().ok();
    let mut gate = VoiceGate::default();
    let mut ptt_tail = 0u32;
    let mut last_send = Instant::now();
    let mut last_roster = Instant::now();
    while !ctl.stop.load(Ordering::Relaxed) {
        let legs = shared.legs();
        // Relay upkeep and hole punching (no-op on direct legs).
        for l in &legs {
            l.conn.tick();
        }
        if shared.host()
            && (shared.roster_dirty.swap(false, Ordering::Relaxed)
                || last_roster.elapsed() > Duration::from_secs(5))
        {
            let roster = shared.host_roster();
            for l in &legs {
                let _ = l.conn.send_roster(&roster, Some(l.id));
            }
            last_roster = Instant::now();
        }
        let mut frame = match capture.recv_timeout(Duration::from_millis(100)) {
            Ok(f) if f.len() == FRAME => f,
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout) => {
                if last_send.elapsed() > Duration::from_secs(1) {
                    for l in &legs {
                        let _ = l.conn.send_keepalive();
                    }
                    last_send = Instant::now();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let card = ctl.card.lock().unwrap().clone();
        for l in &legs {
            let n = l.frames.fetch_add(1, Ordering::Relaxed);
            if CARD_FRAMES.contains(&n) {
                if let Some(c) = card.as_deref() {
                    let _ = l.conn.send_card(c);
                }
            }
        }
        // Echo first (it needs the raw mic), then noise suppression, then
        // level. Gain sees the cleaned signal, so it does not boost the
        // noise the suppressor just removed.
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
        if ctl.agc.load(Ordering::Relaxed) {
            gain.process(&mut frame);
        }
        let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        ctl.mic_level.store(peak.to_bits(), Ordering::Relaxed);
        let voice = gate.update(score);
        let talking = if ctl.ptt_mode.load(Ordering::Relaxed) {
            if ctl.talk.load(Ordering::Relaxed) {
                ptt_tail = PTT_TAIL_FRAMES;
                true
            } else if ptt_tail > 0 {
                ptt_tail -= 1;
                true
            } else {
                false
            }
        } else {
            ptt_tail = 0;
            voice
        };
        let tx = !ctl.muted.load(Ordering::Relaxed) && talking;
        ctl.transmitting.store(tx, Ordering::Relaxed);
        if !tx {
            // Keep transmitting (silent) frames: a constant packet stream
            // hides *when* you talk from network observers.
            frame.fill(0.0);
        }
        match enc.encode(&frame) {
            Ok(pkt) => {
                for l in &legs {
                    if let Err(e) = l.conn.send_audio(&pkt) {
                        if !shared.host() {
                            shared.emit(CallEvent::Error(e.to_string()));
                            ctl.stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
                last_send = Instant::now();
            }
            Err(e) => {
                shared.emit(CallEvent::Error(format!("opus: {e}")));
                ctl.stop.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// `text` in pieces of at most `max` bytes, never splitting a character.
fn split_text(text: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let mut cut = max;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (head, tail) = rest.split_at(cut);
        out.push(head);
        rest = tail;
    }
    if !rest.is_empty() || out.is_empty() {
        out.push(rest);
    }
    out
}

/// Make every name on the line distinct, so nobody can pass as someone else
/// (a guest whose character is called "Alice", or the host's name): the
/// first keeps it, later ones get their speaker number, like "Alice (3)".
fn unique_names(roster: &mut [(u8, String)]) {
    for i in 1..roster.len() {
        let (id, name) = roster[i].clone();
        let taken = |n: &str| {
            roster[..i]
                .iter()
                .any(|(_, m)| m.trim().eq_ignore_ascii_case(n.trim()))
        };
        if taken(&name) {
            roster[i].1 = format!("{name} ({id})");
        }
    }
}

/// Take a leg out of the call (its receive thread then exits quietly).
/// Returns false if it was already gone.
fn retire_leg(shared: &Shared, leg: &Leg) -> bool {
    if leg.gone.swap(true, Ordering::Relaxed) {
        return false;
    }
    leg.files.shutdown();
    if let Some(h) = &shared.hub {
        h.remove(&leg.conn);
    }
    shared.legs.lock().unwrap().retain(|l| l.id != leg.id);
    shared.jitter.lock().unwrap().remove(leg.id);
    shared.roster_dirty.store(true, Ordering::Relaxed);
    true
}

/// Receive loop for one leg.
fn leg_rx(shared: Arc<Shared>, leg: Arc<Leg>, inbound: Option<Receiver<Event>>) {
    let ctl = shared.controls.clone();
    let host = shared.host();
    let mut why_gone: Option<&str> = None;
    while !ctl.stop.load(Ordering::Relaxed) && !leg.gone.load(Ordering::Relaxed) {
        let ev = match &inbound {
            Some(rx) => match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    why_gone = Some("connection closed");
                    break;
                }
            },
            None => match leg.conn.recv() {
                Ok(e) => e,
                Err(e) => {
                    shared.emit(CallEvent::Error(e.to_string()));
                    ctl.stop.store(true, Ordering::Relaxed);
                    break;
                }
            },
        };
        match ev {
            Some(Event::Audio { seq, data }) => {
                if host {
                    // Pass this voice on to everyone else, untouched.
                    for other in shared.legs().iter().filter(|o| o.id != leg.id) {
                        let _ = other.conn.send_group_audio(leg.id, seq, &data);
                    }
                }
                shared.jitter.lock().unwrap().push_from(leg.id, seq, data);
            }
            // Never let a forwarded voice collide with the host's own (0).
            Some(Event::GroupAudio { speaker, seq, data }) if !host && speaker != 0 => {
                shared.jitter.lock().unwrap().push_from(speaker, seq, data);
            }
            Some(Event::Text(t)) => {
                if host && shared.legs().len() > 1 {
                    for other in shared.legs().iter().filter(|o| o.id != leg.id) {
                        let _ = other.conn.send_group_text(leg.id, &t);
                    }
                    let from = shared.shown_name(leg.id);
                    shared.emit(CallEvent::GroupText { from, text: t });
                } else {
                    shared.emit(CallEvent::Text(t));
                }
            }
            Some(Event::GroupText { speaker, text }) if !host => {
                let from = shared.name_of(speaker);
                shared.emit(CallEvent::GroupText { from, text });
            }
            Some(Event::Roster { list: r, you }) if !host => {
                // Voices of people who left: drop their buffers and decoders.
                shared
                    .jitter
                    .lock()
                    .unwrap()
                    .retain(|id| id == 0 || r.iter().any(|(i, _)| *i == id));
                *shared.roster.lock().unwrap() = r;
                if you.is_some() {
                    *shared.my_id.lock().unwrap() = you;
                }
            }
            Some(Event::Card(c)) => {
                // A guest's card names them only until the host names them
                // from its own party list (a card can claim any name).
                if let Some(p) = crate::hero::PeerCard::parse(&c) {
                    if !leg.pinned.load(Ordering::Relaxed) {
                        *leg.name.lock().unwrap() = p.name.clone();
                        shared.roster_dirty.store(true, Ordering::Relaxed);
                    }
                }
                shared.emit(CallEvent::Card(c));
            }
            Some(Event::Bye) => {
                why_gone = Some("hung up");
                break;
            }
            Some(Event::File(m)) => leg.files.on_message(m),
            Some(_) => {}
            None => {
                if leg.conn.idle() > DEAD_AFTER {
                    why_gone = Some("connection lost");
                    break;
                }
            }
        }
    }
    let Some(why) = why_gone else {
        return; // the call is ending anyway, or the leg was replaced
    };
    if !retire_leg(&shared, &leg) {
        return; // replaced by the same person's new leg meanwhile
    }
    let remaining = shared.legs.lock().unwrap().len();
    if host && remaining > 0 {
        let name = leg.name.lock().unwrap().clone();
        shared.emit(CallEvent::Left {
            name,
            reason: why.into(),
        });
        return;
    }
    // The only other person (or the host) is gone: the call is over.
    shared.emit(if why == "connection lost" {
        CallEvent::TimedOut
    } else {
        CallEvent::PeerHungUp
    });
    ctl.stop.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_split_between_characters() {
        let emoji = "✦".repeat(700); // 3 bytes each: 2100 bytes
        let parts = split_text(&emoji, 1000);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= 1000));
        assert_eq!(parts.concat(), emoji);
        assert_eq!(split_text("hi", 1000), vec!["hi"]);
        assert_eq!(split_text("", 1000), vec![""]);
    }

    #[test]
    fn nobody_can_pass_as_someone_else_on_the_roster() {
        let mut r = vec![
            (0, "Brom".to_string()),
            (1, "Alice".to_string()),
            (2, "alice ".to_string()),
            (3, "Brom".to_string()),
            (4, "Thalia".to_string()),
        ];
        unique_names(&mut r);
        let names: Vec<&str> = r.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(
            names,
            ["Brom", "Alice", "alice  (2)", "Brom (3)", "Thalia"],
            "{names:?}"
        );
    }
}
