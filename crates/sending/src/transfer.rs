//! Reliable, encrypted file transfer over the call's existing connection.
//!
//! Wire messages are in `sending_proto::file`. This module adds what UDP
//! lacks: the receiver must accept an offer before any data flows; chunks are
//! acknowledged (cumulative + 256-chunk selective bitmap) and retransmitted;
//! the sending rate grows and backs off (slow start / AIMD) so a transfer does
//! not drown out the voice stream; and the receiver checks a whole-file
//! BLAKE2s hash before the file appears under its real name.
//!
//! Incoming data is written to a hidden `.part` file (mode 600) in the save
//! folder and only renamed into place once the hash matches. Nothing about
//! transfers is logged or remembered after the call.

use crate::call::CallEvent;
use blake2::{Blake2s256, Digest};
use sending_proto::file::{
    chunk_count, chunk_len, CancelReason, FileMsg, ACK_SPAN, CHUNK, HASH_LEN, MAX_FILE, MAX_NAME,
};
use sending_proto::session::Connection;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Resend an unanswered offer this often.
const OFFER_RETRY: Duration = Duration::from_secs(1);
/// Give up on an offer nobody answers.
const OFFER_TIMEOUT: Duration = Duration::from_secs(120);
/// Give up if a transfer in progress hears nothing back for this long.
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Receiver: ack after this many new chunks, or this long after the first unacked one.
const ACK_EVERY: u32 = 8;
const ACK_DELAY: Duration = Duration::from_millis(20);
/// Sender congestion window bounds, in chunks.
const CWND_MIN: f64 = 4.0;
const CWND_START: f64 = 16.0;
const CWND_MAX: f64 = ACK_SPAN as f64;
/// Most chunks sent in one tick (the transfer thread ticks every ~2 ms).
const BURST: usize = 16;
/// Most offers waiting for an answer at once; more are declined, so a peer
/// can't pile up offers (and screen notes) without limit.
const MAX_PENDING_OFFERS: usize = 32;
/// Most finished/refused transfer ids remembered for re-answering late
/// packets; the oldest are forgotten first.
const MAX_REMEMBERED: usize = 4096;

/// Which way a transfer goes, from this side's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Sender: hashing the file before offering it.
    Preparing,
    /// Offered, waiting for the receiver to say yes.
    Offered,
    Moving,
    /// Sender: everything acked, waiting for the receiver's hash check.
    Verifying,
}

/// What the UI shows for one transfer.
#[derive(Debug, Clone)]
pub struct Progress {
    pub id: u32,
    pub dir: Direction,
    pub name: String,
    pub size: u64,
    pub done_bytes: u64,
    pub phase: Phase,
    /// Bytes per second, smoothed.
    pub rate: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("{0}: {1}")]
    Io(String, io::Error),
    #[error("{0} is not a regular file")]
    NotAFile(String),
    #[error("no transfer with that number")]
    Unknown,
    #[error("{0} is larger than the 16 GiB limit")]
    TooLarge(String),
}

struct Outgoing {
    file: File,
    name: String,
    size: u64,
    hash: [u8; HASH_LEN],
    total: u32,
    phase: Phase,
    created: Instant,
    last_offer: Instant,
    last_heard: Instant,
    acked: Vec<bool>,
    acked_count: u32,
    base: u32,
    sent_at: Vec<Option<Instant>>,
    resent: Vec<bool>,
    cwnd: f64,
    ssthresh: f64,
    srtt: Option<Duration>,
    last_backoff: Instant,
    rate: Rate,
}

impl Outgoing {
    fn rto(&self) -> Duration {
        match self.srtt {
            Some(s) => (s * 3).clamp(Duration::from_millis(150), Duration::from_secs(3)),
            None => Duration::from_millis(500),
        }
    }
    fn in_flight(&self, now: Instant, rto: Duration) -> usize {
        let end = (self.base + ACK_SPAN + 1).min(self.total);
        (self.base..end)
            .filter(|&i| {
                !self.acked[i as usize]
                    && self.sent_at[i as usize].is_some_and(|t| now.duration_since(t) < rto)
            })
            .count()
    }
}

struct Incoming {
    name: String,
    size: u64,
    hash: [u8; HASH_LEN],
    total: u32,
    phase: Phase,
    /// `None` until accepted.
    part: Option<(File, PathBuf)>,
    got: Vec<bool>,
    got_count: u32,
    base: u32,
    unacked: u32,
    first_unacked: Option<Instant>,
    last_heard: Instant,
    rate: Rate,
}

