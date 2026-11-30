//! Handshake and encrypted transport over a plain UDP socket.
//!
//! * Handshake: `Noise_IK_25519_ChaChaPoly_BLAKE2s`. The caller knows the
//!   callee's static key from the invite; the callee only answers callers on
//!   its allow-list. Fresh ephemeral keys per call give forward secrecy.
//! * Transport: Noise's stateless transport mode with an explicit 64-bit
//!   nonce on every packet (UDP can drop or reorder), plus a sliding replay
//!   window.
//! * Replay of a captured handshake message: message 1 carries a timestamp
//!   and the callee only treats the call as connected after the first
//!   authenticated transport packet, which a replayer cannot produce.

use crate::file::FileMsg;
use crate::handshake::{self, HS_COOKIE_LEN};
use crate::identity::{
    is_weak_key, join_digest, Identity, JoinDigest, JoinToken, PublicId, JOIN_TOKEN_LEN, KEY_LEN,
};
use crate::packet::{self, inner, MAX_PACKET, NONCE_LEN, TAG_LEN};
use crate::relay::{COOKIE_LEN, SEEN_TAG_LEN};
use crate::replay::ReplayWindow;
use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How far apart the two clocks may be before a handshake is refused.
pub const MAX_CLOCK_SKEW_SECS: u64 = 15 * 60;
/// Retransmit interval for handshake messages.
const HS_RETRY: Duration = Duration::from_millis(400);
/// Socket poll granularity.
const POLL: Duration = Duration::from_millis(50);
/// How long an answered handshake waits for the caller's first authenticated
/// packet. Long enough to cover a caller that keeps retransmitting the same
/// HS1 because every HS2 got lost (callers give up after 20 s).
const PENDING_TTL: Duration = Duration::from_secs(20);
/// Most answered-but-unconfirmed handshakes kept at once (oldest dropped
/// first), so stray or replayed handshakes can't crowd out a real caller.
const MAX_PENDING: usize = 8;
/// An HS1 is accepted while its timestamp is within the clock skew of ours,
/// i.e. for up to twice the skew; remember answered ones that long.
const SEEN_HS1_TTL: Duration = Duration::from_secs(2 * MAX_CLOCK_SKEW_SECS + 60);
/// Bound on the replay cache (only handshakes that passed every check, i.e.
/// from real friends, are stored, so this is never reached in practice).
const SEEN_HS1_MAX: usize = 4096;
/// How often a caller also sends a version-1 handshake, which only an older
/// listener answers (so the caller can say "they need to update").
const PROBE_EVERY: Duration = Duration::from_secs(1);
/// Marks a version probe: the lowest byte of its timestamp. Older listeners
/// don't look; a current one ignores probes instead of reporting an old client.
const PROBE_MARK: u8 = 0xA5;
/// Handshakes needing Diffie-Hellman work per second above which a listener
/// insists on a cookie (proof of a real source address) first.
const BUSY_HS1_PER_SEC: u32 = 20;
/// How long a listener stays that strict after a burst.
const BUSY_FOR: Duration = Duration::from_secs(5);
/// While busy, handshakes each source address may still start, per second
/// (and in a burst).
const BUSY_PER_SOURCE: f64 = 2.0;
const BUSY_SOURCE_BURST: f64 = 4.0;
/// Cookies are keyed by a secret replaced this often (a cookie made with the
/// previous one still counts).
const COOKIE_SECRET_EVERY: Duration = Duration::from_secs(120);

thread_local! {
    /// Handshakes this thread did Diffie-Hellman work for (tests use it to
    /// check that junk and floods cost nothing).
    static HANDSHAKE_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many handshakes the current thread has done Diffie-Hellman work for.
/// Only meaningful for tests: it shows which packets were dropped for free.
pub fn handshake_work_on_this_thread() -> u64 {
    HANDSHAKE_WORK.with(|w| w.get())
}

fn count_handshake_work() {
    HANDSHAKE_WORK.with(|w| w.set(w.get() + 1));
}

/// A version-1 HS1 to `remote` (the old prologue, a marked timestamp), and
/// the handshake that can read an older listener's answer to it.
fn v1_probe(
    params: &snow::params::NoiseParams,
    me: &Identity,
    remote: &PublicId,
    token: Option<JoinToken>,
) -> Result<(snow::HandshakeState, Vec<u8>), SessionError> {
    let prologue = crate::prologue_for(1);
    let mut hs = builder(params, &prologue, me)?
        .remote_public_key(&remote.0)?
        .build_initiator()?;
    // Within a few minutes of now (older listeners check that), marked.
    let ts = (now_secs() & !0xFF) | PROBE_MARK as u64;
    let mut hello = ts.to_be_bytes().to_vec();
    if let Some(t) = token {
        hello.extend_from_slice(&t);
    }
    let mut msg = vec![0u8; MAX_PACKET];
    msg[0] = packet::HS1;
    let n = hs.write_message(&hello, &mut msg[1..])?;
    msg.truncate(1 + n);
    Ok((hs, msg))
}

/// The last friend who tried to call with a version-1 Sending, and when.
static OLD_PEER_NOTICE: Mutex<Option<(PublicId, Instant)>> = Mutex::new(None);

/// Someone allowed to call (a friend, or a join-code holder) tried in the
/// last minute with an older Sending that can't talk to this one.
pub fn recent_old_version_caller() -> Option<PublicId> {
    OLD_PEER_NOTICE
        .lock()
        .unwrap()
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(60))
        .map(|(who, _)| who)
}

/// Read a version-1 HS1 (never answered) to learn whether a friend with an
/// old Sending is trying to call, so our user can be told. Costs two DH
/// operations; the caller rate-limits it.
fn notice_old_caller(
    pkt: &[u8],
    me: &Identity,
    allow: &dyn Fn(&PublicId) -> bool,
    tokens: &[JoinDigest],
) -> Option<(PublicId, snow::HandshakeState)> {
    let params: snow::params::NoiseParams = crate::NOISE_PARAMS.parse().expect("params");
    let prologue = crate::prologue_for(1);
    let mut hs = builder(&params, &prologue, me)
        .ok()?
        .build_responder()
        .ok()?;
    count_handshake_work();
    let mut payload = [0u8; 64];
    let pn = hs.read_message(&pkt[1..], &mut payload).ok()?;
    let rs = hs
        .get_remote_static()
        .and_then(|k| <[u8; KEY_LEN]>::try_from(k).ok())?;
    if pn < 8 || payload[7] == PROBE_MARK || is_weak_key(&rs) {
        return None; // malformed, or a current caller's version probe
    }
    // A recorded old handshake replayed later is neither news nor worth an answer.
    let ts = u64::from_be_bytes(payload[..8].try_into().ok()?);
    if now_secs().abs_diff(ts) > MAX_CLOCK_SKEW_SECS {
        return None;
    }
    let caller = PublicId(rs);
    let invited = pn == 8 + JOIN_TOKEN_LEN && {
        let mut t = [0u8; JOIN_TOKEN_LEN];
        t.copy_from_slice(&payload[8..8 + JOIN_TOKEN_LEN]);
        let d = join_digest(&t);
        tokens.iter().any(|k| ct_eq(k, &d))
    };
    if !(invited || allow(&caller)) {
        return None;
    }
    *OLD_PEER_NOTICE.lock().unwrap() = Some((caller, Instant::now()));
    Some((caller, hs))
}

/// What an older Sending is told, as a message on its call screen, by a
/// current one it can't really talk to.
pub const UPDATE_NOTE: &str = "Your Sending is out of date: the person on the other end runs \
a newer version, which can't talk to this one. Update it (run the install line again), then \
try again. This call will end by itself.";

/// How long such a call stays up so the message can be read.
const COURTESY_LINGER: Duration = Duration::from_secs(8);

/// Tell an older Sending, over a version-1 session it just confirmed, that
/// it must update: the message, a short wait so it can be read, then a
/// hang-up (so it doesn't try to reconnect). Only ever sends.
fn tell_to_update(conn: Connection) {
    let _ = std::thread::Builder::new()
        .name("old-peer".into())
        .spawn(move || {
            let _ = conn.send_text(UPDATE_NOTE);
            std::thread::sleep(COURTESY_LINGER);
            let _ = conn.send_bye();
        });
}

/// A listener's flood defence: counts handshakes that need DH work and,
/// past a threshold, insists on cookies and rate-limits each source.
struct Busy {
    window: Instant,
    count: u32,
    until: Option<Instant>,
    secret: [u8; 32],
    old_secret: [u8; 32],
    rotated: Instant,
    sources: std::collections::HashMap<SocketAddr, (f64, Instant)>,
}

impl Busy {
    fn new() -> Self {
        let mut secret = [0u8; 32];
        crate::stun::getrandom(&mut secret);
        let now = Instant::now();
        Busy {
            window: now,
            count: 0,
            until: None,
            secret,
            old_secret: secret,
            rotated: now,
            sources: std::collections::HashMap::new(),
        }
    }

    fn busy(&mut self, now: Instant) -> bool {
        if now.duration_since(self.rotated) >= COOKIE_SECRET_EVERY {
            self.old_secret = self.secret;
            crate::stun::getrandom(&mut self.secret);
            self.rotated = now;
        }
        self.until.is_some_and(|u| now < u)
    }

