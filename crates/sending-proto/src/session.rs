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
use crate::identity::{Identity, JoinToken, PublicId, JOIN_TOKEN_LEN, KEY_LEN};
use crate::packet::{self, inner, MAX_PACKET, NONCE_LEN, TAG_LEN};
use crate::replay::ReplayWindow;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How far apart the two clocks may be before a handshake is refused.
pub const MAX_CLOCK_SKEW_SECS: u64 = 15 * 60;
/// Retransmit interval for handshake messages.
const HS_RETRY: Duration = Duration::from_millis(400);
/// Socket poll granularity.
const POLL: Duration = Duration::from_millis(50);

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
    fn send_join(&self, sock: &UdpSocket) -> io::Result<()> {
        if let Route::Relay { relay, room } = self {
            sock.send_to(&crate::relay::join_packet(room), relay)?;
        }
        Ok(())
    }
}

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

/// An established, authenticated, encrypted call leg.
pub struct Connection {
    socket: Arc<UdpSocket>,
    peer_addr: Mutex<SocketAddr>,
    route: Route,
    transport: snow::StatelessTransportState,
    send_nonce: AtomicU64,
    replay: Mutex<ReplayWindow>,
    last_rx: Mutex<Instant>,
    /// Callee only: (raw HS1, raw HS2), to answer a retransmitted HS1.
    hs_cache: Option<(Vec<u8>, Vec<u8>)>,
    pub local: PublicId,
    pub remote: PublicId,
    /// Callee only: the join code the caller presented, if they were let in
    /// by one instead of by the party list.
    pub joined_with: Option<JoinToken>,
    audio_seq: AtomicU64,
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
        let targets = vec![route.target()];
        Self::connect_inner(socket, me, remote, targets, Some(route), timeout, token)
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
        Self::connect_inner(socket, me, remote, targets, None, timeout, token)
    }

    fn connect_inner(
        socket: Arc<UdpSocket>,
        me: &Identity,
        remote: PublicId,
        targets: Vec<SocketAddr>,
        route: Option<Route>,
        timeout: Duration,
        token: Option<JoinToken>,
    ) -> Result<Connection, SessionError> {
        let params: snow::params::NoiseParams = crate::NOISE_PARAMS.parse().expect("params");
        let prologue = crate::prologue();
        let mut hs = builder(&params, &prologue, me)?
            .remote_public_key(&remote.0)?
            .build_initiator()?;
        let mut msg = vec![0u8; MAX_PACKET];
        msg[0] = packet::HS1;
        let mut hello = now_secs().to_be_bytes().to_vec();
        if let Some(t) = token {
            hello.extend_from_slice(&t);
        }
        let n = hs.write_message(&hello, &mut msg[1..])?;
        msg.truncate(1 + n);

        socket.set_read_timeout(Some(POLL))?;
        let deadline = Instant::now() + timeout;
        let mut next_send = Instant::now();
        let mut buf = vec![0u8; MAX_PACKET + 64];
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(SessionError::Timeout);
            }
            if now >= next_send {
                if let Some(r) = &route {
                    r.send_join(&socket)?;
                }
                for t in &targets {
                    // One unreachable address (wrong network family, no route)
                    // must not stop the others.
                    let _ = socket.send_to(&msg, t);
                }
                next_send = now + HS_RETRY;
            }
            let (len, from) = match socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e) if is_timeout(&e) => continue,
                // ICMP port unreachable surfaces as ConnectionRefused/Reset on some OSes.
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    continue
                }
                Err(e) => return Err(e.into()),
            };
            if !targets.contains(&from) || len < 2 || buf[0] != packet::HS2 {
                continue;
            }
            let mut payload = [0u8; 64];
            if hs.read_message(&buf[1..len], &mut payload).is_err() {
                continue; // forged or corrupted; keep waiting
            }
            let transport = hs.into_stateless_transport_mode()?;
            let route = route.unwrap_or(Route::Direct(from));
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
    /// is not on `allow` if they present one of `tokens` (one-time join
    /// codes). The caller learns nothing unless their code matches: wrong or
    /// missing codes get the same silence as any stranger. Check
    /// `joined_with` on the result to see which code was used.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_with(
        socket: Arc<UdpSocket>,
        me: &Identity,
        allow: &[PublicId],
        tokens: &[JoinToken],
        route: Option<Route>,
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
        // A handshake we answered but that has not yet been confirmed by an
        // authenticated transport packet.
        let mut pending: Option<(Connection, Instant)> = None;
        loop {
            let now = Instant::now();
            if deadline.is_some_and(|d| now >= d) || cancel.load(Ordering::Relaxed) {
                return Err(SessionError::Timeout);
            }
            if now >= next_tick {
                if let Some(r) = &route {
                    r.send_join(&socket)?;
                }
                for p in punch {
                    let mut filler = [0u8; 17];
                    filler[0] = packet::PUNCH;
                    crate::stun::getrandom(&mut filler[1..]);
                    let _ = socket.send_to(&filler, p);
                }
                next_tick = now + Duration::from_millis(500);
            }
            if pending
                .as_ref()
                .is_some_and(|(_, t)| now.duration_since(*t) > Duration::from_secs(5))
            {
                pending = None; // never confirmed (e.g. a replayed HS1)
            }
            let (len, from) = match socket.recv_from(&mut buf) {
                Ok(v) => v,
                Err(e) if is_timeout(&e) => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    continue
                }
                Err(e) => return Err(e.into()),
            };
            if let Some(r) = &route {
                if from != r.target() {
                    continue;
                }
            }
            let pkt = &buf[..len];
            match pkt.first() {
                Some(&packet::HS1) => {
                    if let Some((c, _)) = &pending {
                        if c.handle_duplicate_hs1(pkt, from) {
                            continue;
                        }
                    }
                    let mut hs = builder(&params, &prologue, me)?.build_responder()?;
                    let mut payload = [0u8; 64];
                    let Ok(pn) = hs.read_message(&pkt[1..], &mut payload) else {
                        continue;
                    };
                    let Some(rs) = hs.get_remote_static() else {
                        continue;
                    };
                    let mut key = [0u8; KEY_LEN];
                    key.copy_from_slice(rs);
                    let caller = PublicId(key);
                    let joined_with = if pn == 8 + JOIN_TOKEN_LEN {
                        let mut t = [0u8; JOIN_TOKEN_LEN];
                        t.copy_from_slice(&payload[8..8 + JOIN_TOKEN_LEN]);
                        tokens.iter().find(|k| ct_eq(k.as_slice(), &t)).copied()
                    } else if pn == 8 {
                        None
                    } else {
                        continue;
                    };
                    if !allow.contains(&caller) && joined_with.is_none() {
                        continue; // silence for strangers
                    }
                    let ts = u64::from_be_bytes(payload[..8].try_into().unwrap());
                    if now_secs().abs_diff(ts) > MAX_CLOCK_SKEW_SECS {
                        continue;
                    }
                    let mut out = vec![0u8; MAX_PACKET];
                    out[0] = packet::HS2;
                    let n = hs.write_message(&[], &mut out[1..])?;
                    out.truncate(1 + n);
                    socket.send_to(&out, from)?;
                    let transport = hs.into_stateless_transport_mode()?;
                    let r = route.clone().unwrap_or(Route::Direct(from));
                    let mut c = Connection::new(
                        socket.clone(),
                        from,
                        r,
                        transport,
                        Some((pkt.to_vec(), out)),
                        me.public,
                        caller,
                    );
                    c.joined_with = joined_with;
                    pending = Some((c, now));
                }
                Some(&packet::DATA) => {
                    if let Some((c, _)) = &pending {
                        // Authenticated DATA proves the caller, whichever path
                        // it took (a caller trying several addresses may get
                        // through on more than one).
                        let path_ok = match &c.route {
                            Route::Relay { relay, .. } => from == *relay,
                            Route::Direct(_) => true,
                        };
                        if path_ok && c.open(pkt).is_some() {
                            let (c, _) = pending.take().unwrap();
                            if matches!(c.route, Route::Direct(_)) {
                                *c.peer_addr.lock().unwrap() = from;
                            }
                            return Ok(c);
                        }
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
        }
    }

    fn handle_duplicate_hs1(&self, pkt: &[u8], from: SocketAddr) -> bool {
        if let Some((hs1, hs2)) = &self.hs_cache {
            if hs1.as_slice() == pkt {
                let _ = self.socket.send_to(hs2, from);
                return true;
            }
        }
        false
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

    fn send_inner(&self, plaintext: &[u8]) -> Result<(), SessionError> {
        if plaintext.len() + 1 + NONCE_LEN + TAG_LEN > MAX_PACKET {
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
        let to = *self.peer_addr.lock().unwrap();
        match self.socket.send_to(&out, to) {
            Ok(_) => Ok(()),
            // Transient (peer not up yet / ICMP) — UDP is lossy anyway.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
                ) =>
            {
                Ok(())
            }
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
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(None)
            }
            Err(e) => return Err(e.into()),
        };
        let pkt = &buf[..len];
        match pkt.first() {
            Some(&packet::HS1) => {
                self.handle_duplicate_hs1(pkt, from);
                return Ok(None);
            }
            Some(&packet::DATA) => {}
            _ => return Ok(None),
        }
        if let Route::Relay { relay, .. } = &self.route {
            if from != *relay {
                return Ok(None);
            }
        }
        let Some(pt) = self.open(pkt) else {
            return Ok(None);
        };
        // Authenticated: follow the peer if its address changed (NAT rebinding,
        // Wi-Fi -> Ethernet). Only direct routes roam.
        if matches!(self.route, Route::Direct(_)) {
            *self.peer_addr.lock().unwrap() = from;
        }
        Ok(parse_inner(&pt))
    }

    /// Time since the last authenticated packet.
    pub fn idle(&self) -> Duration {
        self.last_rx.lock().unwrap().elapsed()
    }

    /// Re-register with the relay (call every few seconds in relay mode).
    pub fn refresh_route(&self) -> io::Result<()> {
        self.route.send_join(&self.socket)
    }

    pub fn peer_addr(&self) -> SocketAddr {
        *self.peer_addr.lock().unwrap()
    }

    pub fn is_relayed(&self) -> bool {
        matches!(self.route, Route::Relay { .. })
    }

    pub fn safety_number(&self) -> String {
        crate::identity::safety_number(&self.local, &self.remote)
    }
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
        _ => None,
    }
}