impl Incoming {
    fn ack(&self, id: u32) -> FileMsg {
        let mut bitmap = [0u8; (ACK_SPAN / 8) as usize];
        for i in 0..ACK_SPAN {
            let c = self.base + 1 + i;
            if c < self.total && self.got.get(c as usize) == Some(&true) {
                bitmap[(i / 8) as usize] |= 1 << (i % 8);
            }
        }
        FileMsg::Ack {
            id,
            base: self.base,
            bitmap,
        }
    }
}

/// Smoothed bytes-per-second meter.
struct Rate {
    last: Instant,
    bytes: u64,
    value: f64,
}

impl Rate {
    fn new() -> Self {
        Rate {
            last: Instant::now(),
            bytes: 0,
            value: 0.0,
        }
    }
    fn add(&mut self, n: usize) {
        self.bytes += n as u64;
        let dt = self.last.elapsed().as_secs_f64();
        if dt >= 0.25 {
            let now = self.bytes as f64 / dt;
            self.value = if self.value == 0.0 {
                now
            } else {
                0.7 * self.value + 0.3 * now
            };
            self.bytes = 0;
            self.last = Instant::now();
        }
    }
}

#[derive(Default)]
struct State {
    next_id: u32,
    outgoing: HashMap<u32, Outgoing>,
    incoming: HashMap<u32, Incoming>,
    /// Finished incoming ids and whether the hash matched, to re-answer late packets.
    finished_in: HashMap<u32, bool>,
    /// Incoming ids we declined or gave up on, to re-answer re-offers.
    refused_in: HashSet<u32>,
    /// Outgoing files still being hashed: id -> (name, size so far known).
    preparing: HashMap<u32, (String, u64)>,
    /// Incoming files whose hash is being checked: id -> (name, size).
    verifying_in: HashMap<u32, (String, u64)>,
}

/// All transfers on one call, in both directions.
pub struct Transfers {
    /// Which participant this is with (0 in a 1:1 call).
    pub leg: u8,
    conn: Arc<Connection>,
    save_dir: Mutex<PathBuf>,
    events: Mutex<Sender<CallEvent>>,
    /// Shared with the short-lived threads that hash files, so the receive
    /// thread (which carries the audio) and the screen never wait on a
    /// multi-gigabyte hash.
    state: Arc<Mutex<State>>,
}

impl Transfers {
    pub fn new(conn: Arc<Connection>, save_dir: PathBuf, events: Sender<CallEvent>) -> Arc<Self> {
        Self::for_leg(0, conn, save_dir, events)
    }

    /// Transfers with one participant of a group call (`leg` says which).
    pub fn for_leg(
        leg: u8,
        conn: Arc<Connection>,
        save_dir: PathBuf,
        events: Sender<CallEvent>,
    ) -> Arc<Self> {
        Arc::new(Transfers {
            leg,
            conn,
            save_dir: Mutex::new(save_dir),
            events: Mutex::new(events),
            state: Arc::new(Mutex::new(State {
                next_id: 1,
                ..Default::default()
            })),
        })
    }

    pub fn save_dir(&self) -> PathBuf {
        self.save_dir.lock().unwrap().clone()
    }

    /// Where later accepts on this leg are written. A transfer already
    /// started keeps the folder it began in.
    pub fn set_save_dir(&self, dir: PathBuf) {
        if !dir.as_os_str().is_empty() {
            *self.save_dir.lock().unwrap() = dir;
        }
    }

    fn emit(&self, e: CallEvent) {
        let _ = self.events.lock().unwrap().send(e);
    }

    /// Offer a file to the other side. Returns its transfer id at once;
    /// the file is hashed in the background and offered when that is done.
    pub fn send_file(&self, path: &Path) -> Result<u32, TransferError> {
        let shown = path.display().to_string();
        let meta = fs::metadata(path).map_err(|e| TransferError::Io(shown.clone(), e))?;
        if !meta.is_file() {
            return Err(TransferError::NotAFile(shown));
        }
        if meta.len() > MAX_FILE {
            return Err(TransferError::TooLarge(shown));
        }
        let mut file = File::open(path).map_err(|e| TransferError::Io(shown.clone(), e))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        let id = {
            let mut st = self.state.lock().unwrap();
            let id = st.next_id;
            st.next_id += 1;
            st.preparing.insert(id, (name.clone(), meta.len()));
            id
        };
        let state = self.state.clone();
        let conn = self.conn.clone();
        let events = self.events.lock().unwrap().clone();
        std::thread::Builder::new()
            .name(format!("hash-{id}"))
            .spawn(move || {
                let hashed = hash_file(&mut file);
                let mut st = state.lock().unwrap();
                if st.preparing.remove(&id).is_none() {
                    return; // cancelled meanwhile
                }
                let (size, hash) = match hashed {
                    Ok((size, _)) if size > MAX_FILE => {
                        drop(st);
                        let _ = events.send(CallEvent::FileFailed {
                            dir: Direction::Up,
                            name,
                            reason: "it grew past the 16 GiB limit".into(),
                        });
                        return;
                    }
                    Ok(v) => v,
                    Err(e) => {
                        drop(st);
                        let _ = events.send(CallEvent::FileFailed {
                            dir: Direction::Up,
                            name,
                            reason: format!("could not read it: {e}"),
                        });
                        return;
                    }
                };
                let total = chunk_count(size);
                let now = Instant::now();
                let offer = FileMsg::Offer {
                    id,
                    size,
                    hash,
                    name: name.clone(),
                };
                st.outgoing.insert(
                    id,
                    Outgoing {
                        file,
                        name,
                        size,
                        hash,
                        total,
                        phase: Phase::Offered,
                        created: now,
                        last_offer: now,
                        last_heard: now,
                        acked: vec![false; total as usize],
                        acked_count: 0,
                        base: 0,
                        sent_at: vec![None; total as usize],
                        resent: vec![false; total as usize],
                        cwnd: CWND_START,
                        ssthresh: CWND_MAX,
                        srtt: None,
                        last_backoff: now,
                        rate: Rate::new(),
                    },
                );
                drop(st);
                let _ = conn.send_file(&offer);
            })
            .map_err(|e| TransferError::Io(shown, e))?;
        Ok(id)
    }