    /// One more handshake is about to cost DH work.
    fn note(&mut self, now: Instant) {
        if now.duration_since(self.window) >= Duration::from_secs(1) {
            self.window = now;
            self.count = 0;
        }
        self.count += 1;
        if self.count > BUSY_HS1_PER_SEC {
            self.until = Some(now + BUSY_FOR);
        }
    }

    /// The cookie for a sender: its address, and the relay room it came
    /// through (all relayed callers share the relay's address).
    fn cookie(secret: &[u8; 32], from: SocketAddr, room: Option<[u8; 32]>) -> [u8; HS_COOKIE_LEN] {
        handshake::mac(
            secret,
            &[
                &crate::relay::encode_addr(from),
                room.as_ref().map_or(&[][..], |r| &r[..]),
            ],
        )
    }

    fn mac2_ok(&self, pkt: &[u8], from: SocketAddr, room: Option<[u8; 32]>) -> bool {
        [&self.secret, &self.old_secret]
            .iter()
            .any(|s| handshake::hs1_mac2_ok(pkt, &Self::cookie(s, from, room)))
    }

    /// May this (proven) source start another handshake now?
    fn source_ok(&mut self, from: SocketAddr, now: Instant) -> bool {
        if self.sources.len() > 4096 {
            self.sources.clear();
        }
        let (tokens, last) = self.sources.entry(from).or_insert((BUSY_SOURCE_BURST, now));
        *tokens = (*tokens + now.duration_since(*last).as_secs_f64() * BUSY_PER_SOURCE)
            .min(BUSY_SOURCE_BURST);
        *last = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Ephemeral keys of the HS1s this process has answered, with when. A
/// captured HS1 replayed later is recognised by its (plaintext) ephemeral key
/// and ignored before any Diffie-Hellman work, so it can neither cost us CPU
/// nor produce a reply. Process-wide so it survives a listener restarting
/// between calls.
static SEEN_HS1: std::sync::LazyLock<Mutex<std::collections::HashMap<[u8; KEY_LEN], Instant>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// The last friend (or join-code holder) turned away because their clock
/// is too far from ours: who, by how many seconds (theirs minus ours), when.
static CLOCK_NOTICE: Mutex<Option<(PublicId, i64, Instant)>> = Mutex::new(None);

/// A friend tried to call in the last minute but was refused because their
/// clock is off by more than [`MAX_CLOCK_SKEW_SECS`]: who, and by how many
/// seconds (their clock minus ours). Only authenticated callers who would
/// otherwise have been let in are reported.
pub fn recent_clock_refusal() -> Option<(PublicId, i64)> {
    CLOCK_NOTICE
        .lock()
        .unwrap()
        .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(60))
        .map(|(who, skew, _)| (who, skew))
}

fn hs1_seen_before(ephemeral: &[u8; KEY_LEN]) -> bool {
    SEEN_HS1
        .lock()
        .unwrap()
        .get(ephemeral)
        .is_some_and(|t| t.elapsed() < SEEN_HS1_TTL)
}

fn remember_hs1(ephemeral: [u8; KEY_LEN]) {
    let mut seen = SEEN_HS1.lock().unwrap();
    let now = Instant::now();
    if seen.len() >= SEEN_HS1_MAX {
        seen.retain(|_, t| now.duration_since(*t) < SEEN_HS1_TTL);
    }
    if seen.len() >= SEEN_HS1_MAX {
        if let Some(oldest) = seen.iter().min_by_key(|(_, t)| **t).map(|(k, _)| *k) {
            seen.remove(&oldest);
        }
    }
    seen.insert(ephemeral, now);
}

/// The sender's ephemeral public key, sent in the clear at the start of HS1
/// and HS2.
fn ephemeral_of(pkt: &[u8]) -> Option<[u8; KEY_LEN]> {
    pkt.get(1..1 + KEY_LEN)?.try_into().ok()
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("network: {0}")]
    Io(#[from] io::Error),
    #[error("timed out waiting for the other side")]
    Timeout,
    #[error("crypto: {0}")]
    Noise(#[from] snow::Error),
    #[error("message too large")]
    TooLarge,
    /// The other side answered only in the previous protocol version.
    #[error("their Sending is an older version that can't talk to this one; they need to update")]
    PeerTooOld,
}

/// How packets reach the peer.
#[derive(Clone, Debug)]
pub enum Route {
    /// Straight to this address (LAN, or after hole punching).
    Direct(SocketAddr),
    /// Through a relay. The relay only sees ciphertext and a room tag.
    Relay { relay: SocketAddr, room: [u8; 32] },
}

impl Route {
    fn target(&self) -> SocketAddr {
        match self {
            Route::Direct(a) => *a,
            Route::Relay { relay, .. } => *relay,
        }
    }
    /// JOIN twice: plain (older relays only understand that) and tagged, so a
    /// newer relay's SEEN answer can be told apart from a forged one.
    fn send_join_tagged(
        &self,
        sock: &UdpSocket,
        tag: &[u8; SEEN_TAG_LEN],
        cookie: Option<&[u8; COOKIE_LEN]>,
    ) -> io::Result<()> {
        if let Route::Relay { relay, room } = self {
            send_joins(sock, *relay, room, tag, cookie);
        }
        Ok(())
    }
    /// Frame a packet for this route (relayed packets carry their room).
    fn frame(&self, pkt: &[u8]) -> Vec<u8> {
        match self {
            Route::Direct(_) => pkt.to_vec(),
            Route::Relay { room, .. } => crate::relay::wrap(room, pkt),
        }
    }
}

/// Register in `room` on `relay`: a cookie JOIN (tagged, echoing `cookie`
/// once the relay has given one; a `--strict` relay only enrols those), and
/// until then a plain one too, for relays from before tags and cookies.
fn send_joins(
    sock: &UdpSocket,
    relay: SocketAddr,
    room: &[u8; 32],
    tag: &[u8; SEEN_TAG_LEN],
    cookie: Option<&[u8; COOKIE_LEN]>,
) {
    if cookie.is_none() {
        let _ = sock.send_to(&crate::relay::join_packet(room), relay);
    }
    let _ = sock.send_to(&crate::relay::join_packet_cookie(room, tag, cookie), relay);
}

/// A SEEN answering one of our JOINs (tagged with `tag`) that carries a
/// cookie: the cookie.
fn cookie_for(pkt: &[u8], tag: &[u8; SEEN_TAG_LEN]) -> Option<[u8; COOKIE_LEN]> {
    match crate::relay::parse_seen_full(pkt)? {
        (_, Some(t), Some(c)) if t == *tag => Some(c),
        _ => None,
    }
}

/// Relay rooms to wait in while listening (one per friend or join code).
#[derive(Clone, Debug)]
pub struct RelayRooms {
    pub relay: SocketAddr,
    pub rooms: Vec<[u8; 32]>,
}

/// Hole-punching bookkeeping for a relayed connection.
struct Punch {
    last_join: Option<Instant>,
    last_announce: Option<Instant>,
    announced: u32,
    /// The address we last told the peer about.
    announced_addr: Option<SocketAddr>,
    last_probe: Option<Instant>,
    fast_until: Instant,
}

/// Our own public address, as the relay reported it.
#[derive(Default)]
struct Seen {
    /// From a SEEN that echoed our JOIN tag: really the relay's answer.
    proven: Option<SocketAddr>,
    /// From an untagged SEEN (an older relay, or a forger).
    unproven: Option<SocketAddr>,
}

/// How long to wait for a relay to prove its SEEN answers before assuming
/// it is an older relay that never tags them.
const OLD_RELAY_GRACE: Duration = Duration::from_secs(3);

/// How often a waiting listener re-registers in its relay rooms.
const RELAY_REJOIN: Duration = Duration::from_secs(5);

/// How long the direct path may stay silent before we fall back to the relay.
const DIRECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Things that arrive on an established connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Audio {
        seq: u32,
        data: Vec<u8>,
    },
    Text(String),
    /// The peer's character card (opaque to this crate; the app parses it).
    Card(String),
    Keepalive,
    Bye,
    File(FileMsg),
    /// Group call: the host forwarding someone else's voice.
    GroupAudio {
        speaker: u8,
        seq: u32,
        data: Vec<u8>,
    },
    /// Group call: who is on the line (host's numbering, host is 0), and
    /// which of them is you (hosts from before this field leave it `None`).
    Roster {
        list: Vec<(u8, String)>,
        you: Option<u8>,
    },
    /// Group call: a message someone else wrote, forwarded by the host.
    GroupText {
        speaker: u8,
        text: String,
    },
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn builder<'a>(
    params: &'a snow::params::NoiseParams,
    prologue: &'a [u8],
    me: &'a Identity,
) -> Result<snow::Builder<'a>, snow::Error> {
    snow::Builder::new(params.clone())
        .prologue(prologue)?
        .local_private_key(me.private_bytes())
}

fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// Errors a UDP socket reports when an ICMP error comes back, or when the
/// network changes under it (Wi-Fi roaming, sleep and wake, an interface
/// going away, a full send queue). UDP is lossy anyway: these pass, and a
/// call's idle timer decides whether the other side is really gone, which
/// leads to the automatic reconnect rather than an error.
pub(crate) fn is_transient(e: &io::Error) -> bool {
    const ENOBUFS: i32 = if cfg!(target_os = "linux") { 105 } else { 55 };
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkDown
            | io::ErrorKind::AddrNotAvailable
            | io::ErrorKind::Interrupted
    ) || e.raw_os_error() == Some(ENOBUFS)
}

