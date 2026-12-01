//! Background call: the same connect, accept, and audio path as the terminal,
//! without a terminal. The window only reads [`Snapshot`] and sends commands.

use crate::state::{self, CallFlags, Offer, PersonLevel, Screen, WaitingKind};
use sending::call::{Call, CallEvent, Controls, Door};
use sending::config::{Contact, Home, JoinCode};
use sending::cue::Cue;
use sending::hero::{self, Hero, PeerCard};
use sending::table::{self, CallSettings, HostSetup};
use sending::transfer::{self, Progress};
use sending::tui::clean;
use sending::{audio, portmap};
use sending_proto::identity::{join_digest, Identity, Invite, JoinDigest, PublicId};
use sending_proto::relay::{join_room, room_id};
use sending_proto::session::{Connection, Handshakes, RelayRooms, Route, SessionError};
use sending_proto::DEFAULT_PORT;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// One file on its way in or out.
#[derive(Clone, Debug, PartialEq)]
pub struct Transfer {
    pub name: String,
    pub outgoing: bool,
    /// 0..1 of the bytes moved.
    pub done: f32,
    /// "Waiting for a yes", "12 MB of 40 MB", and so on.
    pub words: String,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub screen: Screen,
    pub headline: String,
    pub detail: String,
    /// Something the person should know (an old client, a broken mic).
    pub note: String,
    /// Ports, addresses, and router replies. Shown only on request.
    pub tech: String,
    /// Who the call is with, as the party list names them.
    pub with: String,
    /// True when this computer holds the door and can let more people in.
    pub hosting: bool,
    pub mic: f32,
    pub speaker: f32,
    pub people: Vec<PersonLevel>,
    pub route: String,
    pub safety: String,
    pub muted: bool,
    pub deafened: bool,
    pub ptt: bool,
    pub elapsed: Duration,
    pub show_people: bool,
    /// Big word on the call and waiting pages ("Casting", "Attuning").
    pub flavor: String,
    pub faces: Vec<state::Face>,
    pub chat: Vec<String>,
    pub offer: Option<Offer>,
    pub transfers: Vec<Transfer>,
    /// Bumps when a chime should play. The window remembers the last value.
    pub chime: u64,
    pub chime_kind: Cue,
    pub echo: bool,
    pub denoise: bool,
    pub agc: bool,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            screen: Screen::Lobby,
            headline: String::new(),
            detail: String::new(),
            note: String::new(),
            tech: String::new(),
            with: String::new(),
            hosting: false,
            mic: 0.0,
            speaker: 0.0,
            people: Vec::new(),
            route: String::new(),
            safety: String::new(),
            muted: false,
            deafened: false,
            ptt: true,
            elapsed: Duration::ZERO,
            show_people: false,
            flavor: String::new(),
            faces: Vec::new(),
            chat: Vec::new(),
            offer: None,
            transfers: Vec::new(),
            chime: 0,
            chime_kind: Cue::Dice,
            echo: true,
            denoise: true,
            agc: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobIntent {
    Call { who: String },
    Wait { only: Option<String> },
}

pub struct Job {
    pub home_dir: PathBuf,
    pub me: Arc<Identity>,
    pub intent: JobIntent,
    pub settings: CallSettings,
    pub card: String,
    pub hero_name: String,
    pub have_hero: bool,
    pub roll: u32,
    pub sigil: u8,
    pub ink: [u8; 3],
    pub blurb: String,
}

enum Cmd {
    Start(Box<Job>),
    Mute(bool),
    Deafen(bool),
    Talk(bool),
    Say(String),
    /// A quest message: sent like chat, but never shown as chat.
    Game(String),
    Accept {
        leg: u8,
        id: u32,
    },
    Decline {
        leg: u8,
        id: u32,
    },
    SaveTo(PathBuf),
    SendFile(PathBuf),
    Cancel,
    Leave,
    Shutdown,
}

struct Shared {
    snap: Arc<Mutex<Snapshot>>,
    cancel: Arc<AtomicBool>,
    leave: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    /// Set when a new join code was written while the door is open, so the
    /// listener reloads the codes it accepts.
    fresh: Arc<AtomicBool>,
    game_in: Arc<Mutex<VecDeque<String>>>,
    cmds: Receiver<Cmd>,
}

pub struct Session {
    tx: Sender<Cmd>,
    cancel: Arc<AtomicBool>,
    leave: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    fresh: Arc<AtomicBool>,
    game_in: Arc<Mutex<VecDeque<String>>>,
    snap: Arc<Mutex<Snapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let leave = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let fresh = Arc::new(AtomicBool::new(false));
        let game_in = Arc::new(Mutex::new(VecDeque::new()));
        let snap = Arc::new(Mutex::new(Snapshot::default()));
        let shared = Shared {
            snap: snap.clone(),
            cancel: cancel.clone(),
            leave: leave.clone(),
            shutdown: shutdown.clone(),
            fresh: fresh.clone(),
            game_in: game_in.clone(),
            cmds: rx,
        };
        let thread = thread::Builder::new()
            .name("sending-gui".into())
            .spawn(move || serve(shared))
            .expect("spawn call thread");
        Session {
            tx,
            cancel,
            leave,
            shutdown,
            fresh,
            game_in,
            snap,
            thread: Some(thread),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn begin(&self, job: Job) {
        self.cancel.store(false, Ordering::Relaxed);
        self.leave.store(false, Ordering::Relaxed);
        self.fresh.store(false, Ordering::Relaxed);
        self.game_in
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let _ = self.tx.send(Cmd::Start(Box::new(job)));
    }

    /// A join code was just written to disk. An open door starts accepting
    /// it within a fraction of a second.
    pub fn fresh_invite(&self) {
        self.fresh.store(true, Ordering::Relaxed);
    }

    pub fn send_file(&self, path: PathBuf) {
        let _ = self.tx.send(Cmd::SendFile(path));
    }

    pub fn set_mute(&self, on: bool) {
        let _ = self.tx.send(Cmd::Mute(on));
    }

    pub fn set_deafen(&self, on: bool) {
        let _ = self.tx.send(Cmd::Deafen(on));
    }

    pub fn set_talk(&self, on: bool) {
        let _ = self.tx.send(Cmd::Talk(on));
    }

    pub fn say(&self, text: String) {
        let _ = self.tx.send(Cmd::Say(text));
    }

    /// Say something to the table's quest. It is not shown as chat.
    pub fn send_game(&self, text: String) {
        let _ = self.tx.send(Cmd::Game(text));
    }

    /// Quest messages that arrived since the last call, oldest first.
    pub fn take_game(&self) -> Vec<String> {
        let mut inbox = self.game_in.lock().unwrap_or_else(|e| e.into_inner());
        inbox.drain(..).collect()
    }

    pub fn accept_offer(&self, leg: u8, id: u32) {
        let _ = self.tx.send(Cmd::Accept { leg, id });
    }

    pub fn decline_offer(&self, leg: u8, id: u32) {
        let _ = self.tx.send(Cmd::Decline { leg, id });
    }

    pub fn set_save_dir(&self, dir: PathBuf) {
        let _ = self.tx.send(Cmd::SaveTo(dir));
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.leave.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Cancel);
    }