    /// Say yes to an incoming offer: create the hidden part file and start.
    pub fn accept(&self, id: u32) -> Result<(), TransferError> {
        let mut st = self.state.lock().unwrap();
        let inc = st.incoming.get_mut(&id).ok_or(TransferError::Unknown)?;
        if inc.part.is_none() {
            let dir = self.save_dir();
            let (f, p) = create_part(&dir, id)
                .map_err(|e| TransferError::Io(dir.display().to_string(), e))?;
            if let Err(e) = f.set_len(inc.size) {
                let _ = fs::remove_file(&p);
                return Err(TransferError::Io(p.display().to_string(), e));
            }
            inc.part = Some((f, p));
            inc.got = vec![false; inc.total as usize];
            inc.phase = Phase::Moving;
            inc.last_heard = Instant::now();
        }
        drop(st);
        let _ = self.conn.send_file(&FileMsg::Accept { id });
        Ok(())
    }

    /// Say no to an offer, or stop a transfer in either direction.
    pub fn cancel(&self, id: u32) -> Result<(), TransferError> {
        let mut st = self.state.lock().unwrap();
        let reason = if let Some(inc) = st.incoming.remove(&id) {
            let r = if inc.part.is_some() {
                CancelReason::Cancelled
            } else {
                CancelReason::Declined
            };
            discard(inc);
            remember(&mut st.refused_in, id);
            r
        } else if st.outgoing.remove(&id).is_some() {
            CancelReason::Cancelled
        } else if st.preparing.remove(&id).is_some() {
            return Ok(()); // never offered: nothing to tell them
        } else {
            return Err(TransferError::Unknown);
        };
        drop(st);
        self.send_cancel(id, reason);
        Ok(())
    }

    fn send_cancel(&self, id: u32, reason: CancelReason) {
        for _ in 0..3 {
            let _ = self.conn.send_file(&FileMsg::Cancel { id, reason });
        }
    }

    /// Incoming offers that are still waiting for a yes or no, oldest first.
    pub fn pending_offers(&self) -> Vec<Progress> {
        let mut v: Vec<Progress> = self
            .progress()
            .into_iter()
            .filter(|p| p.dir == Direction::Down && p.phase == Phase::Offered)
            .collect();
        v.sort_by_key(|p| p.id);
        v
    }

    /// Snapshot of every live transfer, for the UI.
    pub fn progress(&self) -> Vec<Progress> {
        let st = self.state.lock().unwrap();
        let mut v = Vec::new();
        for (&id, o) in &st.outgoing {
            v.push(Progress {
                id,
                dir: Direction::Up,
                name: o.name.clone(),
                size: o.size,
                done_bytes: (o.acked_count as u64 * CHUNK as u64).min(o.size),
                phase: o.phase,
                rate: o.rate.value,
            });
        }
        for (&id, i) in &st.incoming {
            v.push(Progress {
                id,
                dir: Direction::Down,
                name: i.name.clone(),
                size: i.size,
                done_bytes: (i.got_count as u64 * CHUNK as u64).min(i.size),
                phase: i.phase,
                rate: i.rate.value,
            });
        }
        for (&id, (name, size)) in &st.preparing {
            v.push(Progress {
                id,
                dir: Direction::Up,
                name: name.clone(),
                size: *size,
                done_bytes: 0,
                phase: Phase::Preparing,
                rate: 0.0,
            });
        }
        for (&id, (name, size)) in &st.verifying_in {
            v.push(Progress {
                id,
                dir: Direction::Down,
                name: name.clone(),
                size: *size,
                done_bytes: *size,
                phase: Phase::Verifying,
                rate: 0.0,
            });
        }
        v.sort_by_key(|p| (p.dir == Direction::Down, p.id));
        v
    }