/// After a transient receive error: a dead network makes `recv_from` fail
/// immediately, again and again, so wait a moment instead of spinning.
fn pause_after(e: &io::Error) {
    if !matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
    ) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An established, authenticated, encrypted call leg.
pub struct Connection {
    socket: Arc<UdpSocket>,
    peer_addr: Mutex<SocketAddr>,
    route: Route,
    transport: snow::StatelessTransportState,
    send_nonce: AtomicU64,
    replay: Mutex<ReplayWindow>,
    last_rx: Mutex<Instant>,
    /// Callee only: (HS1 without its MACs, raw HS2), to answer a
    /// retransmitted HS1.
    hs_cache: Option<(Vec<u8>, Vec<u8>)>,
    pub local: PublicId,
    pub remote: PublicId,
    /// Callee only: the join code the caller presented, if they were let in
    /// by one instead of by the party list.
    pub joined_with: Option<JoinToken>,
    audio_seq: AtomicU64,
    /// Relayed calls: a direct path that hole punching found, if any.
    direct: Mutex<Option<SocketAddr>>,
    last_direct_rx: Mutex<Option<Instant>>,
    /// Our own public address, as the relay saw it.
    seen: Mutex<Seen>,
    /// Random tag on our JOINs, echoed by the relay in SEEN.
    join_tag: [u8; SEEN_TAG_LEN],
    /// The relay's latest cookie for us, echoed in our JOINs.
    cookie: Mutex<Option<[u8; COOKIE_LEN]>>,
    /// When this connection was set up.
    born: Instant,
    /// The socket is IPv6 (dual-stack), so IPv4 peers need v4-mapped addresses.
    socket_v6: bool,
    /// Where the peer says it can be reached directly (sent encrypted).
    candidates: Mutex<Vec<SocketAddr>>,
    punch: Mutex<Punch>,
}

impl Connection {
    /// Place a call: run the handshake as initiator toward `remote`.
    pub fn connect(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        route: Route,
        timeout: Duration,
    ) -> Result<Connection, SessionError> {
        Self::connect_with(socket, me, remote, route, timeout, None)
    }

    /// Like [`Connection::connect`], optionally presenting a one-time join
    /// code. The code travels inside Noise message 1, encrypted to the
    /// callee's static key, so only the callee can read it.
    pub fn connect_with(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        route: Route,
        timeout: Duration,
        token: Option<JoinToken>,
    ) -> Result<Connection, SessionError> {
        match route {
            Route::Direct(a) => {
                Self::connect_inner(socket, me, remote, vec![a], None, timeout, token, None)
            }
            r @ Route::Relay { .. } => Self::connect_inner(
                socket,
                me,
                remote,
                Vec::new(),
                Some(r),
                timeout,
                token,
                None,
            ),
        }
    }

    /// Try every direct address *and* (optionally) a relay at once; the
    /// first path to answer wins. A relayed call then tries to punch through
    /// to a direct path on its own (see [`Connection::tick`]).
    pub fn connect_paths(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        targets: Vec<SocketAddr>,
        relay: Option<Route>,
        timeout: Duration,
        token: Option<JoinToken>,
    ) -> Result<Connection, SessionError> {
        Self::connect_inner(socket, me, remote, targets, relay, timeout, token, None)
    }

    /// Like [`Connection::connect_paths`], but gives up with `Timeout` soon
    /// after `cancel` becomes true (within one socket poll interval), so a UI
    /// can stop calling without leaving a handshake running that might
    /// still connect (and leave the other side with a call nobody is on).
    #[allow(clippy::too_many_arguments)]
    pub fn connect_paths_cancellable(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        targets: Vec<SocketAddr>,
        relay: Option<Route>,
        timeout: Duration,
        token: Option<JoinToken>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        Self::connect_inner(
            socket,
            me,
            remote,
            targets,
            relay,
            timeout,
            token,
            Some(cancel),
        )
    }

    /// Call someone who may be reachable at any of several addresses (home
    /// network, Tailscale, public). Handshake message 1 goes to all of them;
    /// the first authenticated reply wins and becomes the route.
    pub fn connect_any(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        targets: Vec<SocketAddr>,
        timeout: Duration,
        token: Option<JoinToken>,
    ) -> Result<Connection, SessionError> {
        Self::connect_inner(socket, me, remote, targets, None, timeout, token, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn connect_inner(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        targets: Vec<SocketAddr>,
        route: Option<Route>,
        timeout: Duration,
        token: Option<JoinToken>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Connection, SessionError> {
        let params: snow::params::NoiseParams = crate::NOISE_PARAMS.parse().expect("params");
        let prologue = crate::prologue();
        let mut hs = builder(&params, &prologue, me)?
            .remote_public_key(&remote.0)?
            .build_initiator()?;
        let mut body = vec![0u8; MAX_PACKET];
        body[0] = packet::HS1;
        let mut hello = now_secs().to_be_bytes().to_vec();
        if let Some(t) = token {
            hello.extend_from_slice(&t);
        }
        let n = hs.write_message(&hello, &mut body[1..])?;
        body.truncate(1 + n);
        let seal = |cookie: Option<&[u8; HS_COOKIE_LEN]>| {
            let mut m = body.clone();
            handshake::seal_hs1(&mut m, &remote, cookie);
            m
        };
        let mut msg = seal(None);
        let mac1 = handshake::hs1_mac1(&msg).expect("sealed");
        // A version-1 handshake too, once a second: only an older listener
        // answers it, and then we can say so instead of timing out.
        let (mut probe_hs, probe) = v1_probe(&params, me, &remote, token)?;
        let mut next_probe = Instant::now();

        socket.set_read_timeout(Some(POLL))?;
        let deadline = Instant::now() + timeout;
        let mut next_send = Instant::now();
        let mut buf = vec![0u8; MAX_PACKET + 64];
        let mut tag = [0u8; SEEN_TAG_LEN];
        crate::stun::getrandom(&mut tag);
        let mut cookie: Option<[u8; COOKIE_LEN]> = None;
        loop {
            let now = Instant::now();
            if now >= deadline || cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(SessionError::Timeout);
            }
            let probing = now >= next_probe;
            if now >= next_send || probing {
                let mut out: Vec<&[u8]> = Vec::new();
                if now >= next_send {
                    out.push(&msg);
                    next_send = now + HS_RETRY;
                }
                if probing {
                    out.push(&probe);
                    next_probe = now + PROBE_EVERY;
                }
                if let Some(r) = &route {
                    let _ = r.send_join_tagged(&socket, &tag, cookie.as_ref());
                    for m in &out {
                        let _ = socket.send_to(&r.frame(m), r.target());
                    }
                }
                for t in &targets {
                    // One unreachable address (wrong network family, no route)
                    // must not stop the others.
                    for m in &out {
                        let _ = socket.send_to(m, t);
                    }
                }
            }
            let (len, from) = match socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e) if is_timeout(&e) => continue,
                // ICMP port unreachable surfaces as ConnectionRefused/Reset on some OSes.
                Err(e) if is_transient(&e) => {
                    pause_after(&e);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            // Which path did this come in on?
            let via_relay = match &route {
                Some(Route::Relay { relay, room }) if from == *relay => {
                    if let Some(c) = cookie_for(&buf[..len], &tag) {
                        // A strict relay forwards for us once we echo it:
                        // register and resend right away.
                        if cookie != Some(c) {
                            cookie = Some(c);
                            next_send = Instant::now();
                        }
                        continue;
                    }
                    match crate::relay::unwrap(&buf[..len]) {
                        Some((r, inner)) if r == *room => Some(inner.to_vec()),
                        _ => continue, // SEEN, or another room
                    }
                }
                _ => None,
            };
            let pkt: &[u8] = match &via_relay {
                Some(inner) => inner,
                None if targets.contains(&from) => &buf[..len],
                None => continue,
            };
            match pkt.first() {
                // A flooded listener wants proof that we're really at this
                // address: answer with its cookie in mac2, right away.
                Some(&packet::COOKIE) => {
                    if let Some(c) = handshake::open_cookie_reply(pkt, &remote, &mac1) {
                        msg = seal(Some(&c));
                        next_send = Instant::now();
                    }
                    continue;
                }
                // An older listener answered the probe (and could prove it
                // holds their key): tell the user why this can't work.
                Some(&packet::HS2) if pkt.len() == handshake::HS2_V1_LEN => {
                    let mut payload = [0u8; 64];
                    if probe_hs.read_message(&pkt[1..], &mut payload).is_err() {
                        continue;
                    }
                    // Their screen can say "update" too: confirm the old
                    // session and send the note. Not when joining with a
                    // code, though: confirming would spend it.
                    if token.is_none() {
                        if let Ok(transport) = probe_hs.into_stateless_transport_mode() {
                            let route = match (via_relay.is_some(), route) {
                                (true, Some(r)) => r,
                                _ => Route::Direct(from),
                            };
                            let c = Connection::new(
                                socket.clone(),
                                from,
                                route,
                                transport,
                                None,
                                me.public,
                                remote,
                            );
                            let _ = c.send_inner(&[inner::KEEPALIVE]);
                            tell_to_update(c);
                        }
                    }
                    return Err(SessionError::PeerTooOld);
                }
                Some(&packet::HS2) if handshake::hs2_mac1_ok(pkt, &me.public) => {}
                _ => continue,
            }
            // A small-order ephemeral would take the ephemeral DHs out of the
            // key schedule (no forward secrecy); only a broken peer sends one.
            if ephemeral_of(pkt).is_none_or(|e| is_weak_key(&e)) {
                continue;
            }
            let mut payload = [0u8; 64];
            if hs
                .read_message(&handshake::hs2_body(pkt)[1..], &mut payload)
                .is_err()
            {
                continue; // forged or corrupted; keep waiting
            }
            let transport = hs.into_stateless_transport_mode()?;
            let route = match (via_relay.is_some(), route) {
                (true, Some(r)) => r,
                _ => Route::Direct(from),
            };
            let conn = Connection::new(socket, from, route, transport, None, me.public, remote);
            // Prove liveness immediately so the callee can confirm the call.
            conn.send_inner(&[inner::KEEPALIVE])?;
            return Ok(conn);
        }
    }

    /// Wait for a call from anyone on `allow`. Unknown callers get no reply
    /// at all. `punch`: addresses to send hole-punching filler to while
    /// waiting (the caller's public address, learned out of band).
    pub fn accept(
        socket: Arc<UdpSocket>,
        me: &Identity,
        allow: &[PublicId],
        route: Option<Route>,
        punch: &[SocketAddr],
        timeout: Option<Duration>,
    ) -> Result<Connection, SessionError> {
        let never = AtomicBool::new(false);
        Self::accept_cancellable(socket, me, allow, route, punch, timeout, &never)
    }

    /// Like [`Connection::accept`], but gives up with `Timeout` soon after
    /// `cancel` becomes true (within one socket poll interval), so a UI can
    /// stop waiting without abandoning a thread that holds the port.
    pub fn accept_cancellable(
        socket: Arc<UdpSocket>,
        me: &Identity,
        allow: &[PublicId],
        route: Option<Route>,
        punch: &[SocketAddr],
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        Self::accept_with(socket, me, allow, &[], route, punch, timeout, cancel)
    }

    /// Like [`Connection::accept_cancellable`], and also lets in a caller who
    /// is not on `allow` if they present one of the join codes whose
    /// digests ([`join_digest`]) are in `tokens`. The caller learns nothing
    /// unless their code matches: wrong or
    /// missing codes get the same silence as any stranger. Check
    /// `joined_with` on the result to see which code was used.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_with(
        socket: Arc<UdpSocket>,
        me: &Identity,
        allow: &[PublicId],
        tokens: &[JoinDigest],
        route: Option<Route>,
        punch: &[SocketAddr],
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        let relay = match route {
            Some(Route::Relay { relay, room }) => Some(RelayRooms {
                relay,
                rooms: vec![room],
            }),
            _ => None,
        };
        Self::accept_multi(socket, me, allow, tokens, relay, punch, timeout, cancel)
    }

    /// Wait for a call directly *and* through a relay at once, in every
    /// room listed (one per friend, plus one per unused join code), all on
    /// one socket. The relay tags packets with their room so replies go to
    /// the right person.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_multi(
        socket: Arc<UdpSocket>,
        me: &Identity,
        allow: &[PublicId],
        tokens: &[JoinDigest],
        relay: Option<RelayRooms>,
        punch: &[SocketAddr],
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        Self::accept_core(
            socket,
            None,
            me,
            &|k| allow.contains(k),
            tokens,
            relay,
            punch,
            timeout,
            cancel,
        )
    }