    pub fn leave(&self) {
        self.leave.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Leave);
    }

    pub fn back_to_lobby(&self) {
        let mut snap = self.snap.lock().unwrap_or_else(|e| e.into_inner());
        if snap.screen == Screen::Ended {
            *snap = Snapshot::default();
        }
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        self.cancel.store(true, Ordering::Relaxed);
        self.leave.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn serve(shared: Shared) {
    loop {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        match shared.cmds.recv() {
            Ok(Cmd::Start(job)) => {
                run_job(&shared, *job);
                if shared.shutdown.load(Ordering::Relaxed) {
                    break;
                }
            }
            Ok(Cmd::Shutdown) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn run_job(shared: &Shared, job: Job) {
    let err = match &job.intent {
        JobIntent::Call { who } => run_call(shared, &job, who),
        JobIntent::Wait { only } => run_wait(shared, &job, only.as_deref()),
    };
    if let Err(message) = err {
        show_ended(shared, &message, "", false);
    }
}

fn show_ended(shared: &Shared, message: &str, reward: &str, leveled: bool) {
    let mut snap = lock_snap(&shared.snap);
    let chime = if leveled {
        snap.chime.wrapping_add(1)
    } else {
        snap.chime
    };
    snap.screen = Screen::Ended;
    snap.headline = "CALL ENDED".into();
    snap.flavor = "The circle closes".into();
    snap.detail = message.to_string();
    snap.note = reward.to_string();
    snap.mic = 0.0;
    snap.speaker = 0.0;
    snap.people.clear();
    snap.faces.clear();
    snap.offer = None;
    snap.transfers.clear();
    snap.tech.clear();
    snap.hosting = false;
    snap.show_people = false;
    snap.chime = chime;
    if leveled {
        snap.chime_kind = Cue::Level;
    }
}

fn lock_snap(snap: &Mutex<Snapshot>) -> std::sync::MutexGuard<'_, Snapshot> {
    snap.lock().unwrap_or_else(|e| e.into_inner())
}

fn home_at(dir: &Path) -> Home {
    Home {
        dir: dir.to_path_buf(),
    }
}

fn relay_choice(settings: &CallSettings, home: &Home, invite: Option<&Invite>) -> Option<String> {
    settings
        .relay
        .clone()
        .or_else(|| invite.and_then(Invite::relay))
        .or_else(|| home.default_relay().ok().flatten())
}

struct WaitView<'a> {
    kind: WaitingKind,
    detail: &'a str,
    note: &'a str,
    tech: &'a str,
    elapsed: Duration,
}

fn publish_wait(shared: &Shared, view: WaitView<'_>) {
    let mut snap = lock_snap(&shared.snap);
    snap.screen = Screen::Waiting;
    snap.headline = view.kind.headline().into();
    snap.flavor = view.kind.flavor().into();
    snap.detail = view.detail.to_string();
    snap.note = view.note.to_string();
    snap.tech = view.tech.to_string();
    snap.elapsed = view.elapsed;
    snap.mic = 0.0;
    snap.speaker = 0.0;
    snap.people.clear();
    snap.show_people = false;
}

fn block_for<T: Send + 'static>(
    mut tick: impl FnMut(Duration),
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });
    let started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(value) => return Ok(value),
            Err(RecvTimeoutError::Timeout) => tick(started.elapsed()),
            Err(RecvTimeoutError::Disconnected) => {
                return Err("The call thread stopped.".into());
            }
        }
    }
}

struct Line {
    muted: bool,
    deafened: bool,
    talk: bool,
}

impl Line {
    fn from_settings(s: &CallSettings) -> Self {
        Line {
            muted: s.start_muted && !s.ptt,
            deafened: s.start_deafened,
            talk: false,
        }
    }
}

enum Dial {
    Connected(Box<Connection>),
    Cancelled,
    TimedOut,
    TooOld,
    Failed(String),
}

struct DialReq<'a> {
    shared: &'a Shared,
    me: &'a Arc<Identity>,
    invite: &'a Invite,
    relay_host: &'a Option<String>,
    extra: Option<SocketAddr>,
    timeout: Duration,
    token: Option<sending_proto::identity::JoinToken>,
    kind: WaitingKind,
    sentence: &'a str,
}

fn dial(req: DialReq<'_>) -> Result<Dial, String> {
    if req.shared.cancel.load(Ordering::Relaxed) {
        return Ok(Dial::Cancelled);
    }
    let sock = table::bind(0).map_err(|e| e.to_string())?;
    let mut targets: Vec<SocketAddr> = req
        .invite
        .socket_addrs()
        .into_iter()
        .map(|a| table::map_for(&sock, a))
        .collect();
    if let Some(extra) = req.extra {
        let extra = table::map_for(&sock, extra);
        if !targets.contains(&extra) {
            targets.push(extra);
        }
    }
    let relay = match req.relay_host.as_deref() {
        Some(host) => {
            let addr =
                table::resolve(host, 7601).map_err(|e| format!("Can't find relay {host}: {e}"))?;
            let room = match req.token {
                Some(t) => join_room(&req.invite.id, &t),
                None => room_id(&req.me.public, &req.invite.id),
            };
            Some(Route::Relay {
                relay: table::map_for(&sock, addr),
                room,
            })
        }
        None if targets.is_empty() => {
            return Err(
                "That invite has no address. Ask them for a new one, or set a relay.".into(),
            );
        }
        None => None,
    };
    let cancel = req.shared.cancel.clone();
    let me = Arc::clone(req.me);
    let id = req.invite.id;
    let token = req.token;
    let timeout = req.timeout;
    let kind = req.kind;
    let sentence = req.sentence.to_string();
    let shared_tick = req.shared;
    let outcome = block_for(
        |elapsed| {
            publish_wait(
                shared_tick,
                WaitView {
                    kind,
                    detail: &sentence,
                    note: "",
                    tech: "Encrypted once you are connected.",
                    elapsed,
                },
            );
        },
        move || {
            Connection::connect_paths_cancellable(
                sock, &me, id, targets, relay, timeout, token, &cancel,
            )
        },
    )?;
    Ok(match outcome {
        Ok(conn) => Dial::Connected(Box::new(conn)),
        Err(_) if req.shared.cancel.load(Ordering::Relaxed) => Dial::Cancelled,
        Err(SessionError::Timeout) => Dial::TimedOut,
        Err(SessionError::PeerTooOld) => Dial::TooOld,
        Err(e) => Dial::Failed(e.to_string()),
    })
}