    /// Handle a file message from the peer (called by the receive thread).
    pub fn on_message(&self, msg: FileMsg) {
        match msg {
            FileMsg::Offer {
                id,
                size,
                hash,
                name,
            } => self.on_offer(id, size, hash, name),
            FileMsg::Accept { id } => {
                let mut st = self.state.lock().unwrap();
                if let Some(o) = st.outgoing.get_mut(&id) {
                    o.last_heard = Instant::now();
                    if o.phase == Phase::Offered {
                        o.phase = Phase::Moving;
                    }
                }
            }
            FileMsg::Cancel { id, reason } => {
                let mut st = self.state.lock().unwrap();
                let name = if let Some(o) = st.outgoing.remove(&id) {
                    Some((o.name, Direction::Up))
                } else if let Some(inc) = st.incoming.remove(&id) {
                    remember(&mut st.refused_in, id);
                    let n = inc.name.clone();
                    discard(inc);
                    Some((n, Direction::Down))
                } else {
                    None
                };
                drop(st);
                if let Some((name, dir)) = name {
                    let why = match (reason, dir) {
                        (CancelReason::Declined, _) => "they declined",
                        (CancelReason::Cancelled, _) => "they cancelled",
                        (CancelReason::Failed, _) => "it failed on their side",
                    };
                    self.emit(CallEvent::FileFailed {
                        dir,
                        name,
                        reason: why.into(),
                    });
                }
            }
            FileMsg::Chunk { id, index, data } => self.on_chunk(id, index, &data),
            FileMsg::Ack { id, base, bitmap } => self.on_ack(id, base, &bitmap),
            FileMsg::Done { id, ok } => {
                let mut st = self.state.lock().unwrap();
                if let Some(o) = st.outgoing.remove(&id) {
                    drop(st);
                    self.emit(if ok {
                        CallEvent::FileSent { name: o.name }
                    } else {
                        CallEvent::FileFailed {
                            dir: Direction::Up,
                            name: o.name,
                            reason: "the file arrived damaged".into(),
                        }
                    });
                }
            }
        }
    }

    fn on_offer(&self, id: u32, size: u64, hash: [u8; HASH_LEN], name: String) {
        let mut st = self.state.lock().unwrap();
        if st.refused_in.contains(&id) {
            drop(st);
            self.send_cancel(id, CancelReason::Declined);
            return;
        }
        if let Some(&ok) = st.finished_in.get(&id) {
            drop(st);
            let _ = self.conn.send_file(&FileMsg::Done { id, ok });
            return;
        }
        if let Some(inc) = st.incoming.get_mut(&id) {
            inc.last_heard = Instant::now();
            let accepted = inc.part.is_some();
            drop(st);
            if accepted {
                let _ = self.conn.send_file(&FileMsg::Accept { id });
            }
            return;
        }
        // Refuse sizes we would not track, before allocating anything for
        // them, and offers beyond what anyone could sensibly answer.
        let waiting = st.incoming.values().filter(|i| i.part.is_none()).count();
        if size > MAX_FILE || waiting >= MAX_PENDING_OFFERS {
            remember(&mut st.refused_in, id);
            drop(st);
            self.send_cancel(id, CancelReason::Declined);
            return;
        }
        let total = chunk_count(size);
        let name = safe_name(&name);
        st.incoming.insert(
            id,
            Incoming {
                name: name.clone(),
                size,
                hash,
                total,
                phase: Phase::Offered,
                part: None,
                // Allocated on accept, so an unanswered offer costs nothing.
                got: Vec::new(),
                got_count: 0,
                base: 0,
                unacked: 0,
                first_unacked: None,
                last_heard: Instant::now(),
                rate: Rate::new(),
            },
        );
        drop(st);
        self.emit(CallEvent::FileOffered {
            leg: self.leg,
            id,
            name,
            size,
        });
    }