    /// Like [`Connection::accept_multi`], but reads datagrams from a [`Hub`]'s
    /// handshake queue instead of the socket, so new people can join while
    /// the socket is already carrying a call.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_queued(
        socket: Arc<UdpSocket>,
        inbox: &Handshakes,
        me: &Identity,
        allow: &[PublicId],
        tokens: &[JoinDigest],
        relay: Option<RelayRooms>,
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        Self::accept_queued_by(
            socket,
            inbox,
            me,
            &|k| allow.contains(k),
            tokens,
            relay,
            timeout,
            cancel,
        )
    }

    /// Like [`Connection::accept_queued`], deciding who may join with
    /// `allow`, which is asked only about callers whose handshake has already
    /// authenticated (so it may do a little work, like reading the party
    /// list, without strangers being able to make it run).
    #[allow(clippy::too_many_arguments)]
    pub fn accept_queued_by(
        socket: Arc<UdpSocket>,
        inbox: &Handshakes,
        me: &Identity,
        allow: &dyn Fn(&PublicId) -> bool,
        tokens: &[JoinDigest],
        relay: Option<RelayRooms>,
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        Self::accept_core(
            socket,
            Some(inbox),
            me,
            allow,
            tokens,
            relay,
            &[],
            timeout,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn accept_core(
        socket: Arc<UdpSocket>,
        inbox: Option<&Handshakes>,
        me: &Identity,
        allow: &dyn Fn(&PublicId) -> bool,
        tokens: &[JoinDigest],
        relay: Option<RelayRooms>,
        punch: &[SocketAddr],
        timeout: Option<Duration>,
        cancel: &AtomicBool,
    ) -> Result<Connection, SessionError> {
        let params: snow::params::NoiseParams = crate::NOISE_PARAMS.parse().expect("params");
        let prologue = crate::prologue();
        socket.set_read_timeout(Some(POLL))?;
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut buf = vec![0u8; MAX_PACKET + 64];
        let mut next_tick = Instant::now();
        let mut next_join = Instant::now();
        let started = Instant::now();
        let mut tag = [0u8; SEEN_TAG_LEN];
        crate::stun::getrandom(&mut tag);
        let mut cookie: Option<[u8; COOKIE_LEN]> = None;
        // Handshakes we answered that have not yet been confirmed by an
        // authenticated transport packet, oldest first. Several at once, so a
        // stray HS1 (say, a replay we had never seen) can't push out the
        // caller who is really there.
        let mut pending: VecDeque<(Connection, Instant)> = VecDeque::new();
        let mut busy = Busy::new();
        let mut last_v1: Option<Instant> = None;
        // Version-1 sessions answered only to tell an older Sending to update.
        let mut courtesy: VecDeque<(Connection, Instant)> = VecDeque::new();
        let mut courtesy_told: std::collections::HashMap<PublicId, Instant> =
            std::collections::HashMap::new();
        loop {
            let now = Instant::now();
            if deadline.is_some_and(|d| now >= d) || cancel.load(Ordering::Relaxed) {
                return Err(SessionError::Timeout);
            }
            if now >= next_tick {
                // Stay registered in every room (the relay forgets members
                // after 30 s; this also keeps our NAT mapping to it open).
                if let Some(r) = &relay {
                    if now >= next_join {
                        for room in &r.rooms {
                            send_joins(&socket, r.relay, room, &tag, cookie.as_ref());
                        }
                        // Quickly at first, in case a JOIN is lost.
                        next_join = now
                            + if now.duration_since(started) < RELAY_REJOIN {
                                Duration::from_secs(1)
                            } else {
                                RELAY_REJOIN
                            };
                    }
                }
                for p in punch {
                    let mut filler = [0u8; 17];
                    filler[0] = packet::PUNCH;
                    crate::stun::getrandom(&mut filler[1..]);
                    let _ = socket.send_to(&filler, p);
                }
                next_tick = now + Duration::from_millis(500);
            }
            // Never confirmed: a caller that gave up, or a replayed HS1.
            pending.retain(|(_, t)| now.duration_since(*t) < PENDING_TTL);
            courtesy.retain(|(_, t)| now.duration_since(*t) < PENDING_TTL);
            if courtesy_told.len() > 1024 {
                courtesy_told.clear();
            }
            let (len, from) = match inbox {
                Some(q) => match q.recv_timeout(POLL) {
                    Ok((d, f)) => {
                        let n = d.len().min(buf.len());
                        buf[..n].copy_from_slice(&d[..n]);
                        (n, f)
                    }
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return Err(SessionError::Timeout),
                },
                None => match socket.recv_from(&mut buf) {
                    Ok(v) => v,
                    Err(e) if is_timeout(&e) => continue,
                    Err(e) if is_transient(&e) => {
                        pause_after(&e);
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                },
            };
            // Relayed packets arrive tagged with their room; unwrap them.
            let mut via: Option<[u8; 32]> = None;
            let mut pkt: &[u8] = &buf[..len];
            if let Some(r) = &relay {
                if from == r.relay {
                    if let Some(c) = cookie_for(pkt, &tag) {
                        // Re-register everywhere with it now (a strict relay
                        // only enrols us once we echo it).
                        if cookie != Some(c) {
                            cookie = Some(c);
                            next_join = Instant::now();
                            next_tick = Instant::now();
                        }
                        continue;
                    }
                    match crate::relay::unwrap(pkt) {
                        Some((room, inner)) if r.rooms.contains(&room) => {
                            via = Some(room);
                            pkt = inner;
                        }
                        _ => continue, // SEEN replies, unknown rooms
                    }
                }
            }
            let route_for = |via: Option<[u8; 32]>| match (via, &relay) {
                (Some(room), Some(r)) => Route::Relay {
                    relay: r.relay,
                    room,
                },
                _ => Route::Direct(from),
            };
            match pkt.first() {
                Some(&packet::HS1) => {
                    // A version-1 client (an older Sending): never answered,
                    // but now and then read, so our user can be told which
                    // friend needs to update.
                    if handshake::is_hs1_v1_len(pkt.len()) {
                        // Retransmitted because our answer was lost: the
                        // same answer again, at once.
                        if courtesy
                            .iter()
                            .any(|(c, _)| c.handle_duplicate_v1(pkt, from, &route_for(via)))
                        {
                            continue;
                        }
                        if !busy.busy(now)
                            && last_v1
                                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1))
                        {
                            last_v1 = Some(now);
                            if let Some((caller, mut hs)) =
                                notice_old_caller(pkt, me, allow, tokens)
                            {
                                // Answer as their version would, once in a
                                // while, so their screen can say "update".
                                let fresh = courtesy_told.get(&caller).is_none_or(|t| {
                                    now.duration_since(*t) >= Duration::from_secs(30)
                                });
                                let mut out = vec![0u8; MAX_PACKET];
                                out[0] = packet::HS2;
                                if let (true, Ok(n)) = (fresh, hs.write_message(&[], &mut out[1..]))
                                {
                                    out.truncate(1 + n);
                                    let r = route_for(via);
                                    let _ = socket.send_to(&r.frame(&out), from);
                                    if let Ok(transport) = hs.into_stateless_transport_mode() {
                                        courtesy_told.insert(caller, now);
                                        if courtesy.len() >= 4 {
                                            courtesy.pop_front();
                                        }
                                        let c = Connection::new(
                                            socket.clone(),
                                            from,
                                            r,
                                            transport,
                                            Some((pkt.to_vec(), out.clone())),
                                            me.public,
                                            caller,
                                        );
                                        courtesy.push_back((c, now));
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    // Not made for our key (a scanner, a stranger, garbage):
                    // dropped after one keyed hash, with no DH work.
                    if !handshake::is_hs1_len(pkt.len()) || !handshake::hs1_mac1_ok(pkt, &me.public)
                    {
                        continue;
                    }
                    // A retransmission of one we answered: same reply again.
                    if pending
                        .iter()
                        .any(|(c, _)| c.handle_duplicate_hs1(pkt, from, &route_for(via)))
                    {
                        continue;
                    }
                    // Cheap checks before any Diffie-Hellman work.
                    let Some(ephemeral) = ephemeral_of(pkt) else {
                        continue;
                    };
                    if is_weak_key(&ephemeral) || hs1_seen_before(&ephemeral) {
                        continue; // degenerate, or a replay of one we answered
                    }
                    // Flooded: first make the sender prove its address is real
                    // (a cookie only it can echo), and then pace each source.
                    if busy.busy(now) {
                        if !busy.mac2_ok(pkt, from, via) {
                            let mac1 = handshake::hs1_mac1(pkt).expect("checked");
                            let cookie = Busy::cookie(&busy.secret, from, via);
                            let reply = handshake::cookie_reply(&me.public, &cookie, &mac1);
                            let _ = socket.send_to(&route_for(via).frame(&reply), from);
                            continue;
                        }
                        if !busy.source_ok(from, now) {
                            continue;
                        }
                    }
                    busy.note(now);
                    count_handshake_work();
                    let mut hs = builder(&params, &prologue, me)?.build_responder()?;
                    let mut payload = [0u8; 64];
                    let Ok(pn) = hs.read_message(&handshake::hs1_body(pkt)[1..], &mut payload)
                    else {
                        continue;
                    };
                    let Some(rs) = hs.get_remote_static() else {
                        continue;
                    };
                    let mut key = [0u8; KEY_LEN];
                    key.copy_from_slice(rs);
                    if is_weak_key(&key) {
                        continue;
                    }
                    let caller = PublicId(key);
                    let joined_with = if pn == 8 + JOIN_TOKEN_LEN {
                        let mut t = [0u8; JOIN_TOKEN_LEN];
                        t.copy_from_slice(&payload[8..8 + JOIN_TOKEN_LEN]);
                        // Only digests are kept; compare in constant time.
                        let d = join_digest(&t);
                        tokens.iter().any(|k| ct_eq(k, &d)).then_some(t)
                    } else if pn == 8 {
                        None
                    } else {
                        continue;
                    };
                    if joined_with.is_none() && !allow(&caller) {
                        continue; // silence for strangers
                    }
                    let ts = u64::from_be_bytes(payload[..8].try_into().unwrap());
                    if now_secs().abs_diff(ts) > MAX_CLOCK_SKEW_SECS {
                        // Still silence for them, but tell our own user: a
                        // friend whose clock is off can't call, and nothing
                        // else would ever say why.
                        *CLOCK_NOTICE.lock().unwrap() =
                            Some((caller, ts as i64 - now_secs() as i64, Instant::now()));
                        continue;
                    }
                    remember_hs1(ephemeral);
                    let mut out = vec![0u8; MAX_PACKET];
                    out[0] = packet::HS2;
                    let n = hs.write_message(&[], &mut out[1..])?;
                    out.truncate(1 + n);
                    handshake::seal_hs2(&mut out, &caller);
                    let r = route_for(via);
                    let _ = socket.send_to(&r.frame(&out), from);
                    let transport = hs.into_stateless_transport_mode()?;
                    let mut c = Connection::new(
                        socket.clone(),
                        from,
                        r,
                        transport,
                        Some((handshake::hs1_body(pkt).to_vec(), out)),
                        me.public,
                        caller,
                    );
                    c.joined_with = joined_with;
                    if pending.len() >= MAX_PENDING {
                        pending.pop_front();
                    }
                    pending.push_back((c, now));
                }
                Some(&packet::DATA) => {
                    // Authenticated DATA proves the caller, whichever path it
                    // took (a caller trying several paths may get through on
                    // more than one); that path becomes the route.
                    if let Some(i) = pending.iter().position(|(c, _)| c.open(pkt).is_some()) {
                        let (mut c, _) = pending.remove(i).unwrap();
                        c.route = route_for(via);
                        *c.peer_addr.lock().unwrap() = from;
                        return Ok(c);
                    }
                    // An older Sending confirmed the session we answered only
                    // to tell it to update: do that (never a real call).
                    if let Some(i) = courtesy.iter().position(|(c, _)| c.open(pkt).is_some()) {
                        let (mut c, _) = courtesy.remove(i).unwrap();
                        c.route = route_for(via);
                        *c.peer_addr.lock().unwrap() = from;
                        tell_to_update(c);
                    }
                }
                _ => {}
            }
        }
    }

    fn new(
        socket: Arc<UdpSocket>,
        peer: SocketAddr,
        route: Route,
        transport: snow::StatelessTransportState,
        hs_cache: Option<(Vec<u8>, Vec<u8>)>,
        local: PublicId,
        remote: PublicId,
    ) -> Self {
        let mut join_tag = [0u8; SEEN_TAG_LEN];
        crate::stun::getrandom(&mut join_tag);
        let socket_v6 = matches!(socket.local_addr(), Ok(SocketAddr::V6(_)));
        Connection {
            socket,
            peer_addr: Mutex::new(peer),
            route,
            transport,
            send_nonce: AtomicU64::new(0),
            replay: Mutex::new(ReplayWindow::new()),
            last_rx: Mutex::new(Instant::now()),
            hs_cache,
            local,
            remote,
            joined_with: None,
            audio_seq: AtomicU64::new(0),
            direct: Mutex::new(None),
            last_direct_rx: Mutex::new(None),
            seen: Mutex::new(Seen::default()),
            join_tag,
            cookie: Mutex::new(None),
            born: Instant::now(),
            socket_v6,
            candidates: Mutex::new(Vec::new()),
            punch: Mutex::new(Punch {
                last_join: None,
                last_announce: None,
                announced: 0,
                announced_addr: None,
                last_probe: None,
                fast_until: Instant::now(),
            }),
        }
    }

    /// Answer a retransmitted HS1 (on whichever path it came in).
    fn handle_duplicate_hs1(&self, pkt: &[u8], from: SocketAddr, path: &Route) -> bool {
        if let Some((hs1, hs2)) = &self.hs_cache {
            if handshake::is_hs1_len(pkt.len()) && hs1.as_slice() == handshake::hs1_body(pkt) {
                let _ = self.socket.send_to(&path.frame(hs2), from);
                return true;
            }
        }
        false
    }

    /// Answer a retransmitted version-1 HS1 (an older client whose answer
    /// was lost) with the same answer.
    fn handle_duplicate_v1(&self, pkt: &[u8], from: SocketAddr, path: &Route) -> bool {
        match &self.hs_cache {
            Some((hs1, hs2)) if hs1.as_slice() == pkt => {
                let _ = self.socket.send_to(&path.frame(hs2), from);
                true
            }
            _ => false,
        }
    }

    /// Decrypt + replay-check a DATA packet. Returns the plaintext.
    fn open(&self, pkt: &[u8]) -> Option<Vec<u8>> {
        if pkt.len() < 1 + NONCE_LEN + TAG_LEN || pkt[0] != packet::DATA {
            return None;
        }
        let nonce = u64::from_be_bytes(pkt[1..1 + NONCE_LEN].try_into().ok()?);
        if !self.replay.lock().unwrap().check(nonce) {
            return None;
        }
        let mut out = vec![0u8; pkt.len()];
        let n = self
            .transport
            .read_message(nonce, &pkt[1 + NONCE_LEN..], &mut out)
            .ok()?;
        if !self.replay.lock().unwrap().accept(nonce) {
            return None;
        }
        out.truncate(n);
        *self.last_rx.lock().unwrap() = Instant::now();
        Some(out)
    }

    /// Encrypt one inner message into a DATA packet.
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SessionError> {
        // Room for the relay's 33-byte tag, too.
        if plaintext.len() + 1 + NONCE_LEN + TAG_LEN + 33 > MAX_PACKET {
            return Err(SessionError::TooLarge);
        }
        let nonce = self.send_nonce.fetch_add(1, Ordering::Relaxed);
        let mut out = vec![0u8; 1 + NONCE_LEN + plaintext.len() + TAG_LEN];
        out[0] = packet::DATA;
        out[1..1 + NONCE_LEN].copy_from_slice(&nonce.to_be_bytes());
        let n = self
            .transport
            .write_message(nonce, plaintext, &mut out[1 + NONCE_LEN..])?;
        out.truncate(1 + NONCE_LEN + n);
        Ok(out)
    }

    fn send_inner(&self, plaintext: &[u8]) -> Result<(), SessionError> {
        let out = self.seal(plaintext)?;
        let direct = *self.direct.lock().unwrap();
        let (bytes, to) = match (direct, &self.route) {
            // Hole punching worked: skip the relay.
            (Some(d), _) => (out, d),
            (None, Route::Relay { relay, .. }) => (self.route.frame(&out), *relay),
            (None, Route::Direct(_)) => (out, *self.peer_addr.lock().unwrap()),
        };
        match self.socket.send_to(&bytes, to) {
            Ok(_) => Ok(()),
            // Transient (peer not up yet / ICMP) — UDP is lossy anyway.
            Err(e) if is_transient(&e) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Send one encoded audio frame. Sequence numbers are assigned here.
    pub fn send_audio(&self, frame: &[u8]) -> Result<(), SessionError> {
        let seq = self.audio_seq.fetch_add(1, Ordering::Relaxed) as u32;
        let mut p = Vec::with_capacity(5 + frame.len());
        p.push(inner::AUDIO);
        p.extend_from_slice(&seq.to_be_bytes());
        p.extend_from_slice(frame);
        self.send_inner(&p)
    }

    /// Send a short text message, padded so its length leaks little.
    pub fn send_text(&self, text: &str) -> Result<(), SessionError> {
        let b = text.as_bytes();
        if b.len() > packet::MAX_TEXT {
            return Err(SessionError::TooLarge);
        }
        let body = 3 + b.len();
        let padded = body.div_ceil(128) * 128;
        let mut p = vec![0u8; padded];
        p[0] = inner::TEXT;
        p[1..3].copy_from_slice(&(b.len() as u16).to_be_bytes());
        p[3..3 + b.len()].copy_from_slice(b);
        self.send_inner(&p)
    }

    /// Send the character card. Always padded to one 256-byte bucket, so
    /// every card looks the same size on the wire.
    pub fn send_card(&self, card: &str) -> Result<(), SessionError> {
        let b = card.as_bytes();
        if b.len() > packet::MAX_CARD {
            return Err(SessionError::TooLarge);
        }
        let mut p = vec![0u8; 256];
        p[0] = inner::CARD;
        p[1..3].copy_from_slice(&(b.len() as u16).to_be_bytes());
        p[3..3 + b.len()].copy_from_slice(b);
        self.send_inner(&p)
    }

    /// Send a file-transfer message (offer, chunk, ack, ...).
    pub fn send_file(&self, msg: &FileMsg) -> Result<(), SessionError> {
        self.send_inner(&msg.encode())
    }

    /// Group host: forward participant `speaker`'s Opus frame as-is.
    pub fn send_group_audio(
        &self,
        speaker: u8,
        seq: u32,
        frame: &[u8],
    ) -> Result<(), SessionError> {
        let mut p = Vec::with_capacity(6 + frame.len());
        p.push(inner::GROUP_AUDIO);
        p.push(speaker);
        p.extend_from_slice(&seq.to_be_bytes());
        p.extend_from_slice(frame);
        self.send_inner(&p)
    }

    /// Group host: the list of people on the line, padded to 512 bytes.
    /// Group host: the list of people on the line, padded to 512 bytes.
    /// `you` (the recipient's own number) follows the entries as
    /// `[0xFF][id]`; older guests stop reading after the entries.
    pub fn send_roster(
        &self,
        roster: &[(u8, String)],
        you: Option<u8>,
    ) -> Result<(), SessionError> {
        let mut p = vec![inner::ROSTER, 0];
        for (id, name) in roster.iter().take(16) {
            let n: String = name.chars().take(24).collect();
            let b = n.as_bytes();
            if p.len() + 2 + b.len() > 510 {
                break;
            }
            p.push(*id);
            p.push(b.len() as u8);
            p.extend_from_slice(b);
            p[1] += 1;
        }
        if let Some(you) = you {
            p.extend_from_slice(&[0xFF, you]);
        }
        p.resize(512, 0);
        self.send_inner(&p)
    }

    /// Group host: forward a message `speaker` wrote, padded like TEXT.
    pub fn send_group_text(&self, speaker: u8, text: &str) -> Result<(), SessionError> {
        let b = text.as_bytes();
        if b.len() > packet::MAX_TEXT {
            return Err(SessionError::TooLarge);
        }
        let body = 4 + b.len();
        let mut p = vec![0u8; body.div_ceil(128) * 128];
        p[0] = inner::GROUP_TEXT;
        p[1] = speaker;
        p[2..4].copy_from_slice(&(b.len() as u16).to_be_bytes());
        p[4..4 + b.len()].copy_from_slice(b);
        self.send_inner(&p)
    }

    pub fn send_keepalive(&self) -> Result<(), SessionError> {
        self.send_inner(&[inner::KEEPALIVE])
    }

    pub fn send_bye(&self) -> Result<(), SessionError> {
        // Send a few times; it's just a courtesy over lossy UDP.
        for _ in 0..3 {
            self.send_inner(&[inner::BYE])?;
        }
        Ok(())
    }

    /// Receive the next event, waiting at most one poll interval. Returns
    /// `Ok(None)` on timeout or for packets that are not ours / not valid.
    pub fn recv(&self) -> Result<Option<Event>, SessionError> {
        let mut buf = vec![0u8; MAX_PACKET + 64];
        let (len, from) = match self.socket.recv_from(&mut buf) {
            Ok(v) => v,
            Err(e) if is_timeout(&e) => return Ok(None),
            Err(e) if is_transient(&e) => {
                pause_after(&e);
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        Ok(self.process(&buf[..len], from))
    }

    /// Does this datagram belong to this connection by its path (peer
    /// address, relay room, or punched address)? Used by [`Hub`] to route
    /// datagrams when several calls share one socket.
    pub fn owns(&self, datagram: &[u8], from: SocketAddr) -> bool {
        if *self.direct.lock().unwrap() == Some(from) {
            return true;
        }
        match &self.route {
            Route::Direct(_) => from == *self.peer_addr.lock().unwrap(),
            Route::Relay { relay, room } => {
                from == *relay
                    && (crate::relay::parse_seen(datagram).is_some()
                        || crate::relay::unwrap(datagram).is_some_and(|(r, _)| r == *room))
            }
        }
    }

    /// Handle one datagram that arrived on the socket (decrypt, replay-check,
    /// follow roaming / punched paths). `None` for anything that isn't a
    /// valid packet of this connection.
    pub fn process(&self, datagram: &[u8], from: SocketAddr) -> Option<Event> {
        let mut pkt: &[u8] = datagram;
        let mut via_relay = false;
        if let Route::Relay { relay, room } = &self.route {
            if from == *relay {
                if let Some((me, tag)) = crate::relay::parse_seen_tagged(pkt) {
                    {
                        let mut seen = self.seen.lock().unwrap();
                        match tag {
                            Some(t) if t == self.join_tag => seen.proven = Some(me),
                            Some(_) => {} // someone else's answer, or forged
                            None => seen.unproven = Some(me),
                        }
                    }
                    if let Some(c) = cookie_for(pkt, &self.join_tag) {
                        let fresh = self.cookie.lock().unwrap().replace(c) != Some(c);
                        if fresh {
                            // A strict relay enrols us only now: don't wait.
                            let _ =
                                self.route
                                    .send_join_tagged(&self.socket, &self.join_tag, Some(&c));
                        }
                    }
                    return None;
                }
                match crate::relay::unwrap(pkt) {
                    Some((r, inner)) if r == *room => {
                        pkt = inner;
                        via_relay = true;
                    }
                    _ => return None,
                }
            }
        }
        match pkt.first() {
            Some(&packet::HS1) => {
                self.handle_duplicate_hs1(pkt, from, &self.route);
                return None;
            }
            Some(&packet::DATA) => {}
            _ => return None,
        }
        let pt = self.open(pkt)?;
        match &self.route {
            // Authenticated: follow the peer if its address changed (NAT
            // rebinding, Wi-Fi -> Ethernet).
            Route::Direct(_) => *self.peer_addr.lock().unwrap() = from,
            // A relayed call got an authenticated packet straight from the
            // peer: the hole is punched; send directly from now on.
            Route::Relay { .. } if !via_relay => {
                *self.direct.lock().unwrap() = Some(from);
                *self.last_direct_rx.lock().unwrap() = Some(Instant::now());
            }
            Route::Relay { .. } => {}
        }
        if pt.first() == Some(&inner::ADDR) {
            let addrs = parse_addr_list(&pt);
            if !addrs.is_empty() {
                // One lock at a time: `tick` takes `punch` and then
                // `candidates`, so holding `candidates` while taking `punch`
                // here could deadlock the send and receive threads.
                let changed = {
                    let mut c = self.candidates.lock().unwrap();
                    let changed = *c != addrs;
                    *c = addrs;
                    changed
                };
                if changed {
                    self.punch.lock().unwrap().fast_until =
                        Instant::now() + Duration::from_secs(20);
                }
            }
            return Some(Event::Keepalive);
        }
        parse_inner(&pt)
    }

    /// Housekeeping for relayed calls; call every few tens of milliseconds.
    /// Keeps the relay registration fresh, tells the peer (inside the
    /// encrypted session) our public address, probes the peer's addresses to
    /// punch a direct path, and falls back to the relay if that path dies.
    /// Does nothing on direct calls.
    pub fn tick(&self) {
        let Route::Relay { .. } = &self.route else {
            return;
        };
        let now = Instant::now();
        let due =
            |t: Option<Instant>, every: Duration| t.is_none_or(|t| now.duration_since(t) >= every);
        let mut p = self.punch.lock().unwrap();
        if due(p.last_join, Duration::from_secs(5)) {
            let cookie = *self.cookie.lock().unwrap();
            let _ = self
                .route
                .send_join_tagged(&self.socket, &self.join_tag, cookie.as_ref());
            p.last_join = Some(now);
        }
        // Tell the peer where we can be reached: the address the relay proved
        // (it echoed our tag), or, once it's clear the relay is too old to
        // tag its answers, the untagged one.
        let me = {
            let seen = self.seen.lock().unwrap();
            seen.proven.or(seen
                .unproven
                .filter(|_| now.duration_since(self.born) > OLD_RELAY_GRACE))
        };
        if let Some(me) = me {
            if p.announced_addr != Some(me) {
                p.announced_addr = Some(me);
                p.announced = 0;
                p.last_announce = None;
            }
            if p.announced < 6 && due(p.last_announce, Duration::from_secs(5)) {
                let _ = self.send_inner(&addr_list(&[me]));
                p.announced += 1;
                p.last_announce = Some(now);
            }
        }
        let cands = self.candidates.lock().unwrap().clone();
        let every = if now < p.fast_until {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(5)
        };
        if !cands.is_empty() && due(p.last_probe, every) {
            for c in cands.iter().filter_map(|c| self.sendable(*c)) {
                let mut filler = [0u8; 17];
                filler[0] = packet::PUNCH;
                crate::stun::getrandom(&mut filler[1..]);
                let _ = self.socket.send_to(&filler, c);
                if let Ok(probe) = self.seal(&[inner::KEEPALIVE]) {
                    let _ = self.socket.send_to(&probe, c);
                }
            }
            p.last_probe = Some(now);
        }
        let mut direct = self.direct.lock().unwrap();
        let stale = self
            .last_direct_rx
            .lock()
            .unwrap()
            .is_none_or(|t| now.duration_since(t) > DIRECT_TIMEOUT);
        if direct.is_some() && stale {
            *direct = None; // back to the relay, and keep trying
            p.fast_until = now + Duration::from_secs(20);
        }
    }

    /// Time since the last authenticated packet.
    pub fn idle(&self) -> Duration {
        self.last_rx.lock().unwrap().elapsed()
    }

    /// Re-register with the relay (call every few seconds in relay mode).
    pub fn refresh_route(&self) -> io::Result<()> {
        let cookie = *self.cookie.lock().unwrap();
        self.route
            .send_join_tagged(&self.socket, &self.join_tag, cookie.as_ref())
    }

    /// `addr` in the form this socket can send to. The app's socket is
    /// dual-stack IPv6, which needs IPv4 addresses v4-mapped (macOS refuses
    /// a plain IPv4 destination with EINVAL); an IPv4 socket can't reach a
    /// real IPv6 address at all.
    fn sendable(&self, addr: SocketAddr) -> Option<SocketAddr> {
        match (self.socket_v6, addr) {
            (true, SocketAddr::V4(a)) => {
                Some(SocketAddr::new(a.ip().to_ipv6_mapped().into(), a.port()))
            }
            (false, SocketAddr::V6(a)) => a
                .ip()
                .to_ipv4_mapped()
                .map(|ip| SocketAddr::new(ip.into(), a.port())),
            _ => Some(addr),
        }
    }

    /// True if hole punching turned a relayed call into a direct one.
    pub fn is_punched(&self) -> bool {
        self.direct.lock().unwrap().is_some()
    }

    /// The socket this connection sends on.
    pub fn socket(&self) -> Arc<UdpSocket> {
        self.socket.clone()
    }

    pub fn peer_addr(&self) -> SocketAddr {
        *self.peer_addr.lock().unwrap()
    }

    /// True while traffic goes through the relay.
    pub fn is_relayed(&self) -> bool {
        matches!(self.route, Route::Relay { .. }) && !self.is_punched()
    }

    pub fn safety_number(&self) -> String {
        crate::identity::safety_number(&self.local, &self.remote)
    }
}

/// `[ADDR][count][addr...]`, zero-padded to 64 bytes.
fn addr_list(addrs: &[SocketAddr]) -> Vec<u8> {
    let mut p = vec![inner::ADDR, 0];
    for a in addrs.iter().take(3) {
        p.extend_from_slice(&crate::relay::encode_addr(*a));
        p[1] += 1;
    }
    p.resize(64, 0);
    p
}

fn parse_addr_list(pt: &[u8]) -> Vec<SocketAddr> {
    let n = pt.get(1).copied().unwrap_or(0).min(3) as usize;
    let mut out = Vec::new();
    let mut at = 2;
    for _ in 0..n {
        let Some((a, used)) = pt.get(at..).and_then(crate::relay::decode_addr) else {
            break;
        };
        if a.port() != 0 && !a.ip().is_unspecified() && !a.ip().is_multicast() {
            out.push(a);
        }
        at += used;
    }
    out
}

/// Constant-time comparison for join codes.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn parse_inner(pt: &[u8]) -> Option<Event> {
    match *pt.first()? {
        inner::AUDIO if pt.len() >= 5 => Some(Event::Audio {
            seq: u32::from_be_bytes(pt[1..5].try_into().ok()?),
            data: pt[5..].to_vec(),
        }),
        inner::KEEPALIVE => Some(Event::Keepalive),
        inner::TEXT if pt.len() >= 3 => {
            let n = u16::from_be_bytes([pt[1], pt[2]]) as usize;
            let s = pt.get(3..3 + n)?;
            Some(Event::Text(String::from_utf8_lossy(s).into_owned()))
        }
        inner::CARD if pt.len() >= 3 => {
            let n = u16::from_be_bytes([pt[1], pt[2]]) as usize;
            let s = pt.get(3..3 + n)?;
            Some(Event::Card(String::from_utf8_lossy(s).into_owned()))
        }
        inner::BYE => Some(Event::Bye),
        inner::FILE_OFFER..=inner::FILE_DONE => FileMsg::parse(pt).map(Event::File),
        inner::GROUP_AUDIO if pt.len() >= 6 => Some(Event::GroupAudio {
            speaker: pt[1],
            seq: u32::from_be_bytes(pt[2..6].try_into().ok()?),
            data: pt[6..].to_vec(),
        }),
        inner::ROSTER if pt.len() >= 2 => {
            let mut out = Vec::new();
            let mut at = 2;
            for _ in 0..pt[1] {
                let id = *pt.get(at)?;
                let n = *pt.get(at + 1)? as usize;
                let name = String::from_utf8_lossy(pt.get(at + 2..at + 2 + n)?).into_owned();
                out.push((id, name));
                at += 2 + n;
            }
            let you = match pt.get(at..at + 2) {
                Some(&[0xFF, id]) => Some(id),
                _ => None,
            };
            Some(Event::Roster { list: out, you })
        }
        inner::GROUP_TEXT if pt.len() >= 4 => {
            let n = u16::from_be_bytes([pt[2], pt[3]]) as usize;
            let s = pt.get(4..4 + n)?;
            Some(Event::GroupText {
                speaker: pt[1],
                text: String::from_utf8_lossy(s).into_owned(),
            })
        }
        _ => None,
    }
}

/// Datagrams nobody claimed yet (new people's handshakes), with their source.
pub type Handshakes = Receiver<(Vec<u8>, SocketAddr)>;

/// Most unclaimed datagrams queued for the door at once.
const HANDSHAKE_QUEUE: usize = 256;

/// Shares one UDP socket among several calls (a group call's host has one
/// connection per guest, all on its listening port). A background thread
/// reads the socket and hands each datagram to the connection whose path it
/// came on; anything unclaimed (a new person's handshake) goes to the queue
/// returned by [`Hub::start`], for [`Connection::accept_queued`].
pub struct Hub {
    socket: Arc<UdpSocket>,
    legs: Mutex<Vec<(Arc<Connection>, Sender<Event>)>>,
    stop: AtomicBool,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Hub {
    pub fn start(socket: Arc<UdpSocket>) -> io::Result<(Arc<Hub>, Handshakes)> {
        socket.set_read_timeout(Some(POLL))?;
        let hub = Arc::new(Hub {
            socket,
            legs: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            thread: Mutex::new(None),
        });
        let (hs_tx, hs_rx) = mpsc::sync_channel(HANDSHAKE_QUEUE);
        let h = hub.clone();
        let t = std::thread::Builder::new()
            .name("hub".into())
            .spawn(move || h.run(hs_tx))?;
        *hub.thread.lock().unwrap() = Some(t);
        Ok((hub, hs_rx))
    }

    pub fn socket(&self) -> Arc<UdpSocket> {
        self.socket.clone()
    }

    /// Route this connection's datagrams to the returned receiver.
    pub fn add(&self, conn: Arc<Connection>) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        self.legs.lock().unwrap().push((conn, tx));
        rx
    }

    pub fn remove(&self, conn: &Arc<Connection>) {
        self.legs
            .lock()
            .unwrap()
            .retain(|(c, _)| !Arc::ptr_eq(c, conn));
    }

    /// Stop reading the socket, and wait (one poll interval at most) until
    /// the reading thread is gone, so the caller can bind the port again.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let t = self.thread.lock().unwrap().take();
        if let Some(t) = t {
            if t.thread().id() != std::thread::current().id() {
                let _ = t.join();
            }
        }
    }

    fn run(&self, handshakes: SyncSender<(Vec<u8>, SocketAddr)>) {
        let mut buf = vec![0u8; MAX_PACKET + 64];
        while !self.stop.load(Ordering::Relaxed) {
            let (len, from) = match self.socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e) if is_timeout(&e) => continue,
                Err(e) => {
                    // Transient or not, never spin on a socket that keeps failing.
                    pause_after(&e);
                    if !is_transient(&e) {
                        std::thread::sleep(POLL);
                    }
                    continue;
                }
            };
            let pkt = &buf[..len];
            let legs = self.legs.lock().unwrap();
            // SEEN from a relay concerns every connection using it.
            if crate::relay::parse_seen(pkt).is_some() {
                for (c, _) in legs.iter().filter(|(c, _)| c.owns(pkt, from)) {
                    c.process(pkt, from);
                }
                // The door's listener may be waiting for its relay cookie.
                drop(legs);
                let _ = handshakes.try_send((pkt.to_vec(), from));
                continue;
            }
            // Relayed datagrams carry the real packet inside.
            let inner = crate::relay::unwrap(pkt).map_or(pkt, |(_, p)| p);
            match inner.first() {
                Some(&packet::HS1) => {
                    // A guest retransmitting the handshake we already
                    // answered gets the same answer from its leg. Any other
                    // HS1 is someone asking to join, possibly a guest coming
                    // back from the same address after a drop, so it goes to
                    // the door even if the address belongs to a leg.
                    let dup = legs.iter().find(|(c, _)| {
                        c.owns(pkt, from)
                            && handshake::is_hs1_len(inner.len())
                            && c.hs_cache
                                .as_ref()
                                .is_some_and(|(h, _)| h == handshake::hs1_body(inner))
                    });
                    if let Some((c, _)) = dup {
                        c.process(pkt, from);
                        continue;
                    }
                }
                Some(&packet::DATA) => {
                    if let Some((c, tx)) = legs.iter().find(|(c, _)| c.owns(pkt, from)) {
                        if let Some(ev) = c.process(pkt, from) {
                            let _ = tx.send(ev);
                            continue;
                        }
                    }
                    // A known peer on a new path (NAT rebinding, punched
                    // hole): only its keys can authenticate the packet.
                    // Otherwise it may confirm a newcomer's handshake.
                    let mut claimed = false;
                    for (c, tx) in legs.iter() {
                        if let Some(ev) = c.process(pkt, from) {
                            let _ = tx.send(ev);
                            claimed = true;
                            break;
                        }
                    }
                    if claimed {
                        continue;
                    }
                }
                _ => {
                    // Punch filler and the like: never a handshake.
                    if let Some((c, tx)) = legs.iter().find(|(c, _)| c.owns(pkt, from)) {
                        if let Some(ev) = c.process(pkt, from) {
                            let _ = tx.send(ev);
                        }
                    }
                    continue;
                }
            }
            drop(legs);
            // Bounded: if nobody is taking newcomers (or someone floods the
            // port), excess datagrams are dropped instead of piling up.
            let _ = handshakes.try_send((pkt.to_vec(), from));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift64: deterministic "random" bytes for fuzz-style tests.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn bytes(&mut self, max: usize) -> Vec<u8> {
            let n = (self.next() as usize) % (max + 1);
            (0..n).map(|_| self.next() as u8).collect()
        }
    }

    #[test]
    fn hostile_inner_messages_never_panic() {
        let mut r = Rng(0x5eed_1234_abcd_0001);
        let kinds = [
            inner::AUDIO,
            inner::KEEPALIVE,
            inner::TEXT,
            inner::BYE,
            inner::CARD,
            inner::FILE_OFFER,
            inner::FILE_ACCEPT,
            inner::FILE_CANCEL,
            inner::FILE_CHUNK,
            inner::FILE_ACK,
            inner::FILE_DONE,
            inner::ADDR,
            inner::GROUP_AUDIO,
            inner::ROSTER,
            inner::GROUP_TEXT,
        ];
        for i in 0..200_000 {
            let mut pt = r.bytes(1300);
            if !pt.is_empty() && i % 2 == 0 {
                pt[0] = kinds[(r.next() as usize) % kinds.len()];
            }
            // Length fields that point past the end are the classic bug.
            if pt.len() > 3 && i % 3 == 0 {
                pt[1] = 0xff;
                pt[2] = 0xff;
            }
            let _ = parse_inner(&pt);
            let _ = parse_addr_list(&pt);
        }
    }

    #[test]
    fn hostile_relay_and_stun_packets_never_panic() {
        let mut r = Rng(0x0dd_ba11_0000_0042);
        let mut relay = crate::relay::RelayState::new();
        let t = Instant::now();
        let txid = [3u8; 12];
        let key = Identity::generate().public;
        for i in 0..200_000u32 {
            let mut p = r.bytes(1500);
            if !p.is_empty() {
                p[0] = [
                    packet::JOIN,
                    packet::SEEN,
                    packet::FWD,
                    packet::HS1,
                    packet::HS2,
                    packet::COOKIE,
                    packet::DATA,
                    0x01,
                ][(r.next() as usize) % 8];
            }
            if p.len() >= 20 && p[0] == 0x01 {
                // Plausible STUN header, to get past the first checks.
                p[1] = 0x01;
                p[4..8].copy_from_slice(&0x2112_A442u32.to_be_bytes());
                p[8..20].copy_from_slice(&txid);
            }
            let from: SocketAddr = ([10, 0, (i % 7) as u8, 1], 1000 + (i % 13) as u16).into();
            let _ = relay.handle(from, &p, t + Duration::from_millis(i as u64));
            let _ = crate::relay::unwrap(&p);
            let _ = crate::relay::parse_seen_tagged(&p);
            let _ = crate::relay::decode_addr(&p);
            let _ = crate::stun::parse_response(&p, &txid);
            let _ = crate::file::FileMsg::parse(&p);
            let _ = (
                handshake::hs1_body(&p),
                handshake::hs1_mac1(&p),
                handshake::hs2_body(&p),
            );
            if i % 10 == 0 {
                let _ = handshake::hs1_mac1_ok(&p, &key);
                let _ = handshake::hs1_mac2_ok(&p, &[1; HS_COOKIE_LEN]);
                let _ = handshake::hs2_mac1_ok(&p, &key);
                let _ = handshake::open_cookie_reply(&p, &key, &[2; 16]);
            }
        }
        relay.expire(t + Duration::from_secs(3600));
        assert_eq!(relay.room_count(), 0);
    }

    #[test]
    fn hostile_invites_never_panic() {
        let mut r = Rng(0xfeed_face_cafe_beef);
        let alphabet: Vec<char> =
            "sending:@#,=[]%.-_ abcdefghijklmnopqrstuvwxyz234567'\"\n\u{1b}é✦"
                .chars()
                .collect();
        let real = crate::identity::Invite {
            id: Identity::generate().public,
            addr: Some("192.168.1.2:7600,relay=r.example:7601".into()),
            token: Some([9; JOIN_TOKEN_LEN]),
        }
        .encode();
        for i in 0..50_000 {
            let s: String = if i % 2 == 0 {
                let n = (r.next() % 120) as usize;
                (0..n)
                    .map(|_| alphabet[(r.next() as usize) % alphabet.len()])
                    .collect()
            } else {
                // Mutate a real invite one character at a time.
                let mut c: Vec<char> = real.chars().collect();
                let at = (r.next() as usize) % c.len();
                c[at] = alphabet[(r.next() as usize) % alphabet.len()];
                c.into_iter().collect()
            };
            if let Ok(inv) = crate::identity::Invite::parse(&s) {
                // Anything accepted re-encodes to something that parses the same.
                assert_eq!(
                    crate::identity::Invite::parse(&inv.encode()),
                    Ok(inv.clone())
                );
                assert!(inv
                    .addr
                    .as_deref()
                    .is_none_or(crate::identity::valid_addr_list));
            }
        }
    }
}