fn no_answer(name: &str, detail: &str) -> String {
    format!(
        "No answer from {name} ({detail}). Check that their party is still open. \
         Calls work on the same Wi-Fi, over Tailscale, or through a relay."
    )
}

fn run_call(shared: &Shared, job: &Job, who: &str) -> Result<(), String> {
    let home = home_at(&job.home_dir);
    let (name, invite) = home.resolve(who).map_err(|e| e.to_string())?;
    if invite.id == job.me.public {
        return Err("That's your own invite. Send it to a friend instead.".into());
    }
    let known = home
        .contacts()
        .unwrap_or_default()
        .iter()
        .any(|c| c.invite.id == invite.id);
    let mut new_contact = (invite.token.is_some() && !known).then(|| invite.without_token());
    let mut name = name.unwrap_or_else(|| {
        if invite.token.is_some() {
            "your friend".into()
        } else {
            invite.id.short()
        }
    });
    let relay_host = relay_choice(&job.settings, &home, Some(&invite));
    let mut line = Line::from_settings(&job.settings);
    let mut rejoined = false;
    let mut extra;

    let first = dial(DialReq {
        shared,
        me: &job.me,
        invite: &invite,
        relay_host: &relay_host,
        extra: None,
        timeout: Duration::from_secs(20),
        token: invite.token,
        kind: WaitingKind::Calling,
        sentence: &format!("Calling {name}."),
    })?;
    let mut conn = match first {
        Dial::Connected(c) => *c,
        Dial::Cancelled => return Err("You stopped the call.".into()),
        Dial::TooOld => {
            return Err(format!(
                "{name} answered, but their Sending is an older version. Ask them to update."
            ));
        }
        Dial::TimedOut => return Err(no_answer(&name, "timed out")),
        Dial::Failed(e) => return Err(no_answer(&name, &e)),
    };

    loop {
        extra = Some(conn.peer_addr());
        let out = run_live(
            LiveIn {
                shared,
                job,
                name: name.clone(),
                line,
                host: None,
                new_contact: new_contact.take(),
                rejoined,
            },
            conn,
        );
        name = out.name;
        line = out.line;
        match out.end {
            End::Done(message) | End::Left(message) => {
                show_ended(shared, &message, &out.reward, out.leveled);
                return Ok(());
            }
            End::Lost => {}
        }
        rejoined = true;
        if let Some(saved) = party_name(&home, &invite.id) {
            name = saved;
        }
        conn = redial(shared, job, &invite, &relay_host, extra, &name)?;
    }
}

fn redial(
    shared: &Shared,
    job: &Job,
    invite: &Invite,
    relay_host: &Option<String>,
    extra: Option<SocketAddr>,
    name: &str,
) -> Result<Connection, String> {
    let sentence = format!("The line to {name} dropped. Calling back.");
    loop {
        if shared.cancel.load(Ordering::Relaxed) {
            return Err(format!("Lost the connection to {name}."));
        }
        match dial(DialReq {
            shared,
            me: &job.me,
            invite,
            relay_host,
            extra,
            timeout: Duration::from_secs(3),
            token: None,
            kind: WaitingKind::Reconnecting,
            sentence: &sentence,
        })? {
            Dial::Connected(c) => return Ok(*c),
            Dial::Cancelled => return Err(format!("Lost the connection to {name}.")),
            Dial::TimedOut => continue,
            Dial::TooOld => {
                return Err(format!(
                    "{name}'s Sending is an older version. Ask them to update."
                ));
            }
            Dial::Failed(_) => return Err(format!("Lost the connection to {name}.")),
        }
    }
}

fn party_name(home: &Home, id: &PublicId) -> Option<String> {
    home.contacts()
        .ok()?
        .into_iter()
        .find(|c| c.invite.id == *id)
        .map(|c| c.name)
}

struct WaitLists {
    allowed: Vec<(String, PublicId)>,
    ids: Vec<PublicId>,
    tokens: Vec<JoinCode>,
    party: Vec<(PublicId, String)>,
}

fn wait_lists(home: &Home, me: &PublicId, only: Option<&str>) -> Result<WaitLists, String> {
    let contacts = home.contacts().map_err(|e| e.to_string())?;
    let allowed: Vec<(String, PublicId)> = if let Some(name) = only {
        let (n, invite) = home.resolve(name).map_err(|e| e.to_string())?;
        vec![(n.unwrap_or_else(|| invite.id.short()), invite.id)]
    } else {
        contacts
            .iter()
            .map(|c| (c.name.clone(), c.invite.id))
            .collect()
    };
    let tokens = if only.is_none() {
        home.join_codes(me).map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    if allowed.is_empty() && tokens.is_empty() {
        return Err("Nobody is invited yet. Start a party to make an invite.".into());
    }
    let ids = allowed.iter().map(|(_, id)| *id).collect();
    let party = allowed.iter().map(|(n, id)| (*id, n.clone())).collect();
    Ok(WaitLists {
        allowed,
        ids,
        tokens,
        party,
    })
}

fn who_list(lists: &WaitLists) -> String {
    let names = lists
        .allowed
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if lists.tokens.is_empty() {
        if names.is_empty() {
            "your party".into()
        } else {
            names
        }
    } else {
        let n = lists.tokens.len();
        let extra = format!(
            "anyone with {} unused join code{}",
            if n == 1 { "your" } else { "one of your" },
            if n == 1 { "" } else { "s" }
        );
        if names.is_empty() {
            extra
        } else {
            format!("{names}, and {extra}")
        }
    }
}

fn digests_of(codes: &[JoinCode]) -> Vec<JoinDigest> {
    codes.iter().map(|c| c.digest).collect()
}

fn router_note(status: &portmap::Status) -> String {
    match status {
        portmap::Status::Trying => "Asking your router to open the port.".into(),
        portmap::Status::Open(o) if o.behind_cgnat() => {
            "Your provider shares your address, so an open port may not help. Same Wi-Fi and Tailscale still work.".into()
        }
        portmap::Status::Open(o) => match o.public {
            Some(p) => format!("Router opened the port ({}). Public address {p}.", o.method.name()),
            None => format!("Router opened the port ({}).", o.method.name()),
        },
        portmap::Status::Failed(_) => {
            "The router did not open a port. Same Wi-Fi and Tailscale still work.".into()
        }
    }
}

/// What to tell someone waiting at the door, and the plumbing underneath
/// it for anyone who asks.
fn wait_note(
    base: &str,
    router: &Option<portmap::Background>,
    party: &[(PublicId, String)],
) -> (String, String) {
    let tech = match router {
        Some(r) => {
            let status = r.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
            format!("{base} {}", router_note(&status))
        }
        None => base.to_string(),
    };
    let name_of = |who: PublicId| {
        party
            .iter()
            .find(|(id, _)| *id == who)
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| "Someone".into())
    };
    let note = if let Some(who) = sending_proto::session::recent_old_version_caller() {
        format!(
            "{} tried to join with an older Sending. Ask them to update.",
            name_of(who)
        )
    } else if let Some((who, skew)) = sending_proto::session::recent_clock_refusal() {
        let mins = skew.unsigned_abs().div_ceil(60);
        let which = if skew > 0 { "ahead of" } else { "behind" };
        format!(
            "{} tried to join, but their clock is {mins} minutes {which} yours. Fix the clock and try again.",
            name_of(who)
        )
    } else {
        String::new()
    };
    (note, tech)
}