    fn on_chunk(&self, id: u32, index: u32, data: &[u8]) {
        let mut st = self.state.lock().unwrap();
        if let Some(&ok) = st.finished_in.get(&id) {
            drop(st);
            let _ = self.conn.send_file(&FileMsg::Done { id, ok });
            return;
        }
        let Some(inc) = st.incoming.get_mut(&id) else {
            return;
        };
        let Some((file, _)) = &inc.part else {
            return; // not accepted; the sender should not be sending yet
        };
        if index >= inc.total {
            return;
        }
        inc.last_heard = Instant::now();
        if !inc.got[index as usize] {
            let n = chunk_len(inc.size, index);
            if let Err(e) = write_all_at(file, &data[..n], index as u64 * CHUNK as u64) {
                let inc = st.incoming.remove(&id).unwrap();
                remember(&mut st.refused_in, id);
                let name = inc.name.clone();
                discard(inc);
                drop(st);
                self.send_cancel(id, CancelReason::Failed);
                self.emit(CallEvent::FileFailed {
                    dir: Direction::Down,
                    name,
                    reason: format!("could not write: {e}"),
                });
                return;
            }
            inc.got[index as usize] = true;
            inc.got_count += 1;
            inc.rate.add(n);
            while inc.base < inc.total && inc.got[inc.base as usize] {
                inc.base += 1;
            }
        }
        // Count duplicates too: they mean our last ack was probably lost.
        inc.unacked += 1;
        inc.first_unacked.get_or_insert_with(Instant::now);
        let complete = inc.got_count == inc.total;
        let ack = (complete || inc.unacked >= ACK_EVERY).then(|| {
            inc.unacked = 0;
            inc.first_unacked = None;
            inc.ack(id)
        });
        if complete {
            // Check the hash on a thread of its own: this one carries the
            // call's audio, and a big file takes seconds to hash.
            let inc = st.incoming.remove(&id).unwrap();
            st.verifying_in.insert(id, (inc.name.clone(), inc.size));
            drop(st);
            if let Some(a) = ack {
                let _ = self.conn.send_file(&a);
            }
            let state = self.state.clone();
            let conn = self.conn.clone();
            let events = self.events.lock().unwrap().clone();
            let dir = self.save_dir();
            let _ = std::thread::Builder::new()
                .name(format!("check-{id}"))
                .spawn(move || {
                    let result = finish(&dir, inc);
                    {
                        let mut st = state.lock().unwrap();
                        st.verifying_in.remove(&id);
                        remember_done(&mut st.finished_in, id, result.is_ok());
                    }
                    let _ = conn.send_file(&FileMsg::Done {
                        id,
                        ok: result.is_ok(),
                    });
                    let _ = events.send(match result {
                        Ok((name, path)) => CallEvent::FileReceived { name, path },
                        Err((name, reason)) => CallEvent::FileFailed {
                            dir: Direction::Down,
                            name,
                            reason,
                        },
                    });
                });
            return;
        }
        drop(st);
        if let Some(a) = ack {
            let _ = self.conn.send_file(&a);
        }
    }

    fn on_ack(&self, id: u32, base: u32, bitmap: &[u8; (ACK_SPAN / 8) as usize]) {
        let mut st = self.state.lock().unwrap();
        let Some(o) = st.outgoing.get_mut(&id) else {
            return;
        };
        let now = Instant::now();
        o.last_heard = now;
        if o.phase == Phase::Offered {
            o.phase = Phase::Moving; // the accept was lost but data is flowing
        }
        let mut newly = 0u32;
        let mut mark = |o: &mut Outgoing, c: u32| {
            if c < o.total && !o.acked[c as usize] {
                o.acked[c as usize] = true;
                o.acked_count += 1;
                newly += 1;
                // RTT sample only from chunks sent once (Karn's rule).
                if !o.resent[c as usize] {
                    if let Some(t) = o.sent_at[c as usize] {
                        let sample = now.duration_since(t);
                        o.srtt = Some(match o.srtt {
                            Some(s) => (s * 7 + sample) / 8,
                            None => sample,
                        });
                    }
                }
                o.rate.add(chunk_len(o.size, c));
            }
        };
        for c in o.base..base.min(o.total) {
            mark(o, c);
        }
        for i in 0..ACK_SPAN {
            if bitmap[(i / 8) as usize] & (1 << (i % 8)) != 0 {
                // A bogus base near u32::MAX must not wrap around.
                if let Some(c) = base.checked_add(1 + i) {
                    mark(o, c);
                }
            }
        }
        while o.base < o.total && o.acked[o.base as usize] {
            o.base += 1;
        }
        let n = newly as f64;
        if o.cwnd < o.ssthresh {
            o.cwnd += n;
        } else {
            o.cwnd += n / o.cwnd;
        }
        o.cwnd = o.cwnd.min(CWND_MAX);
        if o.acked_count == o.total {
            o.phase = Phase::Verifying;
        }
    }

    /// Do timed work: send chunks, retransmit, re-offer, send delayed acks,
    /// and time out dead transfers. Call every few milliseconds.
    pub fn tick(&self) {
        let now = Instant::now();
        let mut out: Vec<FileMsg> = Vec::new();
        let mut failed: Vec<(u32, Direction, String, String, bool)> = Vec::new();
        let mut st = self.state.lock().unwrap();

        for (&id, o) in st.outgoing.iter_mut() {
            match o.phase {
                // Never in `outgoing`: hashing files live in `preparing`.
                Phase::Preparing => continue,
                Phase::Offered => {
                    if now.duration_since(o.created) > OFFER_TIMEOUT {
                        failed.push((id, Direction::Up, o.name.clone(), "no answer".into(), true));
                    } else if now.duration_since(o.last_offer) > OFFER_RETRY {
                        o.last_offer = now;
                        out.push(FileMsg::Offer {
                            id,
                            size: o.size,
                            hash: o.hash,
                            name: o.name.clone(),
                        });
                    }
                    continue;
                }
                Phase::Verifying => {
                    // Probe so a lost DONE gets re-sent.
                    if now.duration_since(o.last_offer) > OFFER_RETRY {
                        o.last_offer = now;
                        if let Some(m) = read_chunk(o, o.total - 1, id) {
                            out.push(m);
                        }
                    }
                }
                Phase::Moving => {}
            }
            if now.duration_since(o.last_heard) > STALL_TIMEOUT {
                failed.push((
                    id,
                    Direction::Up,
                    o.name.clone(),
                    "connection stalled".into(),
                    true,
                ));
                continue;
            }
            if o.phase != Phase::Moving {
                continue;
            }
            let rto = o.rto();
            let mut room = (o.cwnd as usize).saturating_sub(o.in_flight(now, rto));
            let end = (o.base + ACK_SPAN + 1).min(o.total);
            let mut sent = 0usize;
            let mut lost = false;
            for c in o.base..end {
                if room == 0 || sent >= BURST {
                    break;
                }
                let ci = c as usize;
                if o.acked[ci] {
                    continue;
                }
                let due = match o.sent_at[ci] {
                    None => true,
                    Some(t) if now.duration_since(t) >= rto => {
                        o.resent[ci] = true;
                        lost = true;
                        true
                    }
                    Some(_) => false,
                };
                if !due {
                    continue;
                }
                match read_chunk(o, c, id) {
                    Some(m) => out.push(m),
                    None => {
                        failed.push((
                            id,
                            Direction::Up,
                            o.name.clone(),
                            "could not read the file".into(),
                            true,
                        ));
                        break;
                    }
                }
                o.sent_at[ci] = Some(now);
                room -= 1;
                sent += 1;
            }
            // Back off at most once per round trip.
            if lost && now.duration_since(o.last_backoff) > rto {
                o.ssthresh = (o.cwnd / 2.0).max(CWND_MIN);
                o.cwnd = o.ssthresh;
                o.last_backoff = now;
            }
        }

        for (&id, inc) in st.incoming.iter_mut() {
            if inc.part.is_none() {
                continue; // waiting for the user
            }
            if inc
                .first_unacked
                .is_some_and(|t| now.duration_since(t) >= ACK_DELAY)
            {
                inc.unacked = 0;
                inc.first_unacked = None;
                out.push(inc.ack(id));
            }
            if now.duration_since(inc.last_heard) > STALL_TIMEOUT {
                failed.push((
                    id,
                    Direction::Down,
                    inc.name.clone(),
                    "connection stalled".into(),
                    true,
                ));
            }
        }

        for (id, dir, _, _, _) in &failed {
            match dir {
                Direction::Up => {
                    st.outgoing.remove(id);
                }
                Direction::Down => {
                    if let Some(inc) = st.incoming.remove(id) {
                        discard(inc);
                    }
                    remember(&mut st.refused_in, *id);
                }
            }
        }
        drop(st);

        for m in &out {
            let _ = self.conn.send_file(m);
        }
        for (id, dir, name, reason, tell_peer) in failed {
            if tell_peer {
                self.send_cancel(id, CancelReason::Failed);
            }
            self.emit(CallEvent::FileFailed { dir, name, reason });
        }
    }

    /// Is data moving (or about to)? Then `tick` needs calling every few
    /// milliseconds; otherwise a few times a second is plenty (offers are
    /// re-sent once a second).
    pub fn busy(&self) -> bool {
        let st = self.state.lock().unwrap();
        st.outgoing.values().any(|o| o.phase != Phase::Offered)
            || st.incoming.values().any(|i| i.part.is_some())
    }

    /// End of call: drop half-received files.
    pub fn shutdown(&self) {
        let mut st = self.state.lock().unwrap();
        for (_, inc) in st.incoming.drain() {
            discard(inc);
        }
        st.outgoing.clear();
    }
}

/// Remember a refused id, forgetting an arbitrary old one past the bound.
fn remember(set: &mut HashSet<u32>, id: u32) {
    if set.len() >= MAX_REMEMBERED {
        if let Some(&old) = set.iter().next() {
            set.remove(&old);
        }
    }
    set.insert(id);
}