enum Accept {
    Connected(Box<Connection>),
    Cancelled,
    Failed(String),
}

struct AcceptReq<'a> {
    shared: &'a Shared,
    job: &'a Job,
    /// Its `tokens` are the codes accepted. A fresh invite reloads them.
    host: &'a mut HostSetup,
    sentence: &'a str,
    party: &'a [(PublicId, String)],
    router: &'a Option<portmap::Background>,
    kind: WaitingKind,
}

fn accept_one(req: AcceptReq<'_>) -> Result<Accept, String> {
    if req.shared.cancel.load(Ordering::Relaxed) {
        return Ok(Accept::Cancelled);
    }
    let sock = table::bind(DEFAULT_PORT).map_err(|e| e.to_string())?;
    let local = sock.local_addr().map_err(|e| e.to_string())?;
    let base = format!(
        "Listening on UDP port {}{}. Strangers get no answer.",
        local.port(),
        table::lan_ip()
            .map(|ip| format!(" ({ip})"))
            .unwrap_or_default()
    );
    let started = Instant::now();
    loop {
        req.shared.fresh.store(false, Ordering::Relaxed);
        let allow = req.host.allowed_now();
        let digests = digests_of(&req.host.tokens);
        let rooms: Option<RelayRooms> = req.host.rooms(&req.host.tokens);
        // Stops this accept for a cancel, or to pick up a new join code.
        let halt = Arc::new(AtomicBool::new(false));
        let stop = halt.clone();
        let me = Arc::clone(&req.job.me);
        let sentence = req.sentence.to_string();
        let kind = req.kind;
        let shared = req.shared;
        let (router, party) = (req.router, req.party);
        let socket = sock.clone();
        let outcome = block_for(
            |_| {
                let (note, tech) = wait_note(&base, router, party);
                publish_wait(
                    shared,
                    WaitView {
                        kind,
                        detail: &sentence,
                        note: &note,
                        tech: &tech,
                        elapsed: started.elapsed(),
                    },
                );
                if shared.cancel.load(Ordering::Relaxed) || shared.fresh.load(Ordering::Relaxed) {
                    halt.store(true, Ordering::Relaxed);
                }
            },
            move || {
                Connection::accept_multi(socket, &me, &allow, &digests, rooms, &[], None, &stop)
            },
        )?;
        match outcome {
            Ok(conn) => return Ok(Accept::Connected(Box::new(conn))),
            Err(_) if req.shared.cancel.load(Ordering::Relaxed) => return Ok(Accept::Cancelled),
            Err(_) if req.shared.fresh.load(Ordering::Relaxed) => {
                if let Some(dir) = &req.host.party_dir {
                    if let Ok(codes) = home_at(dir).join_codes(&req.job.me.public) {
                        req.host.tokens = codes;
                    }
                }
            }
            Err(e) => return Ok(Accept::Failed(e.to_string())),
        }
    }
}

fn run_wait(shared: &Shared, job: &Job, only: Option<&str>) -> Result<(), String> {
    let home = home_at(&job.home_dir);
    let lists = wait_lists(&home, &job.me.public, only)?;
    let mut host = HostSetup {
        me: Arc::clone(&job.me),
        allow: Arc::new(Mutex::new(lists.ids.clone())),
        tokens: lists.tokens.clone(),
        relay: None,
        party_dir: only.is_none().then(|| job.home_dir.clone()),
    };
    // The relay address is filled in once a socket exists; accept_one asks
    // HostSetup::rooms, which needs it. Resolve it up front on a temporary
    // socket so the family (v4/v6) matches a real bind.
    if let Some(r) = relay_choice(&job.settings, &home, None) {
        let probe = table::bind(0).map_err(|e| e.to_string())?;
        let addr = table::resolve(&r, 7601).map_err(|e| format!("Can't find relay {r}: {e}"))?;
        host.relay = Some(table::map_for(&probe, addr));
    }
    let mut router: Option<portmap::Background> = None;
    if job.settings.open_router_port {
        router = Some(portmap::open_in_background(DEFAULT_PORT));
    }
    let sentence = format!("Waiting for a call from {}.", who_list(&lists));
    let mut line = Line::from_settings(&job.settings);
    let mut rejoined = false;
    let mut conn = match accept_one(AcceptReq {
        shared,
        job,
        host: &mut host,
        sentence: &sentence,
        party: &lists.party,
        router: &router,
        kind: WaitingKind::Attuning,
    })? {
        Accept::Connected(c) => *c,
        Accept::Cancelled => return Err("You stopped waiting.".into()),
        Accept::Failed(e) => return Err(format!("Could not wait for a call: {e}")),
    };

    loop {
        let peer = conn.remote;
        if let Some(token) = conn.joined_with {
            let _ = home.use_join_token(&job.me.public, &token);
            let spent = join_digest(&token);
            host.tokens.retain(|c| c.digest != spent);
        }
        let known = party_name(&home, &peer);
        let new_contact = known.is_none().then_some(Invite {
            id: peer,
            addr: None,
            token: None,
        });
        let name = known.unwrap_or_else(|| "your new friend".into());
        host.remember(peer);
        let back = host.clone();
        let out = run_live(
            LiveIn {
                shared,
                job,
                name,
                line,
                host: Some(&mut host),
                new_contact,
                rejoined,
            },
            conn,
        );
        line = out.line;
        let name = out.name;
        match out.end {
            End::Done(message) | End::Left(message) => {
                show_ended(shared, &message, &out.reward, out.leveled);
                return Ok(());
            }
            End::Lost => {}
        }
        rejoined = true;
        let name = party_name(&home, &peer).unwrap_or(name);
        let again = format!("The line to {name} dropped. Waiting for them to come back.");
        let valid = home.join_codes(&job.me.public).unwrap_or_default();
        let tokens: Vec<JoinCode> = back
            .tokens
            .iter()
            .filter(|c| valid.contains(c))
            .copied()
            .collect();
        host.tokens = tokens;
        conn = match accept_one(AcceptReq {
            shared,
            job,
            host: &mut host,
            sentence: &again,
            party: &lists.party,
            router: &router,
            kind: WaitingKind::Reconnecting,
        })? {
            Accept::Connected(c) => *c,
            Accept::Cancelled => return Err(format!("Lost the connection to {name}.")),
            Accept::Failed(_) => return Err(format!("Lost the connection to {name}.")),
        };
    }
}