fn remember_done(map: &mut HashMap<u32, bool>, id: u32, ok: bool) {
    if map.len() >= MAX_REMEMBERED {
        if let Some(&old) = map.keys().next() {
            map.remove(&old);
        }
    }
    map.insert(id, ok);
}

/// Size and BLAKE2s-256 of everything readable from `file`.
fn hash_file(file: &mut File) -> io::Result<(u64, [u8; HASH_LEN])> {
    let mut h = Blake2s256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, h.finalize().into()))
}

fn read_chunk(o: &Outgoing, c: u32, id: u32) -> Option<FileMsg> {
    let n = chunk_len(o.size, c);
    let mut data = vec![0u8; n];
    read_exact_at(&o.file, &mut data, c as u64 * CHUNK as u64).ok()?;
    Some(FileMsg::Chunk { id, index: c, data })
}

/// Read exactly `buf` at `offset` without moving the file cursor. Unix has
/// this on `FileExt`; Windows has `seek_read`, which also leaves the cursor.
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut buf = buf;
        let mut offset = offset;
        while !buf.is_empty() {
            match file.seek_read(buf, offset) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short read")),
                Ok(n) => {
                    buf = &mut buf[n..];
                    offset += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, buf, offset);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "positional read",
        ))
    }
}

/// Write all of `data` at `offset` without moving the file cursor.
fn write_all_at(file: &File, data: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(data, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut data = data;
        let mut offset = offset;
        while !data.is_empty() {
            match file.seek_write(data, offset) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "short write")),
                Ok(n) => {
                    data = &data[n..];
                    offset += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, data, offset);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "positional write",
        ))
    }
}

fn create_part(dir: &Path, id: u32) -> io::Result<(File, PathBuf)> {
    fs::create_dir_all(dir)?;
    for n in 0..1000u32 {
        let p = dir.join(format!(".{}-incoming-{id}-{n}.part", crate::APP_NAME));
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        // Owner-only on Unix. Windows ACLs stay the default for this folder.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&p) {
            Ok(f) => return Ok((f, p)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many leftover .part files",
    ))
}

fn discard(inc: Incoming) {
    if let Some((f, p)) = inc.part {
        drop(f);
        let _ = fs::remove_file(p);
    }
}

/// Check the hash and move the part file to its real name.
fn finish(dir: &Path, inc: Incoming) -> Result<(String, PathBuf), (String, String)> {
    let name = inc.name.clone();
    let Some((mut f, part)) = inc.part else {
        return Err((name, "not accepted".into()));
    };
    let fail = |reason: String, part: &Path| {
        let _ = fs::remove_file(part);
        Err((name.clone(), reason))
    };
    let mut h = Blake2s256::new();
    let mut buf = vec![0u8; 64 * 1024];
    use std::io::Seek;
    if let Err(e) = f.seek(io::SeekFrom::Start(0)) {
        return fail(format!("could not re-read: {e}"), &part);
    }
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(e) => return fail(format!("could not re-read: {e}"), &part),
        }
    }
    let got: [u8; HASH_LEN] = h.finalize().into();
    if got != inc.hash {
        return fail("the file arrived damaged (hash mismatch)".into(), &part);
    }
    drop(f);
    let dest = match place(&part, dir, &name) {
        Ok(d) => d,
        Err(e) => return fail(format!("could not save: {e}"), &part),
    };
    quarantine(&dest);
    Ok((name, dest))
}

/// Move the finished part file to `name` in `dir` (or `name (1)`, ...)
/// without ever replacing an existing file: a hard link fails if the name is
/// taken, even if something created it a moment ago. Filesystems without
/// hard links (FAT, some network drives) fall back to check-then-rename.
fn place(part: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    for _ in 0..1000 {
        let dest = unique_path(dir, name);
        match fs::hard_link(part, &dest) {
            Ok(()) => {
                let _ = fs::remove_file(part);
                return Ok(dest);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                fs::rename(part, &dest)?;
                return Ok(dest);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free file name",
    ))
}

/// Mark a received file as downloaded from the internet (as browsers and
/// AirDrop do), so macOS Gatekeeper checks an app or script before it first
/// runs. Best effort; a no-op elsewhere.
fn quarantine(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::process::Command::new("/usr/bin/xattr")
            .arg("-w")
            .arg("com.apple.quarantine")
            .arg(format!("0081;{secs:08x};{};", crate::APP_NAME))
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// `photo.jpg`, then `photo (1).jpg`, `photo (2).jpg`, ... Never overwrites.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    // `symlink_metadata`, not `exists`: a dangling symlink still takes the name.
    let taken = |p: &Path| fs::symlink_metadata(p).is_ok();
    let p = dir.join(name);
    if !taken(&p) {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1.. {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !taken(&p) {
            return p;
        }
    }
    unreachable!()
}

/// Turn whatever name the peer sent into a plain file name that cannot
/// escape the save folder, hide itself, or carry control characters.
pub fn safe_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|&c| !c.is_control() && !crate::tui::is_invisible_format(c))
        .map(|c| if c == ':' { '_' } else { c })
        .collect();
    // Any leading run of dots and spaces (". .bashrc" must not become
    // ".bashrc").
    let trimmed = cleaned
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    let mut s = trimmed.to_string();
    while s.len() > MAX_NAME {
        s.pop();
    }
    if s.is_empty() {
        "file".into()
    } else {
        s
    }
}