enum End {
    Done(String),
    Lost,
    Left(String),
}

struct LiveIn<'a> {
    shared: &'a Shared,
    job: &'a Job,
    name: String,
    line: Line,
    host: Option<&'a mut HostSetup>,
    new_contact: Option<Invite>,
    rejoined: bool,
}

struct LiveOut {
    end: End,
    line: Line,
    name: String,
    reward: String,
    leveled: bool,
}

fn stopped(end: End, line: Line, name: String) -> LiveOut {
    LiveOut {
        end,
        line,
        name,
        reward: String::new(),
        leveled: false,
    }
}

/// Chat lines, the file waiting for an answer, and the chime counter.
struct Hud {
    chat: VecDeque<String>,
    offer: Option<Offer>,
    chime: u64,
    chime_kind: Cue,
}

impl Hud {
    fn push(&mut self, line: String) {
        let line = clean(&line);
        if line.is_empty() {
            return;
        }
        self.chat.push_back(line);
        while self.chat.len() > 12 {
            self.chat.pop_front();
        }
    }

    fn ring(&mut self, kind: Cue) {
        self.chime = self.chime.wrapping_add(1);
        self.chime_kind = kind;
    }
}

struct Book {
    dir: PathBuf,
    new_contact: Option<Invite>,
    pending: Vec<(u8, PublicId)>,
    notes: Vec<String>,
    cards: Vec<PeerCard>,
}

impl Book {
    fn home(&self) -> Home {
        home_at(&self.dir)
    }

    fn save_as(&mut self, invite: &Invite, wanted: &str) -> Option<String> {
        let home = self.home();
        let n = home.unique_contact_name(wanted).ok()?;
        home.save_contact(Contact {
            name: n.clone(),
            invite: invite.clone(),
        })
        .ok()?;
        self.notes.push(format!("Added {n} to your party."));
        Some(n)
    }

    fn on_card(&mut self, raw: &str, name: &mut String) {
        if let Some(card) = PeerCard::parse(raw) {
            if let Some(slot) = self
                .cards
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&card.name))
            {
                *slot = card;
            } else {
                self.cards.push(card);
            }
        }
        let Some(invite) = self.new_contact.clone() else {
            return;
        };
        let wanted = hero::PeerCard::parse(raw)
            .map(|p| p.name)
            .unwrap_or_else(|| "friend".into());
        if self.save_as(&invite, &wanted).is_some() {
            self.new_contact = None;
            if let Some(saved) = party_name(&self.home(), &invite.id) {
                *name = saved;
            }
        }
    }

    fn on_joined(&mut self, call: &Call, id: u8, remote: PublicId) {
        if let Some(n) = party_name(&self.home(), &remote) {
            call.set_leg_name(id, &n);
            self.notes.push(format!("{n} joined."));
        } else {
            self.pending.push((id, remote));
            self.notes.push("A new friend joined.".into());
        }
    }

    fn flush(&mut self, call: &Call) {
        let home = self.home();
        let roster = call.roster();
        self.pending.retain(|(id, remote)| {
            let Some((_, n)) = roster.iter().find(|(r, _)| r == id) else {
                return true;
            };
            if *n == format!("guest {id}") {
                return true;
            }
            let invite = Invite {
                id: *remote,
                addr: None,
                token: None,
            };
            if let Ok(u) = home.unique_contact_name(n) {
                if home
                    .save_contact(Contact {
                        name: u.clone(),
                        invite,
                    })
                    .is_ok()
                {
                    self.notes.push(format!("Added {u} to your party."));
                }
            }
            false
        });
    }

    fn finish(&mut self) {
        if let Some(invite) = self.new_contact.take() {
            let _ = self.save_as(&invite, "friend");
        }
        let home = self.home();
        for (_, remote) in self.pending.drain(..) {
            let invite = Invite {
                id: remote,
                addr: None,
                token: None,
            };
            if let Ok(u) = home.unique_contact_name("friend") {
                let _ = home.save_contact(Contact { name: u, invite });
            }
        }
    }
}

fn spend_token(home: &Home, me: &PublicId, host: Option<&mut HostSetup>, token: &[u8; 16]) {
    let _ = home.use_join_token(me, token);
    if let Some(host) = host {
        let spent = join_digest(token);
        host.tokens.retain(|c| c.digest != spent);
    }
}

fn run_live(mut inn: LiveIn<'_>, conn: Connection) -> LiveOut {
    let started = Instant::now();
    let controls = Controls::new(inn.job.settings.ptt, inn.job.settings.denoise);
    controls.muted.store(inn.line.muted, Ordering::Relaxed);
    controls
        .deafened
        .store(inn.line.deafened, Ordering::Relaxed);
    controls.talk.store(inn.line.talk, Ordering::Relaxed);
    controls
        .echo_cancel
        .store(inn.job.settings.echo_cancel, Ordering::Relaxed);
    controls.agc.store(inn.job.settings.agc, Ordering::Relaxed);
    *controls.card.lock().unwrap_or_else(|e| e.into_inner()) = Some(inn.job.card.clone());

    let (tx, rx) = mpsc::sync_channel(16);
    // A microphone that will not open does not end the call. `mic` keeps the
    // capture channel alive and retries; until then the call is receive-only.
    let mic = audio::open_input(inn.job.settings.input.as_deref(), tx);
    let save_dir = inn
        .job
        .settings
        .save_dir
        .clone()
        .unwrap_or_else(sending::transfer::default_save_dir);
    let sock = conn.socket();
    let conn = Arc::new(conn);
    let known_peer = inn.new_contact.is_none();
    let built = match start_call(&inn, conn, rx, &controls, &save_dir, &sock) {
        Ok(built) => built,
        Err(message) => {
            drop(mic);
            return stopped(End::Done(message), inn.line, inn.name);
        }
    };
    let door_thread = built.door;
    let call = built.call;
    if call.is_host() && known_peer {
        if let Some((id, _, _)) = call.safety_numbers().first() {
            call.set_leg_name(*id, &inn.name);
        }
    }
    if let Ok(mut jitter) = call.jitter.lock() {
        jitter.silence_output = inn.line.deafened;
    }
    // Same for the speaker: the call stays up send-only, with a note that
    // names the device, instead of closing the circle.
    let speaker = audio::open_output(inn.job.settings.output.as_deref(), call.jitter.clone());

    let mut book = Book {
        dir: inn.job.home_dir.clone(),
        new_contact: inn.new_contact.take(),
        pending: Vec::new(),
        notes: Vec::new(),
        cards: Vec::new(),
    };
    let mut meters = Meters::default();
    let mut hud = Hud {
        chat: VecDeque::new(),
        offer: None,
        chime: 0,
        chime_kind: Cue::Dice,
    };
    let end = loop {
        let asked = inn.shared.leave.load(Ordering::Relaxed)
            || apply_cmds(&inn.shared.cmds, &controls, &mut inn.line, &call, &mut hud);
        if asked {
            break End::Left("You left the call.".into());
        }
        if let Ok(mut jitter) = call.jitter.lock() {
            jitter.silence_output = inn.line.deafened;
        }
        if let Some(end) = take_events(
            &call,
            &mut book,
            inn.host.as_deref_mut(),
            inn.job,
            &mut inn.name,
            &mut hud,
            &inn.shared.game_in,
        ) {
            break end;
        }
        if hud.offer.is_none() {
            if let Some((leg, offer)) = call.pending_offers().into_iter().next() {
                hud.offer = Some(Offer {
                    leg,
                    id: offer.id,
                    name: clean(&offer.name),
                    size: offer.size,
                });
            }
        }
        book.flush(&call);
        for note in mic.take_notices() {
            book.notes.push(note);
        }
        for note in speaker.take_notices() {
            book.notes.push(note);
        }
        let audio_warn = match (mic.warning(), speaker.warning()) {
            (Some(mic_warn), Some(spk_warn)) => Some(format!("{mic_warn} {spk_warn}")),
            (Some(mic_warn), None) => Some(mic_warn),
            (None, Some(spk_warn)) => Some(spk_warn),
            (None, None) => None,
        };
        meters.update(&call, &controls, &inn.name);
        publish_live(
            inn.shared,
            &LivePaint {
                call: &call,
                controls: &controls,
                line: &inn.line,
                name: &inn.name,
                meters: &meters,
                book: &book,
                hud: &hud,
                job: inn.job,
                elapsed: started.elapsed(),
                audio_warn,
            },
        );
        thread::sleep(Duration::from_millis(40));
    };

    book.finish();
    let (reward, leveled) = bank_xp(inn.job, started.elapsed(), inn.rejoined);
    drop(mic);
    drop(speaker);
    close_call(call, door_thread);
    LiveOut {
        end,
        line: inn.line,
        name: inn.name,
        reward,
        leveled,
    }
}

/// Drop the audio devices before calling this. `hang_up` tells the door to
/// stop, then this waits for that thread so the listen port can be reused.
fn close_call(call: Call, door: Option<JoinHandle<()>>) {
    call.hang_up();
    if let Some(t) = door {
        let _ = t.join();
    }
}

struct Built {
    call: Call,
    door: Option<JoinHandle<()>>,
}

fn start_call(
    inn: &LiveIn<'_>,
    conn: Arc<Connection>,
    rx: Receiver<Vec<f32>>,
    controls: &Arc<Controls>,
    save_dir: &Path,
    sock: &Arc<std::net::UdpSocket>,
) -> Result<Built, String> {
    let bye = conn.clone();
    match &inn.host {
        Some(host) => {
            let (hub, joins) = match sending_proto::session::Hub::start(sock.clone()) {
                Ok(v) => v,
                Err(e) => {
                    let _ = bye.send_bye();
                    return Err(format!("Could not keep the line open: {e}"));
                }
            };
            let call = match Call::start_hosted(
                hub,
                conn,
                rx,
                controls.clone(),
                inn.job.settings.bitrate,
                inn.job.settings.jitter,
                save_dir.to_path_buf(),
                inn.job.hero_name.clone(),
            ) {
                Ok(call) => call,
                Err(e) => {
                    let _ = bye.send_bye();
                    return Err(format!("Could not start the call: {e}"));
                }
            };
            let Some(door) = call.door() else {
                call.hang_up();
                return Err("Could not keep the door open.".into());
            };
            let fresh = inn.shared.fresh.clone();
            match spawn_door(
                controls.clone(),
                (*host).clone(),
                sock.clone(),
                joins,
                door,
                fresh,
            ) {
                Ok(handle) => Ok(Built {
                    call,
                    door: Some(handle),
                }),
                Err(e) => {
                    call.hang_up();
                    Err(e)
                }
            }
        }
        None => match Call::start(
            conn,
            rx,
            controls.clone(),
            inn.job.settings.bitrate,
            inn.job.settings.jitter,
            save_dir.to_path_buf(),
        ) {
            Ok(call) => Ok(Built { call, door: None }),
            Err(e) => {
                let _ = bye.send_bye();
                Err(format!("Could not start the call: {e}"))
            }
        },
    }
}

fn spawn_door(
    ctl: Arc<Controls>,
    host: HostSetup,
    sock: Arc<std::net::UdpSocket>,
    joins: Handshakes,
    door: Door,
    fresh: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("door".into())
        .spawn(move || door_loop(ctl, host, sock, joins, door, fresh))
        .map_err(|e| format!("Could not wait for more people: {e}"))
}