/// Where received files go unless `--save-dir` says otherwise.
pub fn default_save_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Clean up a path typed or dragged into the terminal: surrounding quotes,
/// backslash-escaped spaces, and a leading `~/`.
pub fn clean_typed_path(s: &str) -> PathBuf {
    let s = s.trim();
    let s = s
        .strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .or_else(|| s.strip_prefix('"').and_then(|x| x.strip_suffix('"')))
        .map(str::to_string)
        .unwrap_or_else(|| {
            let mut out = String::new();
            let mut it = s.chars();
            while let Some(c) = it.next() {
                if c == '\\' {
                    if let Some(n) = it.next() {
                        out.push(n);
                    }
                } else {
                    out.push(c);
                }
            }
            out
        });
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(h) = dirs::home_dir() {
            return h.join(rest);
        }
    }
    PathBuf::from(s)
}

/// `2.4 MB`, `512 KB`, `12 B`.
pub fn human_size(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.1} MB", n / 1e6)
    } else if n >= 1e3 {
        format!("{:.0} KB", n / 1e3)
    } else {
        format!("{n} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_or_hide() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\x\\evil.exe"), "evil.exe");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name(". .bashrc"), "bashrc");
        assert_eq!(safe_name(" . . .ssh"), "ssh");
        assert_eq!(safe_name("..."), "file");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("a\u{1b}[31mb.txt"), "a[31mb.txt");
        assert_eq!(safe_name("photo 1.jpg"), "photo 1.jpg");
        assert_eq!(safe_name("invoice\u{202e}fdp.app"), "invoicefdp.app");
        assert!(safe_name(&"x".repeat(1000)).len() <= MAX_NAME);
    }

    #[test]
    fn hostile_names_always_become_safe_file_names() {
        let mut x: u64 = 0xdead_beef_0bad_f00d;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let alphabet: Vec<char> = "./\\:..\u{0}\u{1b}\n\r\t \u{202e}\u{200b}\u{feff}aé名✦-_"
            .chars()
            .collect();
        for _ in 0..50_000 {
            let n = (rnd() % 300) as usize;
            let raw: String = (0..n)
                .map(|_| alphabet[(rnd() as usize) % alphabet.len()])
                .collect();
            let s = safe_name(&raw);
            assert!(!s.is_empty() && s.len() <= MAX_NAME, "{raw:?} -> {s:?}");
            assert!(!s.starts_with('.'), "{raw:?} -> {s:?}");
            assert!(!s.contains(['/', '\\', ':']), "{raw:?} -> {s:?}");
            assert!(
                s.chars()
                    .all(|c| !c.is_control() && !crate::tui::is_invisible_format(c)),
                "{raw:?} -> {s:?}"
            );
        }
    }

    #[test]
    fn typed_paths_are_cleaned() {
        assert_eq!(
            clean_typed_path("'/tmp/my photo.jpg' "),
            PathBuf::from("/tmp/my photo.jpg")
        );
        assert_eq!(
            clean_typed_path("/tmp/my\\ photo.jpg"),
            PathBuf::from("/tmp/my photo.jpg")
        );
        assert_eq!(clean_typed_path("\"/tmp/a b\""), PathBuf::from("/tmp/a b"));
    }

    #[test]
    fn unique_paths_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("sending-uniq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_path(&dir, "a.jpg"), dir.join("a.jpg"));
        fs::write(dir.join("a.jpg"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.jpg"), dir.join("a (1).jpg"));
        fs::write(dir.join("noext"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "noext"), dir.join("noext (1)"));
        // A dangling symlink counts as taken (and is never followed).
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("link.txt")).unwrap();
            assert_eq!(unique_path(&dir, "link.txt"), dir.join("link (1).txt"));
            let part = dir.join(".part");
            fs::write(&part, b"data").unwrap();
            let got = place(&part, &dir, "link.txt").unwrap();
            assert_eq!(got, dir.join("link (1).txt"));
            assert_eq!(fs::read(&got).unwrap(), b"data");
            assert!(!part.exists());
            assert!(fs::symlink_metadata(dir.join("link.txt"))
                .unwrap()
                .file_type()
                .is_symlink());
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