fn door_loop(
    ctl: Arc<Controls>,
    host: HostSetup,
    sock: Arc<std::net::UdpSocket>,
    joins: Handshakes,
    door: Door,
    fresh: Arc<AtomicBool>,
) {
    let mut tokens = host.tokens.clone();
    // `halt` ends one accept: for a hang-up, or to take a new join code.
    let halt = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (halt, done, ctl, fresh) = (halt.clone(), done.clone(), ctl.clone(), fresh.clone());
        thread::Builder::new()
            .name("door-watch".into())
            .spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    if ctl.stop.load(Ordering::Relaxed) || fresh.load(Ordering::Relaxed) {
                        halt.store(true, Ordering::Relaxed);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            })
            .ok()
    };
    while !ctl.stop.load(Ordering::Relaxed) {
        if fresh.swap(false, Ordering::Relaxed) {
            if let Some(dir) = &host.party_dir {
                if let Ok(codes) = home_at(dir).join_codes(&host.me.public) {
                    tokens = codes;
                }
            }
        }
        halt.store(false, Ordering::Relaxed);
        let stop: &AtomicBool = if watcher.is_some() { &halt } else { &ctl.stop };
        match Connection::accept_queued_by(
            sock.clone(),
            &joins,
            &host.me,
            &|k| host.may_join(k),
            &digests_of(&tokens),
            host.rooms(&tokens),
            None,
            stop,
        ) {
            Ok(conn) => {
                if let Some(token) = conn.joined_with {
                    let spent = join_digest(&token);
                    tokens.retain(|c| c.digest != spent);
                }
                let who = conn.remote;
                if door.admit(conn).is_ok() {
                    host.remember(who);
                }
            }
            Err(_) if fresh.load(Ordering::Relaxed) => {}
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
    done.store(true, Ordering::Relaxed);
    if let Some(w) = watcher {
        let _ = w.join();
    }
}

/// Apply mute, sound, and talk. A leave, cancel, or shutdown returns true
/// and is not treated as a dropped line (that would redial).
fn apply_cmds(
    cmds: &Receiver<Cmd>,
    controls: &Controls,
    line: &mut Line,
    call: &Call,
    hud: &mut Hud,
) -> bool {
    let mut leave = false;
    while let Ok(cmd) = cmds.try_recv() {
        match cmd {
            Cmd::Mute(on) => {
                controls.muted.store(on, Ordering::Relaxed);
                line.muted = on;
            }
            Cmd::Deafen(on) => {
                controls.deafened.store(on, Ordering::Relaxed);
                line.deafened = on;
            }
            Cmd::Talk(on) => {
                controls.talk.store(on, Ordering::Relaxed);
                line.talk = on;
            }
            Cmd::Say(text) => {
                if call.send_text(&text).is_err() {
                    hud.push(format!("(only on this screen: {text})"));
                } else {
                    hud.push(text);
                }
            }
            Cmd::Game(text) => {
                let _ = call.send_text(&text);
            }
            Cmd::SaveTo(dir) => call.set_save_dir(dir),
            Cmd::SendFile(path) => {
                let name = path
                    .file_name()
                    .map(|n| clean(&n.to_string_lossy()))
                    .unwrap_or_default();
                match call.send_file(&path) {
                    Ok(0) => hud.push("Nobody is at the table to take a file yet.".into()),
                    Ok(_) => hud.push(format!("Offering {name}.")),
                    Err(e) => hud.push(format!("Couldn't share {name}: {e}")),
                }
            }
            Cmd::Accept { leg, id } => {
                let saved = if call.accept_file(leg, id).is_ok() {
                    hud.offer.take_if(|o| o.leg == leg && o.id == id)
                } else {
                    None
                };
                if let Some(o) = saved {
                    hud.push(format!("Saving {}.", o.name));
                }
            }
            Cmd::Decline { leg, id } => {
                let _ = call.cancel_file(leg, id);
                if let Some(o) = hud.offer.take_if(|o| o.leg == leg && o.id == id) {
                    hud.push(format!("Declined {}.", o.name));
                }
            }
            Cmd::Leave | Cmd::Cancel | Cmd::Shutdown => leave = true,
            Cmd::Start(_) => {}
        }
    }
    leave
}

fn take_events(
    call: &Call,
    book: &mut Book,
    mut host: Option<&mut HostSetup>,
    job: &Job,
    name: &mut String,
    hud: &mut Hud,
    game_in: &Mutex<VecDeque<String>>,
) -> Option<End> {
    let home = home_at(&job.home_dir);
    while let Ok(ev) = call.events.try_recv() {
        match ev {
            CallEvent::Text(text) | CallEvent::GroupText { text, .. }
                if crate::quest::wire::is_quest_text(&text) =>
            {
                let mut inbox = game_in.lock().unwrap_or_else(|e| e.into_inner());
                if inbox.len() < 256 {
                    inbox.push_back(text);
                }
            }
            CallEvent::Text(text) => hud.push(text),
            CallEvent::GroupText { from, text } => {
                hud.push(format!("{}: {}", clean(&from), clean(&text)));
            }
            CallEvent::Card(raw) => book.on_card(&raw, name),
            CallEvent::Joined { id, remote, code } => {
                if let Some(token) = code {
                    spend_token(&home, &job.me.public, host.as_deref_mut(), &token);
                }
                book.on_joined(call, id, remote);
            }
            CallEvent::Left { name: who, reason } => {
                book.notes.push(format!("{} left ({reason}).", clean(&who)));
            }
            CallEvent::PeerHungUp => return Some(End::Done(format!("{name} ended the call."))),
            CallEvent::TimedOut => return Some(End::Lost),
            CallEvent::Error(e) => return Some(End::Done(format!("The call broke: {e}"))),
            CallEvent::FileOffered {
                leg,
                id,
                name: file,
                size,
            } => {
                let same = hud
                    .offer
                    .as_ref()
                    .is_some_and(|o| o.leg == leg && o.id == id);
                if hud.offer.is_none() || same {
                    hud.offer = Some(Offer {
                        leg,
                        id,
                        name: clean(&file),
                        size,
                    });
                }
                if !same {
                    hud.ring(Cue::Offer);
                }
            }
            CallEvent::FileReceived { name: file, .. } => {
                hud.push(format!("Saved {}.", clean(&file)));
            }
            CallEvent::FileSent { name: file } => {
                hud.push(format!("Sent {}.", clean(&file)));
            }
            CallEvent::FileFailed {
                name: file, reason, ..
            } => {
                hud.push(format!("{}: {}", clean(&file), clean(&reason)));
            }
        }
    }
    None
}

struct Meters {
    mic: f32,
    speaker: f32,
    people: Vec<PersonLevel>,
    remote_voices: usize,
    roster_len: usize,
}

impl Default for Meters {
    fn default() -> Self {
        Meters {
            mic: 0.0,
            speaker: 0.0,
            people: Vec::new(),
            remote_voices: 0,
            roster_len: 0,
        }
    }
}

impl Meters {
    fn update(&mut self, call: &Call, controls: &Controls, peer: &str) {
        let (level, levels) = match call.jitter.lock() {
            Ok(j) => (j.level, j.levels()),
            Err(e) => {
                let j = e.into_inner();
                (j.level, j.levels())
            }
        };
        let raw_mic = controls.mic_level();
        self.mic = state::glide(self.mic, raw_mic);
        self.speaker = state::glide(self.speaker, level);
        self.remote_voices = levels.len();
        let roster = call.roster();
        self.roster_len = roster.len();
        let raw = state::people_meters(&roster, &levels, call.my_id(), raw_mic, peer, level);
        let prev: Vec<(bool, String, f32)> = self
            .people
            .iter()
            .map(|p| (p.me, p.name.clone(), p.level))
            .collect();
        self.people = raw
            .into_iter()
            .map(|p| {
                let old = prev
                    .iter()
                    .find(|q| q.0 == p.me && q.1 == p.name)
                    .map(|q| q.2)
                    .unwrap_or(0.0);
                PersonLevel {
                    level: state::glide(old, p.level),
                    ..p
                }
            })
            .collect();
    }
}

fn route_line(conn: &Connection) -> String {
    if conn.is_punched() {
        "DIRECT, punched through".into()
    } else if conn.is_relayed() {
        "RELAY".into()
    } else {
        "DIRECT".into()
    }
}

fn safety_line(call: &Call) -> String {
    let nums = call.safety_numbers();
    match nums.as_slice() {
        [] => String::new(),
        [one] => one.2.clone(),
        many => many
            .iter()
            .map(|(_, name, sn)| format!("{}: {sn}", clean(name)))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

struct LivePaint<'a> {
    call: &'a Call,
    controls: &'a Controls,
    line: &'a Line,
    name: &'a str,
    meters: &'a Meters,
    book: &'a Book,
    hud: &'a Hud,
    job: &'a Job,
    elapsed: Duration,
    /// Set while the microphone or speaker cannot open. Shown in place of
    /// the latest note so it stays on screen until the device recovers.
    audio_warn: Option<String>,
}

fn publish_live(shared: &Shared, view: &LivePaint<'_>) {
    let flags = CallFlags {
        muted: view.line.muted,
        deafened: view.line.deafened,
        ptt: view.controls.ptt_mode.load(Ordering::Relaxed),
        talk: view.line.talk,
        transmitting: view.controls.transmitting.load(Ordering::Relaxed),
    };
    let note = view
        .audio_warn
        .clone()
        .unwrap_or_else(|| view.book.notes.last().cloned().unwrap_or_default());
    let route = route_line(&view.call.conn);
    let known: Vec<state::KnownFace> = view
        .book
        .cards
        .iter()
        .map(|c| state::KnownFace {
            name: c.name.clone(),
            blurb: c.blurb(),
            sigil: hero::mark_for(&c.name),
            ink: hero::class_ink(c.class),
        })
        .collect();
    let me = state::MeLook {
        name: view.job.hero_name.clone(),
        blurb: view.job.blurb.clone(),
        sigil: view.job.sigil,
        ink: view.job.ink,
    };
    let faces = state::party_faces(&view.meters.people, &known, &me);
    let transfers = view
        .call
        .file_progress()
        .iter()
        .map(transfer_line)
        .collect::<Vec<_>>();
    let mut snap = lock_snap(&shared.snap);
    snap.screen = Screen::Live;
    snap.headline = state::headline(&flags).into();
    snap.flavor = state::flavor(&flags).into();
    snap.detail = format!("{} · {route} · {}", view.name, state::clock(view.elapsed));
    snap.with = view.name.to_string();
    snap.hosting = view.call.is_host();
    snap.tech.clear();
    snap.note = note;
    snap.mic = view.meters.mic;
    snap.speaker = view.meters.speaker;
    snap.people = view.meters.people.clone();
    snap.faces = faces;
    snap.chat = view.hud.chat.iter().cloned().collect();
    snap.offer = view.hud.offer.clone();
    snap.transfers = transfers;
    snap.chime = view.hud.chime;
    snap.chime_kind = view.hud.chime_kind;
    snap.route = route;
    snap.safety = safety_line(view.call);
    snap.muted = view.line.muted;
    snap.deafened = view.line.deafened;
    snap.ptt = flags.ptt;
    snap.echo = view.controls.echo_cancel.load(Ordering::Relaxed);
    snap.denoise = view.controls.denoise.load(Ordering::Relaxed);
    snap.agc = view.controls.agc.load(Ordering::Relaxed);
    snap.elapsed = view.elapsed;
    snap.show_people = state::show_people(view.meters.roster_len, view.meters.remote_voices);
}

fn transfer_line(p: &Progress) -> Transfer {
    let outgoing = matches!(p.dir, transfer::Direction::Up);
    let words = match p.phase {
        transfer::Phase::Preparing => "Getting it ready".to_string(),
        transfer::Phase::Offered if outgoing => "Waiting for a yes".to_string(),
        transfer::Phase::Offered => "Waiting for you".to_string(),
        transfer::Phase::Verifying => "Checking it arrived whole".to_string(),
        transfer::Phase::Moving => format!(
            "{} of {}",
            transfer::human_size(p.done_bytes),
            transfer::human_size(p.size)
        ),
    };
    Transfer {
        name: clean(&p.name),
        outgoing,
        done: if p.size == 0 {
            0.0
        } else {
            (p.done_bytes as f64 / p.size as f64).clamp(0.0, 1.0) as f32
        },
        words,
    }
}

fn bank_xp(job: &Job, elapsed: Duration, rejoined: bool) -> (String, bool) {
    if !job.have_hero {
        return (String::new(), false);
    }
    let home = home_at(&job.home_dir);
    let Ok(Some(mut hero)) = Hero::load(&home.sheet_path()) else {
        return (String::new(), false);
    };
    if !hero.is_complete() {
        return (String::new(), false);
    }
    let reward = if rejoined {
        hero.award_more(elapsed.as_secs())
    } else {
        hero.award(elapsed.as_secs(), job.roll)
    };
    let _ = sending::config::write_private(&home.sheet_path(), &hero.to_file_string());
    let leveled = reward.new_level > reward.old_level;
    let line = if leveled {
        format!("Level {}!  +{} XP", reward.new_level, reward.xp)
    } else if reward.xp > 0 {
        format!("+{} XP", reward.xp)
    } else {
        String::new()
    };
    (line, leveled)
}
