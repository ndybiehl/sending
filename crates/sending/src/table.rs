//! The game table: the tavern (home screen), casting and attuning, the call
//! screen, and the reward screen afterwards.
//!
//! Security notes for this file:
//! - Everything from the peer (card, chat) is scrubbed with `tui::clean` /
//!   `hero::PeerCard::parse` before it is drawn.
//! - The safety number is always shown as digits; the runes beside it are
//!   decoration derived from the same digits.
//! - The opening d20 is rolled *after* the call is up and only changes text.

use crate::call::{Call, CallEvent, Controls};
use crate::codec::DEFAULT_BITRATE;
use crate::config::{Contact, Home, JoinCode};
use crate::creation::{draw_backdrop, panel, show_sheet};
use crate::hero::{self, runes, Dice, Hero, OsDice, PeerCard};
use crate::portmap;
use crate::tui::*;
use crate::{audio, APP_NAME};
use anyhow::{bail, Context, Result};
use crossterm::event::{KeyCode, KeyEventKind};
use sending_proto::identity::{join_digest, safety_number, Identity, Invite, PublicId};
use sending_proto::relay::{join_room, room_id};
use sending_proto::session::{Connection, RelayRooms, Route};
use sending_proto::DEFAULT_PORT;
use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

/// Audio and network options for a call.
#[derive(Clone)]
pub struct CallSettings {
    pub ptt: bool,
    /// The key you hold to talk in push-to-talk mode.
    pub ptt_key: KeyCode,
    pub input: Option<String>,
    pub output: Option<String>,
    pub denoise: bool,
    pub bitrate: i32,
    pub jitter: usize,
    pub relay: Option<String>,
    /// Send your character card to the person you're talking to.
    pub share_card: bool,
    /// Where accepted files are saved (default: your Downloads folder).
    pub save_dir: Option<std::path::PathBuf>,
    /// Start the call silenced (muted); press `m` to speak.
    pub start_muted: bool,
    /// Start with sound off (you don't hear them); press `s` to listen.
    pub start_deafened: bool,
    /// Cancel speaker echo so the call works without headphones.
    pub echo_cancel: bool,
    /// Bring a quiet microphone up, and keep a loud one from clipping.
    pub agc: bool,
    /// While waiting for a call, ask the router (NAT-PMP / UPnP) to forward the port.
    pub open_router_port: bool,
}

impl Default for CallSettings {
    fn default() -> Self {
        CallSettings {
            ptt: true,
            ptt_key: KeyCode::Char(' '),
            input: None,
            output: None,
            denoise: true,
            bitrate: DEFAULT_BITRATE,
            jitter: 3,
            relay: None,
            share_card: true,
            save_dir: None,
            start_muted: true,
            start_deafened: true,
            echo_cancel: true,
            agc: true,
            open_router_port: true,
        }
    }
}

pub fn resolve(addr: &str, default_port: u16) -> Result<SocketAddr> {
    if let Ok(mut a) = addr.to_socket_addrs() {
        if let Some(a) = a.next() {
            return Ok(a);
        }
    }
    format!("{addr}:{default_port}")
        .to_socket_addrs()?
        .next()
        .with_context(|| format!("can't resolve {addr}"))
}

/// A dual-stack socket needs IPv4 targets as v4-mapped addresses.
pub fn map_for(sock: &UdpSocket, a: SocketAddr) -> SocketAddr {
    match (sock.local_addr(), a) {
        (Ok(SocketAddr::V6(_)), SocketAddr::V4(v4)) => {
            SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port())
        }
        _ => a,
    }
}

pub fn bind(port: u16) -> Result<Arc<UdpSocket>> {
    // `::` first, and dual-stack on Windows too (IPv4-mapped). Fall back to
    // IPv4 only when this machine has no IPv6 socket.
    match sending_proto::bind_udp(("::", port))
        .or_else(|_| sending_proto::bind_udp(("0.0.0.0", port)))
    {
        Ok(s) => Ok(Arc::new(s)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => bail!(
            "UDP port {port} is already in use: is {APP_NAME} already attuned in another \
             window? (Or pick another port with --port.)"
        ),
        Err(e) => Err(anyhow::Error::new(e).context(format!("opening UDP port {port}"))),
    }
}

/// This machine's LAN address, found by asking the OS which interface it
/// would route through. `connect` on UDP sends nothing.
pub fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET-1: never actually contacted
    Some(s.local_addr().ok()?.ip())
}

/// This machine's Tailscale address, if Tailscale is running. Asks the OS
/// which interface would reach Tailscale's own service address; nothing is
/// sent.
pub fn tailscale_ip() -> Option<std::net::Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("100.100.100.100:53").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip)
            if ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]) =>
        {
            Some(ip)
        }
        _ => None,
    }
}

/// Every address a friend might reach this computer on, for an invite:
/// the public one the router opened (if any), Tailscale, and the home network.
pub fn my_addresses(port: u16, public: Option<std::net::SocketAddrV4>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = public.filter(|p| portmap::is_public(*p.ip())) {
        out.push(p.to_string());
    }
    if let Some(t) = tailscale_ip() {
        out.push(SocketAddr::from((t, port)).to_string());
    }
    if let Some(l) = lan_ip().filter(|ip| !ip.is_loopback()) {
        let a = SocketAddr::new(l, port).to_string();
        if !out.contains(&a) {
            out.push(a);
        }
    }
    out
}

/// Fill in preferences saved in your config folder (push-to-talk key).
pub fn apply_prefs(home: &Home, settings: &mut CallSettings) {
    if let Some(k) = home.ptt_key().as_deref().and_then(parse_key) {
        settings.ptt_key = k;
    }
}

/// Which relay to use: the one given for this call, else the one in their
/// invite, else your own default (`sending relay host:port`).
fn relay_for(settings: &CallSettings, home: &Home, invite: Option<&Invite>) -> Option<String> {
    settings
        .relay
        .clone()
        .or_else(|| invite.and_then(Invite::relay))
        .or_else(|| home.default_relay().ok().flatten())
}

/// Addresses for an invite, plus `relay=host:port` if you have a relay.
pub fn invite_addresses(
    home: &Home,
    port: u16,
    public: Option<std::net::SocketAddrV4>,
) -> Vec<String> {
    let mut a = my_addresses(port, public);
    if let Ok(Some(r)) = home.default_relay() {
        a.push(format!("relay={r}"));
    }
    a
}

/// DIRECT or RELAY. A punched call is direct again; the detail says how.
fn path_word(conn: &Connection) -> &'static str {
    if conn.is_relayed() {
        "RELAY"
    } else {
        "DIRECT"
    }
}

/// How the call is travelling, in words, under the headline.
fn route_label(conn: &Connection) -> String {
    if conn.is_punched() {
        "punched through the relay".into()
    } else if conn.is_relayed() {
        "via the relay, still trying for a direct path".into()
    } else {
        format!("to {}", shown_addr(conn.peer_addr()))
    }
}

/// Fast attack, slower release, so a level bar eases instead of jumping.
fn glide(shown: f32, target: f32) -> f32 {
    let target = target.clamp(0.0, 1.0);
    let k = if target > shown { 0.55 } else { 0.30 };
    let n = shown + (target - shown) * k;
    if (n - target).abs() < 0.004 {
        target
    } else {
        n
    }
}

const SPIN: [char; 8] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧'];

fn spin(tick: u64) -> char {
    SPIN[(tick as usize / 2) % SPIN.len()]
}

fn tick_of(d: Duration) -> u64 {
    (d.as_millis() / 80) as u64
}

/// Attune / cast / reconnect panel. The headline is the letter-spaced state,
/// and the next line says the phase, the seconds, and that the call is
/// encrypted once it connects.
fn draw_wait(c: &mut Canvas, title: &str, lines: &[String], note: Option<&str>, elapsed: Duration) {
    draw_backdrop(c);
    let inner = 70u16
        .min(c.w.saturating_sub(2))
        .max(20)
        .saturating_sub(6)
        .max(1) as usize;
    let text_rows: u16 = lines
        .iter()
        .map(String::as_str)
        .chain(note)
        .map(|l| Canvas::wrap(l, inner).len() as u16)
        .sum();
    let (x, y, w) = panel(c, 70, (text_rows + 12).max(16), title);
    let mut row = y;
    let (word, phase) = phase_headline(title);
    c.center_in(x, w, row, &word, Style::bold(GOLD));
    row += 1;
    c.center_in(
        x,
        w,
        row,
        &format!(
            "{phase}  ·  {}s  ·  ENCRYPTED once connected  {}",
            elapsed.as_secs(),
            spin(tick_of(elapsed))
        ),
        Style::fg(INK),
    );
    row += 2;
    for l in lines {
        row += c.para(x, row, w, l, Style::fg(PARCHMENT));
    }
    if let Some(e) = note {
        row += c.para(x, row, w, e, Style::fg(DIM));
    }
    let t = elapsed.as_millis() as usize / 120;
    let ring: String = (0..12)
        .map(|i| "ᚠᚢᚦᚨᚱᚲᚷᚹᚺᚾᛁᛃ".chars().nth((i + t) % 12).unwrap())
        .collect();
    c.center_in(x, w, row + 1, &ring, Style::bold(ARCANE));
    c.buttons(
        x,
        (row + 3).max(y + 11),
        w,
        &[("Esc", "break off", KeyCode::Esc)],
    );
}

/// Big state word (letter-spaced so it reads larger) and a short phase label.
fn phase_headline(title: &str) -> (String, &'static str) {
    let (word, phase) = match title {
        "ATTUNED" => ("ATTUNING", "WAITING"),
        "CASTING SENDING" => ("CASTING", "CALLING"),
        "RECONNECTING" => ("RECONNECTING", "CALLING BACK"),
        other => (other, "WAITING"),
    };
    let big: String = word.chars().flat_map(|ch| [ch, ' ']).collect();
    (big.trim_end().to_string(), phase)
}

/// Percent that matches an eighth-block meter (perceptual, square-root).
fn level_pct(v: f32) -> u32 {
    (v.clamp(0.0, 1.0).sqrt() * 100.0).round() as u32
}

/// A path for showing: under your home folder it starts with `~`.
fn tilde(p: &std::path::Path) -> String {
    let shown = p.display().to_string();
    match dirs::home_dir().map(|h| h.display().to_string()) {
        Some(h) if !h.is_empty() && shown.starts_with(&h) => format!("~{}", &shown[h.len()..]),
        _ => shown,
    }
}

/// An address as people write it: IPv4 without the `::ffff:` that a
/// dual-stack socket reports.
fn shown_addr(a: SocketAddr) -> String {
    match a {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::from((v4, v6.port())).to_string(),
            None => a.to_string(),
        },
        v4 => v4.to_string(),
    }
}

/// The one line a friend runs to install Sending (Mac or Linux).
pub const INSTALL_CMD: &str =
    "curl -fsSL https://raw.githubusercontent.com/ndybiehl/sending/main/install.sh | sh";

/// A ready-to-send message: install line plus a fresh one-time join code.
pub fn join_message(code: &str) -> String {
    format!("1) Install Sending (Mac or Linux):\n   {INSTALL_CMD}\n2) Join me:\n   {APP_NAME} join '{code}'")
}

// ------------------------------------------------------------- tavern ---

pub enum TavernAction {
    Cast(String),
    Attune,
    Quit,
}

pub fn tavern(
    term: &mut Term,
    home: &Home,
    me: &Identity,
    hero: &Hero,
    flash: &mut Option<String>,
) -> Result<TavernAction> {
    let mut sel = 0usize;
    let mut tick = 0u64;
    loop {
        tick += 1;
        let party = home.contacts()?;
        if sel >= party.len() {
            sel = party.len().saturating_sub(1);
        }
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        draw_tavern(&mut c, me, hero, &party, sel, flash.as_deref(), tick);
        term.present(c)?;
        let Some(input) = term.input(Duration::from_millis(150))? else {
            continue;
        };
        if input == Input::Resize {
            term.invalidate();
            continue;
        }
        if input == Input::Quit {
            return Ok(TavernAction::Quit);
        }
        if let Input::Row(r) = input {
            let r = r as usize;
            if r < party.len() {
                if r == sel {
                    return Ok(TavernAction::Cast(party[sel].name.clone()));
                }
                sel = r;
            }
            continue;
        }
        let Some(key) = pressed(&input) else { continue };
        *flash = None;
        match key {
            KeyCode::Up | KeyCode::Char('k') if !party.is_empty() => {
                sel = (sel + party.len() - 1) % party.len()
            }
            KeyCode::Down | KeyCode::Char('j') if !party.is_empty() => {
                sel = (sel + 1) % party.len()
            }
            KeyCode::Enter if !party.is_empty() => {
                return Ok(TavernAction::Cast(party[sel].name.clone()))
            }
            KeyCode::Char('a') => return Ok(TavernAction::Attune),
            KeyCode::Char('i') | KeyCode::Char('s') => {
                if invite_friend(term, home, me)? {
                    return Ok(TavernAction::Attune);
                }
            }
            KeyCode::Char('r') => {
                if let Some(msg) = recruit(term, home, me)? {
                    *flash = Some(msg);
                }
            }
            KeyCode::Char('c') => show_sheet(term, hero, "Press any key to return.")?,
            KeyCode::Char('q') | KeyCode::Esc => return Ok(TavernAction::Quit),
            _ => {}
        }
    }
}

fn draw_tavern(
    c: &mut Canvas,
    me: &Identity,
    hero: &Hero,
    party: &[Contact],
    sel: usize,
    flash: Option<&str>,
    tick: u64,
) {
    let w = c.w.min(96);
    let x0 = c.w.saturating_sub(w) / 2;
    draw_band(
        c,
        &Band {
            x: x0,
            y: 0,
            w,
            h: 3,
            title: "THE WHISPERING TAVERN",
            right: &spin(tick).to_string(),
            detail: "cast a Sending, or press a to attune and wait",
        },
    );

    // Left: you.
    let lw = 38u16.min(w / 2);
    let top = 3u16;
    let h = c.h.saturating_sub(top + 3).clamp(10, 18);
    c.frame(x0, top, lw, h, "YOU", Style::fg(GOLD));
    let color = TIER_COLORS[hero::tier(hero.level())];
    let ix = x0 + 2;
    c.text(ix, top + 1, &hero.name, Style::bold(color));
    c.text(
        ix,
        top + 2,
        &format!(
            "{} {} {}",
            hero.ancestry.name(),
            hero.class.name(),
            hero.level()
        ),
        Style::fg(PARCHMENT),
    );
    c.text(ix, top + 3, hero.title(), Style::fg(color));
    for (i, l) in hero.class.portrait().iter().enumerate() {
        c.text(ix + 1, top + 5 + i as u16, l, Style::fg(color));
    }
    for (i, (abbr, score)) in hero::ABILITIES.iter().zip(hero.scores()).enumerate() {
        let row = top + 5 + i as u16;
        c.text(
            ix + 14,
            row,
            &format!("{abbr} {score:>2} {}", hero::signed(hero::modifier(score))),
            Style::fg(INK),
        );
    }
    c.text(
        ix,
        top + 12,
        &format!("HP {}  AC {}  XP {}", hero.hp(), hero.ac(), hero.xp),
        Style::fg(INK),
    );
    c.text(
        ix,
        top + 13,
        &format!("ID {}", me.public.short()),
        Style::fg(DIM),
    );

    // Right: party.
    let rx = x0 + lw + 1;
    let rw = w.saturating_sub(lw + 1);
    c.frame(rx, top, rw, h, "YOUR PARTY", Style::fg(GOLD));
    if party.is_empty() {
        c.para(
            rx + 2,
            top + 2,
            rw.saturating_sub(4),
            "Your party is empty. Press i to invite a friend: you get two lines to send \
             them, and they join you with one command.",
            Style::fg(PARCHMENT),
        );
    }
    for (i, p) in party.iter().enumerate().take(h.saturating_sub(2) as usize) {
        let row = top + 1 + i as u16;
        let selected = i == sel;
        let style = if selected {
            Style::bold(GOLD)
        } else {
            Style::fg(INK)
        };
        c.text(rx + 2, row, if selected { "▶ " } else { "  " }, style);
        c.text(rx + 4, row, &p.name, style);
        c.hit(rx + 1, row, rw.saturating_sub(2), 1, Hit::Row(i as u16));
        let reach = if p.invite.addr.is_some() {
            "can be reached"
        } else {
            "calls you"
        };
        c.text(
            rx + rw.saturating_sub(18),
            row,
            reach,
            Style::fg(if p.invite.addr.is_some() {
                EMERALD
            } else {
                DIM
            }),
        );
    }

    let fy = top + h + 1;
    if let Some(f) = flash {
        c.center(fy - 1, f, Style::bold(EMBER));
    }
    c.buttons_centered(
        fy,
        &[
            ("Enter", "cast Sending", KeyCode::Enter),
            ("a", "attune (wait)", KeyCode::Char('a')),
            ("i", "invite a friend", KeyCode::Char('i')),
            ("r", "recruit", KeyCode::Char('r')),
        ],
    );
    c.buttons_centered(
        fy + 1,
        &[
            ("c", "character sheet", KeyCode::Char('c')),
            ("q", "leave the tavern", KeyCode::Char('q')),
        ],
    );
    c.center(
        fy + 2,
        "Click a friend to choose them; click again to cast.",
        Style::fg(DIM),
    );
}

/// The "invite a friend" screen. Issues a one-time join code and shows the
/// two lines to send. Returns true if the user wants to start waiting now.
fn invite_friend(term: &mut Term, home: &Home, me: &Identity) -> Result<bool> {
    let token = home.new_join_token(&me.public)?;
    // Ask the router to open the port while this screen is up, to learn
    // whether a public address can go in the code.
    let router = portmap::open_in_background(DEFAULT_PORT);
    let mut note = String::new();
    loop {
        let status = router.status.lock().unwrap().clone();
        let public = match &status {
            portmap::Status::Open(o) if !o.behind_cgnat() => o.public,
            _ => None,
        };
        let addrs = invite_addresses(home, DEFAULT_PORT, public);
        let code = Invite {
            id: me.public,
            addr: (!addrs.is_empty()).then(|| addrs.join(",")),
            token: Some(token),
        }
        .encode();
        let message = join_message(&code);

        let mut c = term.canvas();
        draw_backdrop(&mut c);
        let (x, y, w) = panel(&mut c, 96, 26, "INVITE A FRIEND");
        let mut row = y;
        row += c.para(
            x,
            row,
            w,
            "Send your friend these two lines (press y to copy them). They paste each one \
             into a terminal on their Mac or Linux computer.",
            Style::fg(PARCHMENT),
        ) + 1;
        c.text(x, row, "1  Install:", Style::bold(GOLD));
        row += 1;
        row += c.para(x + 3, row, w - 3, INSTALL_CMD, Style::fg(INK));
        row += 1;
        c.text(x, row, "2  Join you:", Style::bold(GOLD));
        row += 1;
        row += c.para(
            x + 3,
            row,
            w - 3,
            &format!("{APP_NAME} join '{code}'"),
            Style::fg(INK),
        ) + 1;
        row += c.para(
            x,
            row,
            w,
            "Then press a here and wait. When they run line 2 you are connected, and each \
             of you is added to the other's party automatically.",
            Style::fg(PARCHMENT),
        ) + 1;
        row += c.para(
            x,
            row,
            w,
            "The join code works once, within 7 days. Send it privately (Signal, text): \
             whoever has it can call you that one time.",
            Style::fg(EMBER),
        ) + 1;
        let reach = match &status {
            portmap::Status::Trying => "Checking your router...".to_string(),
            portmap::Status::Open(o) if o.behind_cgnat() => {
                "Internet: your provider shares your address (CGNAT), so friends elsewhere \
                 need Tailscale or a relay."
                    .to_string()
            }
            portmap::Status::Open(o) => format!(
                "Internet: your router opened the port ({}), so friends anywhere can reach you.",
                o.method.name()
            ),
            portmap::Status::Failed(_) => {
                "Internet: your router would not open a port \
                 automatically. Same Wi-Fi and Tailscale still work; see the manual for other ways."
                    .to_string()
            }
        };
        let tail = if tailscale_ip().is_some() {
            " Tailscale: yes."
        } else {
            ""
        };
        row += c.para(x, row, w, &format!("{reach}{tail}"), Style::fg(DIM)) + 1;
        c.text(x, row, &note, Style::fg(EMERALD));
        c.buttons(
            x,
            row + 1,
            w,
            &[
                ("y", "copy both lines", KeyCode::Char('y')),
                ("a", "wait for them now", KeyCode::Char('a')),
                ("Esc", "back", KeyCode::Esc),
            ],
        );
        term.present(c)?;
        match term.input(Duration::from_millis(250))? {
            Some(Input::Resize) => term.invalidate(),
            Some(Input::Quit) => return Ok(false),
            Some(i) => match pressed(&i) {
                Some(KeyCode::Char('y')) => {
                    note = if copy_to_clipboard(&message) {
                        "Copied. Paste it into a message to your friend.".into()
                    } else {
                        "Couldn't reach a clipboard; hold Option (Mac) or Shift (Linux) and drag to select the text.".into()
                    }
                }
                Some(KeyCode::Char('a')) => return Ok(true),
                Some(KeyCode::Esc) | Some(KeyCode::Char('q')) => return Ok(false),
                _ => {}
            },
            None => {}
        }
    }
}

fn copy_to_clipboard(s: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tools: &[(&str, &[&str])] = &[
        ("pbcopy", &[]),
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
    ];
    for (cmd, args) in tools {
        if let Ok(mut child) = Command::new(cmd)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(s.as_bytes());
            }
            if child.wait().is_ok_and(|st| st.success()) {
                return true;
            }
        }
    }
    false
}

fn valid_contact_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

/// Add a friend from their sigil. Returns a message for the tavern.
fn recruit(term: &mut Term, home: &Home, me: &Identity) -> Result<Option<String>> {
    let mut sigil = Field::new(300);
    let mut name = Field::new(16);
    let mut parsed: Option<Invite> = None;
    let mut err = String::new();
    let mut tick = 0;
    loop {
        tick += 1;
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        let (x, y, w) = panel(&mut c, 78, 16, "RECRUIT A COMPANION");
        match &parsed {
            None => {
                c.para(
                    x,
                    y,
                    w,
                    "Paste your friend's sigil (it starts with `sending:`).",
                    Style::fg(PARCHMENT),
                );
                c.text(x, y + 3, "Sigil: ", Style::fg(GOLD));
                sigil.draw(&mut c, x + 7, y + 3, w - 7, tick);
            }
            Some(inv) => {
                c.text(x, y, "What will you call them?", Style::fg(PARCHMENT));
                c.text(x, y + 2, "Name: ", Style::fg(GOLD));
                name.draw(&mut c, x + 6, y + 2, w - 6, tick);
                c.text(
                    x,
                    y + 4,
                    "One word: letters, digits, - or _.",
                    Style::fg(DIM),
                );
                let sn = safety_number(&me.public, &inv.id);
                c.text(
                    x,
                    y + 6,
                    &format!("Seal  {}", runes(&sn)),
                    Style::bold(ARCANE),
                );
                c.para(x, y + 7, w, &format!("Safety number: {sn}"), Style::fg(INK));
            }
        }
        c.text(x, y + 10, &err, Style::fg(BLOOD));
        c.buttons(
            x,
            y + 12,
            w,
            &[
                ("Enter", "continue", KeyCode::Enter),
                ("Esc", "cancel", KeyCode::Esc),
            ],
        );
        term.present(c)?;
        let Some(input) = term.input(Duration::from_millis(60))? else {
            continue;
        };
        if input == Input::Quit || pressed(&input) == Some(KeyCode::Esc) {
            return Ok(None);
        }
        match &parsed {
            None => {
                if sigil.feed(&input, |c| !c.is_whitespace()) {
                    match Invite::parse(sigil.value.trim()) {
                        Ok(inv) if inv.id == me.public => {
                            err = "That is your own sigil.".into();
                        }
                        Ok(inv) => {
                            err.clear();
                            parsed = Some(inv);
                        }
                        Err(e) => err = format!("That sigil is malformed ({e})."),
                    }
                }
            }
            Some(inv) => {
                if name.feed(&input, valid_contact_char) {
                    if name.value.is_empty() {
                        err = "They need a name.".into();
                        continue;
                    }
                    home.save_contact(Contact {
                        name: name.value.clone(),
                        invite: inv.clone(),
                    })?;
                    return Ok(Some(format!(
                        "{} joined your party. Compare the safety number with them on your first call.",
                        name.value
                    )));
                }
            }
        }
    }
}

// --------------------------------------------------- casting & waiting ---

/// Show a waiting screen while `work` runs on a thread. Esc calls `cancel`
/// (if any) and returns `None`.
fn wait_screen<T: Send + 'static>(
    term: &mut Term,
    title: &str,
    lines: &[String],
    extra: &dyn Fn() -> Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<Option<T>> {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let _ = tx.send(work());
    });
    let start = Instant::now();
    loop {
        if let Ok(v) = rx.try_recv() {
            let _ = handle.join();
            return Ok(Some(v));
        }
        let mut c = term.canvas();
        let note = extra();
        draw_wait(&mut c, title, lines, note.as_deref(), start.elapsed());
        term.present(c)?;
        if let Some(i) = term.input(Duration::from_millis(80))? {
            if i == Input::Resize {
                term.invalidate();
            } else if i == Input::Quit || pressed(&i) == Some(KeyCode::Esc) {
                if let Some(c) = cancel {
                    c.store(true, Ordering::Relaxed);
                    let _ = handle.join();
                }
                return Ok(None);
            }
        }
    }
}

/// Call a party member (or a raw sigil).
pub fn cast(
    term: &mut Term,
    home: &Home,
    me: &Arc<Identity>,
    hero: &mut Hero,
    who: &str,
    port: u16,
    settings: &CallSettings,
) -> Result<String> {
    let (name, invite) = home.resolve(who)?;
    let known = home.contacts()?.iter().any(|c| c.invite.id == invite.id);
    // Joining with a one-time code: save them to the party once connected.
    let new_contact = (invite.token.is_some() && !known).then(|| invite.without_token());
    let name = name.unwrap_or_else(|| {
        if invite.token.is_some() {
            "your friend".into()
        } else {
            invite.id.short()
        }
    });
    let sock = bind(port)?;
    let targets: Vec<SocketAddr> = invite
        .socket_addrs()
        .into_iter()
        .map(|a| map_for(&sock, a))
        .collect();
    let relay_host = relay_for(settings, home, Some(&invite));
    let relay = match &relay_host {
        Some(r) => Some(Route::Relay {
            relay: map_for(&sock, resolve(r, 7601)?),
            // A join code has its own relay room; friends share a pair room.
            room: match &invite.token {
                Some(t) => join_room(&invite.id, t),
                None => room_id(&me.public, &invite.id),
            },
        }),
        None if targets.is_empty() => bail!(
            "{name}'s invite has no address; ask them to make a new one (press i in their tavern), or use --relay"
        ),
        None => None,
    };
    let me2 = Arc::clone(me);
    let id = invite.id;
    let token = invite.token;
    // Esc stops the handshake too, so it can't connect after you gave up
    // (which would leave them in a call with nobody).
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    let res = wait_screen(
        term,
        "CASTING SENDING",
        &[
            format!("You speak {name}'s name and shape the words of the spell..."),
            String::new(),
            format!("(Is {name} attuned, waiting for a Sending? They press `a` in their tavern.)"),
        ],
        &|| None,
        Some(cancel),
        move || {
            Connection::connect_paths_cancellable(
                sock,
                &me2,
                id,
                targets,
                relay,
                Duration::from_secs(20),
                token,
                &cancel2,
            )
        },
    )?;
    let mut conn = match res {
        None => return Ok("You let the spell fade.".into()),
        Some(Err(sending_proto::session::SessionError::PeerTooOld)) => {
            // Their screen got a note saying so too, unless this was a join
            // code (confirming would have spent it).
            let told = if token.is_none() {
                " Their screen shows a note saying so."
            } else {
                ""
            };
            return Ok(format!(
                "{name} answered, but their Sending is an older version that can't talk to \
                 yours (this one protects its handshakes in a new way). Ask them to update: \
                 the install line updates it.{told}"
            ));
        }
        Some(Err(e)) => {
            let code_hint = if token.is_some() {
                " If they are, the join code may already have been used or be more than 7 days \
                 old: ask them for a new one."
            } else {
                ""
            };
            return Ok(format!(
                "The spell found no one ({e}). Is {name} attuned (waiting), and on the same \
                 network, Tailscale, or reachable from the internet?{code_hint} \
                 (`{APP_NAME} doctor` checks your side.)"
            ));
        }
        Some(Ok(conn)) => conn,
    };
    let mut link = Link::from(settings);
    let mut new_contact = new_contact;
    let mut name = name;
    loop {
        let last = conn.peer_addr();
        match call_screen(
            term,
            home,
            hero,
            conn,
            &name,
            settings,
            new_contact.take(),
            &mut link,
            None,
        )? {
            CallEnd::Done(msg) => return Ok(msg),
            CallEnd::Lost => {}
        }
        // Someone we joined with a code was saved to the party during the
        // call: use that name from now on.
        if let Some(c) = home
            .contacts()
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.invite.id == invite.id)
        {
            name = c.name;
        }
        // Dropped: keep calling back (mic and sound stay as they were) until
        // it works or you press Esc. The join code is spent by now; they have
        // us in their party.
        let sock = bind(port)?;
        let mut targets: Vec<SocketAddr> = invite
            .socket_addrs()
            .into_iter()
            .map(|a| map_for(&sock, a))
            .collect();
        if !targets.contains(&last) {
            targets.push(last);
        }
        let relay = relay_host
            .as_ref()
            .and_then(|r| resolve(r, 7601).ok())
            .map(|r| Route::Relay {
                relay: map_for(&sock, r),
                room: room_id(&me.public, &invite.id),
            });
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel2 = cancel.clone();
        let me2 = Arc::clone(me);
        let id = invite.id;
        let res = wait_screen(
            term,
            "RECONNECTING",
            &[
                format!("The connection to {name} dropped. Calling them back..."),
                String::new(),
                "Your mic and sound stay as they were. Esc to give up.".into(),
            ],
            &|| None,
            Some(cancel),
            move || loop {
                let r = Connection::connect_paths_cancellable(
                    sock.clone(),
                    &me2,
                    id,
                    targets.clone(),
                    relay.clone(),
                    Duration::from_secs(3),
                    None,
                    &cancel2,
                );
                match r {
                    Err(sending_proto::session::SessionError::Timeout)
                        if !cancel2.load(Ordering::Relaxed) => {}
                    other => break other,
                }
            },
        )?;
        conn = match res {
            Some(Ok(c)) => c,
            None | Some(Err(_)) => return Ok(format!("Lost the connection to {name}.")),
        };
    }
}

/// Wait for a party member to call.
#[allow(clippy::too_many_arguments)]
pub fn attune(
    term: &mut Term,
    home: &Home,
    me: &Arc<Identity>,
    hero: &mut Hero,
    from: &[String],
    port: u16,
    punch: &[String],
    settings: &CallSettings,
) -> Result<String> {
    let contacts = home.contacts()?;
    let allowed: Vec<(String, PublicId)> = if from.is_empty() {
        contacts
            .iter()
            .map(|c| (c.name.clone(), c.invite.id))
            .collect()
    } else {
        from.iter()
            .map(|w| {
                home.resolve(w)
                    .map(|(n, i)| (n.unwrap_or_else(|| i.id.short()), i.id))
            })
            .collect::<Result<_>>()?
    };
    // One-time join codes you've handed out also get in (only when listening
    // for everyone, not for a chosen few).
    let tokens = if from.is_empty() {
        home.join_codes(&me.public)?
    } else {
        Vec::new()
    };
    let digests = digests_of(&tokens);
    if allowed.is_empty() && tokens.is_empty() {
        bail!("your party is empty; invite a friend first (press i in the tavern)");
    }
    let ids: Vec<PublicId> = allowed.iter().map(|(_, i)| *i).collect();
    let sock = bind(port)?;
    let punch: Vec<SocketAddr> = punch
        .iter()
        .map(|p| resolve(p, DEFAULT_PORT).map(|a| map_for(&sock, a)))
        .collect::<Result<_>>()?;
    // With a relay, wait there too: one room per friend and per join code.
    let relay_host = relay_for(settings, home, None);
    let relay_addr = match &relay_host {
        Some(r) => Some(map_for(&sock, resolve(r, 7601)?)),
        None => None,
    };
    // Kept for letting more people into the call once it starts, and back
    // in after a drop.
    let host_base = HostSetup {
        me: Arc::clone(me),
        allow: Arc::new(std::sync::Mutex::new(ids.clone())),
        tokens: tokens.clone(),
        relay: relay_addr,
        party_dir: from.is_empty().then(|| home.dir.clone()),
    };
    let rooms = host_base.rooms(&tokens);
    let local = sock.local_addr()?;
    let mut names = allowed
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if !tokens.is_empty() {
        let joiners = format!(
            "anyone with one of your {} unused join code{}",
            tokens.len(),
            if tokens.len() == 1 { "" } else { "s" }
        );
        names = if names.is_empty() {
            joiners
        } else {
            format!("{names}, and {joiners}")
        };
    }
    // Ask the router to forward the port while we wait (and during the call).
    let router = settings
        .open_router_port
        .then(|| portmap::open_in_background(local.port()));
    let router_status = router.as_ref().map(|r| r.status.clone());
    let party_names: Vec<(PublicId, String)> =
        allowed.iter().map(|(n, i)| (*i, n.clone())).collect();
    let extra = move || -> Option<String> {
        // Someone tried but their clock is off: say so, nothing else would.
        // A friend with an older Sending: they only ever time out, so say it here.
        if let Some(who) = sending_proto::session::recent_old_version_caller() {
            let name = party_names
                .iter()
                .find(|(i, _)| *i == who)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| "Someone with a join code".into());
            return Some(format!(
                "{name} tried to cast with an older version of Sending that can't talk to \
                 this one. Ask them to update (the install line updates it)."
            ));
        }
        if let Some((who, skew)) = sending_proto::session::recent_clock_refusal() {
            let name = party_names
                .iter()
                .find(|(i, _)| *i == who)
                .map(|(_, n)| n.clone())
                .unwrap_or_else(|| "Someone with a join code".into());
            let mins = skew.unsigned_abs().div_ceil(60);
            return Some(format!(
                "{name} tried to cast, but their clock is {mins} minutes {} yours. \
                 Ask them to fix their computer's clock (or fix yours), then try again.",
                if skew > 0 { "ahead of" } else { "behind" }
            ));
        }
        let st = router_status.as_ref()?.lock().unwrap().clone();
        Some(match st {
            portmap::Status::Trying => "Router: asking it to open the port...".into(),
            portmap::Status::Open(o) if o.behind_cgnat() => {
                "Router: port opened, but your provider shares your address (CGNAT).".into()
            }
            portmap::Status::Open(o) => match o.public {
                Some(p) => format!(
                    "Router: port opened ({}). Public address {p}.",
                    o.method.name()
                ),
                None => format!("Router: port opened ({}).", o.method.name()),
            },
            portmap::Status::Failed(_) => {
                "Router: couldn't open a port automatically (same Wi-Fi and Tailscale still work)."
                    .into()
            }
        })
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel2 = cancel.clone();
    let me2 = Arc::clone(me);
    let res = wait_screen(
        term,
        "ATTUNED",
        &[
            format!("You open your mind to Sendings from: {names}."),
            String::new(),
            format!(
                "Listening on UDP port {}{}. Strangers get no answer at all.",
                local.port(),
                lan_ip().map(|ip| format!(" ({ip})")).unwrap_or_default()
            ),
        ],
        &extra,
        Some(cancel),
        move || Connection::accept_multi(sock, &me2, &ids, &digests, rooms, &punch, None, &cancel2),
    )?;
    let mut res = res;
    let mut link = Link::from(settings);
    let result = loop {
        let conn = match res {
            None => break Ok("You end your attunement.".into()),
            Some(Err(e)) => break Ok(format!("Attunement broke: {e}")),
            Some(Ok(conn)) => conn,
        };
        let mut new_contact = None;
        // A join code works once, whoever presents it: even a friend who is
        // already in your party spends it, so nobody else can use it later.
        if let Some(t) = &conn.joined_with {
            home.use_join_token(&me.public, t)?;
        }
        let known = home
            .contacts()?
            .into_iter()
            .find(|c| c.invite.id == conn.remote)
            .map(|c| c.name);
        let name = match known {
            Some(n) => n,
            None => {
                new_contact = Some(Invite {
                    id: conn.remote,
                    addr: None,
                    token: None,
                });
                "your new friend".to_string()
            }
        };
        let peer = conn.remote;
        let mut host = host_base.clone();
        // The code this person used is spent; others still work.
        let spent = conn.joined_with.as_ref().map(join_digest);
        host.tokens.retain(|c| Some(c.digest) != spent);
        let valid = home.join_codes(&me.public).unwrap_or_default();
        host.tokens.retain(|c| valid.contains(c));
        match call_screen(
            term,
            home,
            hero,
            conn,
            &name,
            settings,
            new_contact,
            &mut link,
            Some(host),
        )? {
            CallEnd::Done(msg) => break Ok(msg),
            CallEnd::Lost => {}
        }
        // A newcomer was saved to the party during the call: use that name.
        let name = home
            .contacts()
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.invite.id == peer)
            .map_or(name, |c| c.name);
        // Dropped: wait for them to call back (they do so automatically).
        // Anyone who could join before can come back (in a group call that
        // is everyone, not just whoever called first).
        let sock = bind(port)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel2 = cancel.clone();
        let me2 = Arc::clone(me);
        let back = host_base.clone();
        let valid = home.join_codes(&me.public).unwrap_or_default();
        let tokens_now: Vec<JoinCode> = back
            .tokens
            .iter()
            .filter(|c| valid.contains(c))
            .copied()
            .collect();
        let digests_now = digests_of(&tokens_now);
        let allow_now = back.allowed_now();
        for id in &allow_now {
            back.remember(*id);
        }
        let rooms_now = back.rooms(&tokens_now);
        res = wait_screen(
            term,
            "RECONNECTING",
            &[
                format!("The connection to {name} dropped. Waiting for them to come back..."),
                String::new(),
                "Your mic and sound stay as they were. Esc to stop waiting.".into(),
            ],
            &extra,
            Some(cancel),
            move || {
                Connection::accept_multi(
                    sock,
                    &me2,
                    &allow_now,
                    &digests_now,
                    rooms_now,
                    &[],
                    None,
                    &cancel2,
                )
            },
        )?;
    };
    drop(router); // closes the router port again
    result
}

// ---------------------------------------------------------- the call ---

/// Mic and sound state that survives a dropped connection, so a reconnect
/// comes back exactly as you left it (by default: both off).
#[derive(Clone, Copy)]
pub struct Link {
    pub muted: bool,
    pub deafened: bool,
    /// The opening d20, once rolled: a reconnect continues the same casting
    /// (same roll, no second cast or natural-20 bonus, only time XP).
    pub roll: Option<u32>,
}

impl Link {
    pub fn from(settings: &CallSettings) -> Self {
        Link {
            // Push-to-talk already keeps the mic off until you hold the key,
            // so a second "mute" would only get in the way.
            muted: settings.start_muted && !settings.ptt,
            deafened: settings.start_deafened,
            roll: None,
        }
    }
}

/// How a call screen ended.
enum CallEnd {
    /// Someone hung up (or an error): back to the tavern with this message.
    Done(String),
    /// The connection dropped: try to reconnect.
    Lost,
}

struct Missive {
    from_me: bool,
    /// A note from the app itself (file offers, arrivals), not a chat line.
    note: bool,
    /// In a group call, who wrote it (otherwise the call's other person).
    who: Option<String>,
    text: String,
}

impl Missive {
    fn note(text: String) -> Self {
        Missive {
            from_me: false,
            note: true,
            who: None,
            text,
        }
    }
}

/// The digests a listener compares presented join codes against.
fn digests_of(codes: &[JoinCode]) -> Vec<sending_proto::identity::JoinDigest> {
    codes.iter().map(|c| c.digest).collect()
}

/// What a host needs to keep letting people into an ongoing call, and back
/// in after a drop.
#[derive(Clone)]
pub struct HostSetup {
    pub me: Arc<Identity>,
    /// Who may join: the party when attuning started, plus everyone let in
    /// since (someone who joined with a join code has spent it, and must be
    /// able to come back after a drop). Shared by every clone.
    pub allow: Arc<std::sync::Mutex<Vec<PublicId>>>,
    /// Unused join codes (each works once).
    pub tokens: Vec<JoinCode>,
    /// The relay to wait on, if any.
    pub relay: Option<SocketAddr>,
    /// Listening for the whole party (not `--from` a few): the config
    /// folder whose party list is checked too, so a friend recruited in the
    /// middle of a call can join it.
    pub party_dir: Option<std::path::PathBuf>,
}

impl HostSetup {
    /// May `who` come in? Let in before this session, or (when listening
    /// for the whole party) in the party list right now. Only asked about
    /// callers whose handshake already authenticated.
    pub fn may_join(&self, who: &PublicId) -> bool {
        self.allow.lock().unwrap().contains(who)
            || self.party_dir.as_ref().is_some_and(|d| {
                Home { dir: d.clone() }
                    .contacts()
                    .is_ok_and(|cs| cs.iter().any(|c| c.invite.id == *who))
            })
    }

    /// Everyone who may come in right now (for listeners that take a list).
    pub fn allowed_now(&self) -> Vec<PublicId> {
        let mut all = self.allowed();
        if let Some(d) = &self.party_dir {
            for c in (Home { dir: d.clone() }).contacts().unwrap_or_default() {
                if !all.contains(&c.invite.id) {
                    all.push(c.invite.id);
                }
            }
        }
        all
    }
    /// Let `who` back in later (they were just let in once).
    pub fn remember(&self, who: PublicId) {
        let mut a = self.allow.lock().unwrap();
        if !a.contains(&who) {
            a.push(who);
        }
    }

    pub fn allowed(&self) -> Vec<PublicId> {
        self.allow.lock().unwrap().clone()
    }

    /// Relay rooms to wait in: one per allowed person, one per join code.
    pub fn rooms(&self, tokens: &[JoinCode]) -> Option<RelayRooms> {
        let relay = self.relay?;
        let me = self.me.public;
        Some(RelayRooms {
            relay,
            rooms: self
                .allowed()
                .iter()
                .map(|id| room_id(&me, id))
                .chain(tokens.iter().map(|c| c.room))
                .take(sending_proto::relay::MAX_ROOMS_PER_ADDR)
                .collect(),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn call_screen(
    term: &mut Term,
    home: &Home,
    hero: &mut Hero,
    conn: Connection,
    name: &str,
    settings: &CallSettings,
    mut new_contact: Option<Invite>,
    link: &mut Link,
    host: Option<HostSetup>,
) -> Result<CallEnd> {
    let sock = conn.socket();
    let conn = Arc::new(conn);
    let mut name = name.to_string();
    // Already in the party (named by you), or someone new who joined with a code?
    let known_peer = new_contact.is_none();
    let mut save_new = |home: &Home, wanted: &str, log: &mut VecDeque<Missive>| -> Option<String> {
        let invite = new_contact.take()?;
        let n = home.unique_contact_name(wanted).ok()?;
        match home.save_contact(Contact {
            name: n.clone(),
            invite,
        }) {
            Ok(()) => {
                log.push_back(Missive::note(format!(
                    "Added {n} to your party. Next time, just pick them in the tavern."
                )));
                Some(n)
            }
            Err(e) => {
                log.push_back(Missive::note(format!(
                    "Couldn't save them to your party: {e}"
                )));
                None
            }
        }
    };
    let rejoined = link.roll.is_some();
    let my_roll = *link.roll.get_or_insert_with(|| OsDice.roll(20));
    let controls = Controls::new(settings.ptt, settings.denoise);
    // Calls open with mic and sound off (or as they were before a dropped
    // connection). Silent frames still flow while muted, so the traffic
    // looks the same either way.
    controls.muted.store(link.muted, Ordering::Relaxed);
    controls.deafened.store(link.deafened, Ordering::Relaxed);
    controls
        .echo_cancel
        .store(settings.echo_cancel, Ordering::Relaxed);
    controls.agc.store(settings.agc, Ordering::Relaxed);
    // Always send a card packet (empty when sharing is off), so the traffic
    // looks the same whether or not you share your character.
    *controls.card.lock().unwrap() = Some(if settings.share_card {
        hero.card(my_roll)
    } else {
        String::new()
    });
    let (tx, rx) = mpsc::sync_channel(16);
    let mic = audio::open_input(settings.input.as_deref(), tx);
    let save_dir = settings
        .save_dir
        .clone()
        .unwrap_or_else(crate::transfer::default_save_dir);
    // The thread letting more people in (hosting only); joined after hanging
    // up, so the port is free again for an immediate reconnect.
    let mut door_thread: Option<thread::JoinHandle<()>> = None;
    let call = match &host {
        // Hosting: share the port, and keep the door open for more people.
        Some(h) => {
            let (hub, joins) = sending_proto::session::Hub::start(sock.clone())?;
            let call = Call::start_hosted(
                hub,
                conn,
                rx,
                controls.clone(),
                settings.bitrate,
                settings.jitter,
                save_dir,
                hero.name.clone(),
            )?;
            let door = call.door().expect("hosted");
            // Whoever is on the line may come back if their connection drops.
            h.remember(call.conn.remote);
            let (ctl, h, sock) = (controls.clone(), h.clone(), sock.clone());
            door_thread = Some(thread::Builder::new().name("door".into()).spawn(move || {
                let mut tokens = h.tokens.clone();
                while !ctl.stop.load(Ordering::Relaxed) {
                    // No timeout: restarting the listener would forget a
                    // handshake that is waiting for its confirming packet.
                    // It returns when the call ends (`ctl.stop`), or after
                    // letting someone in (then the lists are refreshed).
                    match Connection::accept_queued_by(
                        sock.clone(),
                        &joins,
                        &h.me,
                        &|k| h.may_join(k),
                        &digests_of(&tokens),
                        h.rooms(&tokens),
                        None,
                        &ctl.stop,
                    ) {
                        Ok(c) => {
                            // A join code works once, even within one call.
                            if let Some(t) = c.joined_with {
                                let d = join_digest(&t);
                                tokens.retain(|k| k.digest != d);
                            }
                            let who = c.remote;
                            if door.admit(c).is_ok() {
                                h.remember(who);
                            }
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?);
            call
        }
        None => Call::start(
            conn,
            rx,
            controls.clone(),
            settings.bitrate,
            settings.jitter,
            save_dir,
        )?,
    };
    // Hosting someone from the party: show them by the name you gave them
    // (as for everyone who joins later), not by whatever their card says.
    if call.is_host() && known_peer {
        if let Some((id, _, _)) = call.safety_numbers().first() {
            call.set_leg_name(*id, &name);
        }
    }
    // Guests who joined with a code: added to the party once their name is known.
    let mut pending_saves: Vec<(u8, PublicId)> = Vec::new();
    call.jitter.lock().unwrap().silence_output = link.deafened;
    let spk = audio::open_output(settings.output.as_deref(), call.jitter.clone());

    let started = Instant::now();
    // Whose safety number is shown (a host checks each guest's in turn).
    let mut sn_pick = 0usize;
    let mut peer: Option<PeerCard> = None;
    let mut log: VecDeque<Missive> = VecDeque::new();
    let mut typing: Option<Field> = None;
    // A file path being typed (or dragged onto the terminal, which pastes it).
    let mut picking: Option<Field> = None;
    log.push_back(Missive::note(format!(
        "Press f to send a file or photo; drag it onto this window to paste its path. Files you accept go to {}.",
        tilde(&call.files.save_dir())
    )));
    let mut tick = 0u64;
    let mut mic_s = 0f32;
    let mut peer_s = 0f32;
    let mut speaker_s: Vec<(u8, f32)> = Vec::new();
    let mut lost = false;
    let mut last_title = String::new();
    // A friend with an older Sending trying to join this call (said once).
    let mut told_old: Option<PublicId> = sending_proto::session::recent_old_version_caller();
    let end = loop {
        tick += 1;
        // Sound off/on applies to the speaker path immediately.
        call.jitter.lock().unwrap().silence_output = controls.deafened.load(Ordering::Relaxed);
        let title = status_title(&controls, &name);
        if title != last_title {
            term.title(&title);
            last_title = title;
        }
        if call.is_host() {
            let old = sending_proto::session::recent_old_version_caller();
            if old.is_some() && old != told_old {
                told_old = old;
                let who = old
                    .and_then(|k| {
                        home.contacts()
                            .unwrap_or_default()
                            .into_iter()
                            .find(|c| c.invite.id == k)
                    })
                    .map_or_else(|| "Someone with a join code".to_string(), |c| c.name);
                log.push_back(Missive::note(format!(
                    "{who} tried to join with an older version of Sending that can't talk to \
                     this one; ask them to update."
                )));
            }
        }
        // Name newcomers who joined with a code once their card arrives.
        if !pending_saves.is_empty() {
            let roster = call.roster();
            pending_saves.retain(|(id, remote)| {
                let Some((_, n)) = roster.iter().find(|(r, _)| r == id) else {
                    return true;
                };
                if *n == format!("guest {id}") {
                    return true;
                }
                if let Ok(u) = home.unique_contact_name(n) {
                    let invite = Invite {
                        id: *remote,
                        addr: None,
                        token: None,
                    };
                    if home
                        .save_contact(Contact {
                            name: u.clone(),
                            invite,
                        })
                        .is_ok()
                    {
                        log.push_back(Missive::note(format!("Added {u} to your party.")));
                    }
                }
                false
            });
        }
        let mut ended: Option<String> = None;
        while let Ok(ev) = call.events.try_recv() {
            match ev {
                CallEvent::Text(t) => {
                    log.push_back(Missive {
                        from_me: false,
                        note: false,
                        who: None,
                        text: clean(&t),
                    });
                }
                CallEvent::GroupText { from, text } => {
                    log.push_back(Missive {
                        from_me: false,
                        note: false,
                        who: Some(clean(&from)),
                        text: clean(&text),
                    });
                }
                CallEvent::Joined { id, remote, code } => {
                    // Spent whoever used it (see `attune`).
                    if let Some(t) = code {
                        if let Some(h) = &host {
                            let _ = home.use_join_token(&h.me.public, &t);
                        }
                    }
                    let known = home
                        .contacts()
                        .unwrap_or_default()
                        .into_iter()
                        .find(|c| c.invite.id == remote)
                        .map(|c| c.name);
                    let sn = call
                        .safety_numbers()
                        .into_iter()
                        .find(|(i, _, _)| *i == id)
                        .map(|(_, _, sn)| sn)
                        .unwrap_or_default();
                    match known {
                        Some(n) => {
                            call.set_leg_name(id, &n);
                            log.push_back(Missive::note(format!(
                                "{n} joined the call. Your safety number with {n}: {sn} \
                                 (read at least six groups with them; w shows it again)."
                            )));
                        }
                        None => {
                            pending_saves.push((id, remote));
                            log.push_back(Missive::note(format!(
                                "Someone joined with one of your join codes. Your safety number \
                                 with them: {sn} (w shows it again)."
                            )));
                        }
                    }
                }
                CallEvent::Left { name: who, reason } => {
                    log.push_back(Missive::note(format!("{} left ({reason}).", clean(&who))));
                }
                CallEvent::Card(c) => {
                    if peer.is_none() {
                        peer = PeerCard::parse(&c);
                        if let Some(p) = &peer {
                            let wanted = p.name.clone();
                            if let Some(n) = save_new(home, &wanted, &mut log) {
                                name = n;
                            }
                        }
                    }
                }
                CallEvent::PeerHungUp => ended = Some(format!("{name} ended the spell.")),
                CallEvent::TimedOut => {
                    lost = true;
                    ended = Some("The Weave went silent. Connection lost.".into())
                }
                CallEvent::Error(e) => ended = Some(format!("The spell broke: {e}")),
                CallEvent::FileOffered { name: f, size, .. } => {
                    log.push_back(Missive::note(format!(
                        "{name} offers you {} ({}). Press y to accept, x to decline.",
                        clean(&f),
                        human_size(size)
                    )))
                }
                CallEvent::FileReceived { name: f, path } => log.push_back(Missive::note(format!(
                    "Received {} → {}",
                    clean(&f),
                    clean(&tilde(&path))
                ))),
                CallEvent::FileSent { name: f } => {
                    log.push_back(Missive::note(format!("{name} received {}.", clean(&f))))
                }
                CallEvent::FileFailed {
                    dir,
                    name: f,
                    reason,
                } => log.push_back(Missive::note(format!(
                    "{} {} stopped: {reason}",
                    if dir == Direction::Up {
                        "Sending"
                    } else {
                        "Receiving"
                    },
                    clean(&f)
                ))),
            }
            while log.len() > 50 {
                log.pop_front();
            }
        }
        if ended.is_some() {
            break ended;
        }
        if controls.stop.load(Ordering::Relaxed) {
            break Some("The spell ends.".into());
        }

        let route = route_label(&call.conn);
        let path = path_word(&call.conn);
        let numbers = call.safety_numbers();
        let roster_now = call.roster();
        let (sn_who, sn) = match numbers.len() {
            0 => (String::new(), String::new()),
            // A guest in a group call: their one number is with the host.
            1 if roster_now.len() > 2 && !call.is_host() => {
                let host = roster_now
                    .iter()
                    .find(|(i, _)| *i == 0)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "the host".into());
                (format!("{host}, the host"), numbers[0].2.clone())
            }
            1 => (String::new(), numbers[0].2.clone()),
            n => {
                let (_, who, sn) = &numbers[sn_pick % n];
                (who.clone(), sn.clone())
            }
        };
        let seal = runes(&sn);
        let (peer_level, speaker_raw, loss) = {
            let j = call.jitter.lock().unwrap();
            let total = (j.stats.played + j.stats.fec + j.stats.concealed).max(1);
            let loss = 100.0 * (j.stats.fec + j.stats.concealed) as f64 / total as f64;
            (j.level, j.levels(), loss)
        };
        let files = call.file_progress();
        let roster = call.roster();
        let is_host = call.is_host();
        let my_id = call.my_id();
        for note in mic.take_notices() {
            log.push_back(Missive::note(note));
        }
        for note in spk.take_notices() {
            log.push_back(Missive::note(note));
        }
        let mic_name = clean(&mic.name());
        let spk_name = clean(&spk.name());
        let devices = format!("Mic: {mic_name}   Speaker: {spk_name}");
        mic_s = glide(mic_s, controls.mic_level());
        peer_s = glide(peer_s, peer_level);
        let smoothed: Vec<(u8, f32)> = speaker_raw
            .iter()
            .map(|(id, lvl)| {
                let prev = speaker_s
                    .iter()
                    .find(|(i, _)| i == id)
                    .map(|(_, l)| *l)
                    .unwrap_or(0.0);
                (*id, glide(prev, *lvl))
            })
            .collect();
        speaker_s = smoothed;
        let mut c = term.canvas();
        draw_call(
            &mut c,
            &CallView {
                hero,
                peer: peer.as_ref(),
                name: &name,
                path,
                route: &route,
                sn: &sn,
                sn_who: &sn_who,
                seal: &seal,
                my_roll,
                rejoined,
                since: started.elapsed(),
                controls: &controls,
                log: &log,
                typing: typing.as_ref(),
                picking: picking.as_ref(),
                devices: &devices,
                hold_ptt: term.key_release,
                ptt_key: key_name(settings.ptt_key),
                ptt_code: settings.ptt_key,
                tick,
                roster: &roster,
                is_host,
                my_id,
                mic_level: mic_s,
                peer_level: peer_s,
                speaker_levels: &speaker_s,
                loss,
                files: &files,
            },
        );
        term.present(c)?;

        let Some(input) = term.input(Duration::from_millis(50))? else {
            continue;
        };
        if input == Input::Quit {
            break Some("You end the spell.".into());
        }
        if input == Input::Resize {
            term.invalidate();
            continue;
        }
        if input == Input::FocusLost {
            // Holding the talk key and switching to another window: its
            // release goes there, so stop talking now rather than stay live.
            if term.key_release {
                controls.talk.store(false, Ordering::Relaxed);
            }
            continue;
        }
        if let Some(f) = picking.as_mut() {
            if pressed(&input) == Some(KeyCode::Esc) {
                picking = None;
            } else if f.feed(&input, |ch| !ch.is_control()) {
                let raw = f.value.clone();
                picking = None;
                if !raw.trim().is_empty() {
                    let path = crate::transfer::clean_typed_path(&raw);
                    let shown = clean(&tilde(&path));
                    log.push_back(Missive::note(match call.send_file(&path) {
                        Ok(1) => format!("Offered {shown} to {name}; waiting for them to accept."),
                        Ok(n) => format!("Offered {shown} to all {n} people on the line."),
                        Err(e) => format!("Not sent: {}", clean(&e.to_string())),
                    }));
                }
            }
            continue;
        }
        if let Some(f) = typing.as_mut() {
            if pressed(&input) == Some(KeyCode::Esc) {
                typing = None;
            } else if f.feed(&input, |ch| !ch.is_control()) {
                let msg = f.value.trim().to_string();
                typing = None;
                if !msg.is_empty() {
                    match call.send_text(&msg) {
                        Ok(()) => log.push_back(Missive {
                            from_me: true,
                            note: false,
                            who: None,
                            text: clean(&msg),
                        }),
                        Err(e) => log.push_back(Missive {
                            from_me: true,
                            note: false,
                            who: None,
                            text: format!("(not sent: {e})"),
                        }),
                    }
                }
            }
            continue;
        }
        // Dropping a file on the window outside the path field: offer it right away.
        if let Input::Paste(p) = &input {
            let path = crate::transfer::clean_typed_path(&clean(p));
            if path.is_file() {
                let shown = clean(&tilde(&path));
                log.push_back(Missive::note(match call.send_file(&path) {
                    Ok(1) => format!("Offered {shown} to {name}; waiting for them to accept."),
                    Ok(n) => format!("Offered {shown} to all {n} people on the line."),
                    Err(e) => format!("Not sent: {}", clean(&e.to_string())),
                }));
            }
            continue;
        }
        let Input::Key(k) = input else { continue };
        match (k.code, k.kind) {
            (k, KeyEventKind::Press) if k == settings.ptt_key && term.key_release => {
                controls.talk.store(true, Ordering::Relaxed)
            }
            (k, KeyEventKind::Release) if k == settings.ptt_key && term.key_release => {
                controls.talk.store(false, Ordering::Relaxed)
            }
            (k, KeyEventKind::Press) if k == settings.ptt_key => Controls::toggle(&controls.talk),
            (_, KeyEventKind::Release) | (_, KeyEventKind::Repeat) => {}
            (KeyCode::Char('m'), _) => Controls::toggle(&controls.muted),
            (KeyCode::Char('v'), _) => Controls::toggle(&controls.ptt_mode),
            (KeyCode::Char('n'), _) => Controls::toggle(&controls.denoise),
            (KeyCode::Char('s'), _) => Controls::toggle(&controls.deafened),
            (KeyCode::Char('e'), _) => Controls::toggle(&controls.echo_cancel),
            (KeyCode::Char('g'), _) => Controls::toggle(&controls.agc),
            (KeyCode::Char('w'), _) => sn_pick = sn_pick.wrapping_add(1),
            (KeyCode::Char('t'), _) => typing = Some(Field::new(sending_proto::packet::MAX_TEXT)),
            (KeyCode::Char('f'), _) => picking = Some(Field::new(4096)),
            (KeyCode::Char('y'), _) => {
                if let Some((leg, o)) = call.pending_offers().first() {
                    log.push_back(Missive::note(match call.accept_file(*leg, o.id) {
                        Ok(()) => format!("Receiving {}...", clean(&o.name)),
                        Err(e) => format!("Can't accept: {}", clean(&e.to_string())),
                    }));
                }
            }
            (KeyCode::Char('x'), _) => {
                if let Some((leg, o)) = call.pending_offers().first() {
                    let _ = call.cancel_file(*leg, o.id);
                    log.push_back(Missive::note(format!("Declined {}.", clean(&o.name))));
                }
            }
            (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => break Some("You end the spell.".into()),
            _ => {}
        }
    };
    link.muted = controls.muted.load(Ordering::Relaxed);
    link.deafened = controls.deafened.load(Ordering::Relaxed);
    drop(mic);
    drop(spk);
    call.hang_up();
    if let Some(t) = door_thread {
        let _ = t.join();
    }
    drop(sock);
    term.title("");
    // Joined with a code but their card never arrived: still keep them.
    let _ = save_new(home, "friend", &mut log);
    for (_, remote) in pending_saves {
        if let Ok(u) = home.unique_contact_name("friend") {
            let invite = Invite {
                id: remote,
                addr: None,
                token: None,
            };
            let _ = home.save_contact(Contact { name: u, invite });
        }
    }

    let secs = started.elapsed().as_secs();
    let reward = if rejoined {
        hero.award_more(secs)
    } else {
        hero.award(secs, my_roll)
    };
    // A failed save costs XP, not the call; report it rather than crash.
    let saved = crate::config::write_private(&home.sheet_path(), &hero.to_file_string());
    if lost {
        // Straight back to reconnecting; the XP is still banked.
        return Ok(CallEnd::Lost);
    }
    reward_screen(term, hero, &reward, end.as_deref().unwrap_or(""), secs)?;
    if let Err(e) = saved {
        return Ok(CallEnd::Done(format!("Couldn't save your XP: {e}")));
    }
    Ok(CallEnd::Done(end.unwrap_or_default()))
}

/// Window title that says at a glance whether your mic and sound are on,
/// even when the terminal is behind other windows.
fn status_title(ctl: &Controls, name: &str) -> String {
    let mic = if ctl.muted.load(Ordering::Relaxed) {
        "mic off"
    } else {
        "● MIC LIVE"
    };
    let sound = if ctl.deafened.load(Ordering::Relaxed) {
        "sound off"
    } else {
        "SOUND ON"
    };
    format!("{mic} · {sound} · Sending with {}", clean(name))
}

struct Voice {
    word: &'static str,
    mic: &'static str,
    sound: &'static str,
    mic_style: Style,
    sound_style: Style,
    hint: String,
}

/// Call state as words. Colour repeats the word; it never carries it alone.
fn voice_of(v: &CallView) -> Voice {
    let ctl = v.controls;
    let muted = ctl.muted.load(Ordering::Relaxed);
    let deaf = ctl.deafened.load(Ordering::Relaxed);
    let ptt = ctl.ptt_mode.load(Ordering::Relaxed);
    let talking = ctl.transmitting.load(Ordering::Relaxed) && !muted;
    let ready = ptt && !ctl.talk.load(Ordering::Relaxed) && !muted;
    let they = v.peer_level > 0.02;
    let word = if talking {
        "SPEAKING"
    } else if muted && deaf {
        "SILENT"
    } else if muted {
        "MIC OFF"
    } else if deaf {
        "SOUND OFF"
    } else if ready {
        "READY"
    } else {
        "LIVE"
    };
    let mic = if muted {
        "MIC OFF"
    } else if ready {
        "MIC READY"
    } else if talking {
        "MIC LIVE"
    } else {
        "MIC OPEN"
    };
    let sound = if deaf { "SOUND OFF" } else { "SOUND ON" };
    let mic_style = if muted {
        Style::bold(WHITE).on(MUTED_BG)
    } else if talking {
        Style::bold(WHITE).on(LIVE_BG)
    } else {
        // Hot mic that is not currently sending: amber, and the word says so.
        Style::bold(BLACK).on(READY_BG)
    };
    let sound_style = if deaf {
        Style::bold(WHITE).on(MUTED_BG)
    } else {
        Style::bold(BLACK).on(HEAR_BG)
    };
    let hint = if muted && deaf {
        "mic off and sound off · m to talk, s to listen".to_string()
    } else if muted {
        if they {
            format!("{} is talking · m to talk", v.name)
        } else {
            "they can't hear you · m to talk".to_string()
        }
    } else if ready {
        if v.hold_ptt {
            format!("hold {} to talk", v.ptt_key)
        } else {
            format!("tap {} to talk", v.ptt_key)
        }
    } else if talking {
        format!("{} can hear you · m to mute", v.name)
    } else if deaf {
        if they {
            format!("{} is talking · s to listen", v.name)
        } else {
            "you don't hear them · s to listen".to_string()
        }
    } else {
        "open voice · m to mute".to_string()
    };
    Voice {
        word,
        mic,
        sound,
        mic_style,
        sound_style,
        hint,
    }
}

/// A ruled band on the dark headline surface. `h` includes the top and bottom
/// rules. The detail sits on the first inner row; callers draw further rows.
struct Band<'a> {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    title: &'a str,
    right: &'a str,
    detail: &'a str,
}

fn draw_band(c: &mut Canvas, b: &Band<'_>) {
    let Band {
        x,
        y,
        w,
        h,
        title,
        right,
        detail,
    } = *b;
    if w < 4 || h < 3 {
        return;
    }
    let edge = on_hud(HUD_DIM, false);
    let body = on_hud(HUD_FG, false);
    c.fill(x, y, w, h, body);
    let inner = (w - 2) as usize;
    c.text(x, y, &format!("┌{}┐", "─".repeat(inner)), edge);
    for row in 1..h - 1 {
        c.text(x, y + row, "│", edge);
        c.text(x + w - 1, y + row, "│", edge);
    }
    c.text(x, y + h - 1, &format!("└{}┘", "─".repeat(inner)), edge);
    let label = format!(" {title} ");
    if (label.chars().count() as u16) + 4 < w {
        c.text(x + 2, y, &label, on_hud(HUD_GOLD, true));
    }
    if !right.is_empty() {
        let rw = right.chars().count() as u16;
        if x + 2 + label.chars().count() as u16 + 2 + rw < x + w {
            c.text(x + w - rw - 2, y, right, on_hud(HUD_GOLD, true));
        }
    }
    let room = w.saturating_sub(4) as usize;
    let detail: String = detail.chars().take(room).collect();
    c.text(x + 2, y + 1, &detail, body);
}

/// Eighth-block meter on the headline band. Returns the column after it.
fn paint_meter(c: &mut Canvas, x: u16, y: u16, level: f32, width: usize) -> u16 {
    let s = eighth_bar(level.clamp(0.0, 1.0).sqrt(), width);
    let mut cx = x;
    for ch in s.chars() {
        let st = if ch == '░' {
            on_hud(HUD_DIM, false)
        } else {
            on_hud(HUD_GOLD, true)
        };
        cx = c.text(cx, y, &ch.to_string(), st);
    }
    cx
}

fn draw_meter_row(c: &mut Canvas, x0: u16, y: u16, w: u16, v: &CallView, voice: &Voice) {
    let bar_w = if w >= 78 { 10 } else { 6 };
    let mut x = x0 + 2;
    let mic = format!(" {} ", voice.mic);
    let mic_start = x;
    x = c.text(x, y, &mic, voice.mic_style);
    x = paint_meter(c, x + 1, y, v.mic_level, bar_w);
    x = c.text(
        x + 1,
        y,
        &format!("{:>3}%", level_pct(v.mic_level)),
        on_hud(HUD_FG, true),
    );
    c.hit(mic_start, y, x - mic_start, 1, Hit::Key(KeyCode::Char('m')));
    let gap = 3u16;
    if x + gap + 16 < x0 + w {
        x += gap;
        let snd = format!(" {} ", voice.sound);
        let snd_start = x;
        x = c.text(x, y, &snd, voice.sound_style);
        c.hit(
            snd_start,
            y,
            (x0 + w).saturating_sub(snd_start),
            1,
            Hit::Key(KeyCode::Char('s')),
        );
        x = paint_meter(c, x + 1, y, v.peer_level, bar_w);
        let _ = c.text(
            x + 1,
            y,
            &format!("{:>3}%", level_pct(v.peer_level)),
            on_hud(HUD_FG, true),
        );
    }
}

/// The other person's character card (1:1 calls).
fn draw_peer_card(c: &mut Canvas, px: u16, top: u16, cw: u16, ch: u16, v: &CallView) {
    c.frame(px, top, cw, ch, v.name, Style::fg(LINE));
    match v.peer {
        Some(p) => {
            let pc = TIER_COLORS[hero::tier(p.level)];
            for (i, l) in p.class.portrait().iter().enumerate() {
                c.text(px + 2, top + 2 + i as u16, l, Style::fg(pc));
            }
            c.text(px + 13, top + 1, &p.name, Style::bold(pc));
            c.text(
                px + 13,
                top + 2,
                &format!("{} {} {}", p.ancestry.name(), p.class.name(), p.level),
                Style::fg(PARCHMENT),
            );
            c.text(px + 13, top + 3, p.title(), Style::fg(pc));
            c.text(px + 13, top + 4, &format!("HP {}", p.hp), Style::fg(INK));
        }
        None => {
            let hood = [
                "   ___   ",
                "  /   \\  ",
                " | ? ? | ",
                "  \\___/  ",
                "  /   \\  ",
            ];
            for (i, l) in hood.iter().enumerate() {
                c.text(px + 2, top + 2 + i as u16, l, Style::fg(DIM));
            }
            c.para(
                px + 13,
                top + 1,
                cw.saturating_sub(15),
                "A hooded figure. Their spell carries no character card (yet).",
                Style::fg(DIM),
            );
        }
    }
}

struct CallView<'a> {
    hero: &'a Hero,
    peer: Option<&'a PeerCard>,
    name: &'a str,
    /// DIRECT or RELAY.
    path: &'a str,
    route: &'a str,
    sn: &'a str,
    /// In a group call, whose safety number `sn` is (empty in 1:1).
    sn_who: &'a str,
    seal: &'a str,
    my_roll: u32,
    /// A reconnect of the same casting: the roll is already known.
    rejoined: bool,
    since: Duration,
    controls: &'a Controls,
    log: &'a VecDeque<Missive>,
    typing: Option<&'a Field>,
    picking: Option<&'a Field>,
    devices: &'a str,
    hold_ptt: bool,
    ptt_key: String,
    ptt_code: KeyCode,
    tick: u64,
    roster: &'a [(u8, String)],
    is_host: bool,
    my_id: Option<u8>,
    /// Smoothed levels, 0.0 to 1.0.
    mic_level: f32,
    peer_level: f32,
    speaker_levels: &'a [(u8, f32)],
    loss: f64,
    files: &'a [crate::transfer::Progress],
}

fn meter(v: f32, width: usize) -> String {
    eighth_bar(v.clamp(0.0, 1.0).sqrt(), width)
}

fn draw_call(c: &mut Canvas, v: &CallView) {
    let w = c.w.min(100);
    let x0 = c.w.saturating_sub(w) / 2;
    let secs = v.since.as_secs();
    let roster_len = v.roster.len();
    let voice = voice_of(v);
    let clock = if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    };
    let who = if roster_len > 2 {
        format!("a party of {roster_len}")
    } else {
        v.name.to_string()
    };
    let enc = if v.sn.is_empty() {
        "ENCRYPTING"
    } else {
        "ENCRYPTED"
    };
    let motion = if voice.word == "SPEAKING" {
        format!(" {}", spin(v.tick))
    } else {
        String::new()
    };
    let headline = format!("{}{motion}", voice.word);
    let detail = format!("with {who}  ·  {} {}  ·  {enc}", v.path, v.route);
    draw_band(
        c,
        &Band {
            x: x0,
            y: 0,
            w,
            h: 5,
            title: &headline,
            right: &clock,
            detail: &detail,
        },
    );
    draw_meter_row(c, x0, 2, w, v, &voice);
    let hint: String = voice
        .hint
        .chars()
        .take(w.saturating_sub(4) as usize)
        .collect();
    c.text(x0 + 2, 3, &hint, on_hud(HUD_DIM, false));

    // Two cards.
    let cw = (w / 2).saturating_sub(1);
    let short = c.h < 34;
    // Portrait is five rows starting at top+2, so a 7-row card paints over its
    // own bottom rule. Eight rows keeps the rule on a 24-line terminal.
    let card_h: u16 = if short { 8 } else { 9 };
    let top = 5u16;
    c.frame(x0, top, cw, card_h, "YOU", Style::fg(LINE));
    let h = v.hero;
    let col = TIER_COLORS[hero::tier(h.level())];
    for (i, l) in h.class.portrait().iter().enumerate() {
        c.text(x0 + 2, top + 2 + i as u16, l, Style::fg(col));
    }
    c.text(x0 + 13, top + 1, &h.name, Style::bold(col));
    c.text(
        x0 + 13,
        top + 2,
        &format!("{} {} {}", h.ancestry.name(), h.class.name(), h.level()),
        Style::fg(PARCHMENT),
    );
    c.text(x0 + 13, top + 3, h.title(), Style::fg(col));
    c.text(
        x0 + 13,
        top + 4,
        &format!("HP {}  AC {}", h.hp(), h.ac()),
        Style::fg(INK),
    );

    let px = x0 + cw + 2;
    let roster = v.roster;
    let rows = (card_h as usize).saturating_sub(2);
    if roster.len() > 2 {
        // Group call: everyone on the line, with a live level (shape and %).
        c.frame(
            px,
            top,
            cw,
            card_h,
            &format!("ON THE LINE ({})", roster.len()),
            Style::fg(LINE),
        );
        let me_id = v.my_id;
        let extra = roster.len() > rows;
        let show = if extra { rows.saturating_sub(1) } else { rows };
        for (i, (id, n)) in roster.iter().take(show).enumerate() {
            let y = top + 1 + i as u16;
            let you = Some(*id) == me_id || (me_id.is_none() && *n == v.hero.name);
            let label: String = clean(n).chars().take(14).collect();
            let level = if you {
                v.mic_level
            } else {
                v.speaker_levels
                    .iter()
                    .find(|(s, _)| s == id)
                    .map(|(_, l)| *l)
                    .unwrap_or(0.0)
            };
            let talking = level > 0.05;
            let style = if talking {
                Style::bold(EMERALD)
            } else if you {
                Style::fg(GOLD)
            } else {
                Style::fg(INK)
            };
            let mark = if talking { "●" } else { "○" };
            let suffix = if you { " (you)" } else { "" };
            c.text(px + 2, y, &format!("{mark} {label}{suffix}"), style);
            let bar = format!("{} {:>3}%", meter(level, 6), level_pct(level));
            c.text(
                px + cw.saturating_sub(2 + bar.chars().count() as u16),
                y,
                &bar,
                Style::fg(if talking { EMERALD } else { DIM }),
            );
        }
        if extra {
            c.text(
                px + 2,
                top + card_h - 2,
                &format!("...and {} more", roster.len() - show),
                Style::fg(DIM),
            );
        }
    } else {
        draw_peer_card(c, px, top, cw, card_h, v);
    }
    // Opening rolls.
    let ry = top + card_h;
    let tumbling = !v.rejoined && v.since < Duration::from_millis(1200);
    if tumbling {
        let f = (v.tick * 7 % 20) + 1;
        c.text(
            x0,
            ry,
            &format!("Your d20 tumbles... {f}"),
            Style::fg(EMBER),
        );
    } else {
        let style = match v.my_roll {
            20 => Style::bold(GOLD),
            1 => Style::bold(BLOOD),
            _ => Style::bold(INK),
        };
        let mut end = c.text(x0, ry, &format!("Your d20: {:>2}  ", v.my_roll), style);
        end = c.text(end, ry, hero::omen(v.my_roll), Style::fg(PARCHMENT));
        let _ = end;
        if let Some(p) = v.peer {
            c.text(
                x0,
                ry + 1,
                &format!("{}'s d20: {:>2}  {}", p.name, p.roll, hero::omen(p.roll)),
                Style::fg(DIM),
            );
        }
    }

    // The seal. Digits stay whole: on a narrow screen they drop to their own
    // line instead of being clipped, and the instruction wraps.
    let sy = ry + 3;
    c.text(x0, sy, "Runic seal ", Style::fg(DIM));
    c.text(x0 + 11, sy, v.seal, Style::bold(ARCANE));
    let lock = if v.sn.is_empty() {
        "ENCRYPTING"
    } else {
        "ENCRYPTED"
    };
    let who = if v.sn_who.is_empty() {
        String::new()
    } else {
        format!("({})", clean(v.sn_who))
    };
    let beside = w.saturating_sub(11);
    let digits = v.sn.chars().count() as u16;
    let who_w = who.chars().count() as u16;
    let gap = u16::from(!who.is_empty());
    let number_bottom = if digits + who_w + gap <= beside {
        c.text(x0, sy + 1, &format!("{lock:<11}"), Style::bold(EMERALD));
        let end = c.text(x0 + 11, sy + 1, v.sn, Style::bold(INK));
        if !who.is_empty() {
            c.text(end + 1, sy + 1, &who, Style::fg(GOLD));
        }
        sy + 1
    } else {
        c.text(x0, sy + 1, lock, Style::bold(EMERALD));
        let row = sy + 2;
        if digits > w {
            let rows = c.para(x0, row, w, v.sn, Style::bold(INK));
            let bottom = row + rows.saturating_sub(1);
            if who.is_empty() {
                bottom
            } else {
                c.text(x0, bottom + 1, &who, Style::fg(GOLD));
                bottom + 1
            }
        } else {
            let end = c.text(x0, row, v.sn, Style::bold(INK));
            if !who.is_empty() && end + 1 + who_w <= x0 + w {
                c.text(end + 1, row, &who, Style::fg(GOLD));
                row
            } else if !who.is_empty() {
                c.text(x0, row + 1, &who, Style::fg(GOLD));
                row + 1
            } else {
                row
            }
        }
    };
    let instr = if v.sn_who.is_empty() {
        "Read the first six groups aloud together. If any differ, an impostor walks among you: hang up."
    } else if v.is_host {
        "Each person has their own number: read six groups with them. w: next person."
    } else {
        "This is your number with the host: read six groups with them. If any differ, hang up."
    };
    if !v.sn_who.is_empty() && v.is_host {
        c.hit(
            x0,
            sy,
            w,
            number_bottom - sy + 1,
            Hit::Key(KeyCode::Char('w')),
        );
    }
    let instr_rows = c.para(x0, number_bottom + 1, w, instr, Style::fg(DIM));

    // One line of wards. Levels live in the headline, so this does not repeat them.
    let my = number_bottom + 1 + instr_rows;
    let ctl = v.controls;
    let loss = v.loss;
    let mode = if ctl.ptt_mode.load(Ordering::Relaxed) {
        "push-to-talk"
    } else {
        "open voice"
    };
    let weave = if loss > 5.0 { "HIGH" } else { "low" };
    let weave_style = if loss > 5.0 {
        Style::bold(BLOOD)
    } else {
        Style::fg(DIM)
    };
    let x = c.text(
        x0,
        my,
        &format!(
            "{mode} · noise {} · echo {} · gain {} · loss {loss:.1}% ",
            if ctl.denoise.load(Ordering::Relaxed) {
                "on"
            } else {
                "off"
            },
            if ctl.echo_cancel.load(Ordering::Relaxed) {
                "on (speakers OK)"
            } else {
                "off (use headphones)"
            },
            if ctl.agc.load(Ordering::Relaxed) {
                "on"
            } else {
                "off"
            }
        ),
        Style::fg(DIM),
    );
    c.text(x, my, weave, weave_style);

    // Files in flight, one bar each, just above the footer.
    let files = v.files;
    let moving: Vec<_> = files
        .iter()
        .filter(|p| !(p.dir == Direction::Down && p.phase == Phase::Offered))
        .take(3)
        .collect();
    let bottom = c.h.saturating_sub(3 + moving.len() as u16);
    for (i, p) in moving.iter().enumerate() {
        let y = bottom + i as u16;
        let (arrow, col) = if p.dir == Direction::Up {
            ("↑", GOLD)
        } else {
            ("↓", SKY)
        };
        let label: String = clean(&p.name).chars().take(28).collect();
        let mut x = c.text(x0, y, &format!("{arrow} {label:<28} "), Style::fg(col));
        let frac = p.done_bytes as f32 / p.size.max(1) as f32;
        let bw = w.saturating_sub(28 + 2 + 1 + 24).max(10);
        c.bar(
            x,
            y,
            bw,
            if p.size == 0 { 1.0 } else { frac },
            Style::fg(col),
        );
        x += bw + 1;
        let status = match p.phase {
            Phase::Preparing => "sealing it...".to_string(),
            Phase::Offered => "awaiting their yes".to_string(),
            Phase::Verifying => "checking seal...".to_string(),
            Phase::Moving => format!(
                "{:>3}% {}/s",
                (frac * 100.0) as u32,
                human_size(p.rate as u64)
            ),
        };
        c.text(x, y, &status, Style::fg(DIM));
    }

    // Missives.
    let ly = my + 1;
    if bottom > ly + 2 {
        c.frame(x0, ly, w, bottom - ly, "MISSIVES", Style::fg(MISSIVE));
        let rows = (bottom - ly).saturating_sub(2) as usize;
        let mut lines: Vec<(String, Style)> = Vec::new();
        for m in v.log {
            if m.note {
                for l in Canvas::wrap(&format!("✦ {}", m.text), (w - 4) as usize) {
                    lines.push((l, Style::fg(ARCANE)));
                }
                continue;
            }
            let (who, st) = if m.from_me {
                ("you", Style::fg(GOLD))
            } else if let Some(w) = &m.who {
                (w.as_str(), Style::fg(ARCANE))
            } else {
                (v.name, Style::fg(SKY))
            };
            for (i, l) in Canvas::wrap(&format!("{who}: {}", m.text), (w - 4) as usize)
                .into_iter()
                .enumerate()
            {
                lines.push((l, if i == 0 { st } else { Style::fg(INK) }));
            }
        }
        let skip = lines.len().saturating_sub(rows);
        for (i, (l, st)) in lines.into_iter().skip(skip).enumerate() {
            c.text(x0 + 2, ly + 1 + i as u16, &l, st);
        }
    }

    let fy = c.h.saturating_sub(2);
    let offer = files
        .iter()
        .find(|p| p.dir == Direction::Down && p.phase == Phase::Offered);
    if let Some(f) = v.picking {
        c.text(x0, fy, "File to send: ", Style::fg(GOLD));
        f.draw(c, x0 + 14, fy, w.saturating_sub(14), v.tick);
        let mut bx = c.text(
            x0,
            fy + 1,
            "Type a path or drag a file here  ",
            Style::fg(DIM),
        );
        bx = c.button(bx, fy + 1, "Enter", "send", KeyCode::Enter);
        c.button(bx, fy + 1, "Esc", "cancel", KeyCode::Esc);
    } else if let (Some(o), None) = (offer, v.typing) {
        c.text(
            x0,
            fy,
            &format!(
                "{} offers {} ({})",
                v.name,
                clean(&o.name),
                human_size(o.size)
            ),
            Style::bold(EMBER),
        );
        let bx = (x0 + w).saturating_sub(30);
        let bx = c.button(bx, fy, "y", "accept", KeyCode::Char('y'));
        c.button(bx, fy, "x", "decline", KeyCode::Char('x'));
        c.text(
            x0,
            fy + 1,
            "Encrypted end to end, like your voice. Only accept files you expect.",
            Style::fg(DIM),
        );
    } else if let Some(f) = v.typing {
        c.text(x0, fy, "Write a missive: ", Style::fg(GOLD));
        f.draw(c, x0 + 17, fy, w.saturating_sub(17), v.tick);
        let bx = c.button(x0, fy + 1, "Enter", "send", KeyCode::Enter);
        c.button(bx, fy + 1, "Esc", "cancel", KeyCode::Esc);
    } else {
        let mut items = vec![
            ("m", "mic", KeyCode::Char('m')),
            ("s", "sound", KeyCode::Char('s')),
            ("v", "push-to-talk", KeyCode::Char('v')),
        ];
        // A click can't be "held", so offer space as a button only where it toggles.
        if !v.hold_ptt {
            items.push((v.ptt_key.as_str(), "talk on/off", v.ptt_code));
        }
        items.extend([
            ("e", "echo", KeyCode::Char('e')),
            ("n", "noise", KeyCode::Char('n')),
            ("g", "gain", KeyCode::Char('g')),
            ("t", "message", KeyCode::Char('t')),
            ("f", "file", KeyCode::Char('f')),
            ("q", "hang up", KeyCode::Char('q')),
        ]);
        let rows = c.buttons(x0, fy, w, &items);
        if rows == 1 {
            c.text(x0, fy + 1, v.devices, Style::fg(DIM));
        }
    }
}

use crate::transfer::{human_size, Direction, Phase};

fn reward_screen(
    term: &mut Term,
    hero: &Hero,
    r: &hero::Reward,
    why: &str,
    secs: u64,
) -> Result<()> {
    let start = Instant::now();
    loop {
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        let (x, y, w) = panel(&mut c, 64, 15, "THE SENDING FADES");
        c.center_in(x, w, y, "CALL ENDED", Style::bold(GOLD));
        c.center_in(x, w, y + 1, why, Style::fg(PARCHMENT));
        c.center_in(
            x,
            w,
            y + 2,
            &format!("{}m {:02}s in the Weave", secs / 60, secs % 60),
            Style::fg(DIM),
        );
        c.center_in(x, w, y + 4, &format!("+{} XP", r.xp), Style::bold(GOLD));
        if r.new_level > r.old_level {
            let col = TIER_COLORS[hero::tier(r.new_level)];
            let glow = if (start.elapsed().as_millis() / 300).is_multiple_of(2) {
                Style::bold(col)
            } else {
                Style::bold(GOLD)
            };
            c.center_in(
                x,
                w,
                y + 6,
                &format!("★ LEVEL UP! You are now level {} ★", r.new_level),
                glow,
            );
            if hero::tier(r.new_level) > hero::tier(r.old_level) {
                c.center_in(
                    x,
                    w,
                    y + 7,
                    &format!(
                        "New title unlocked: {}. Your name takes on a new colour.",
                        hero.title()
                    ),
                    Style::fg(col),
                );
            }
        }
        c.center_in(x, w, y + 9, &hero.summary(), Style::fg(INK));
        c.center_in(x, w, y + 11, "Press any key", Style::fg(DIM));
        term.present(c)?;
        if let Some(i) = term.input(Duration::from_millis(150))? {
            if i == Input::Resize {
                term.invalidate();
            } else if start.elapsed() > Duration::from_millis(600)
                && (i == Input::Quit || pressed(&i).is_some())
            {
                return Ok(());
            }
        }
    }
}

/// Make sure there is a finished character, running creation if needed.
/// Returns `None` if the player quit creation.
pub fn ensure_hero(term: &mut Term, home: &Home) -> Result<Option<Hero>> {
    let existing = Hero::load(&home.sheet_path())?;
    match existing {
        Some(h) if h.is_complete() => Ok(Some(h)),
        draft => crate::creation::create(term, &home.sheet_path(), draft),
    }
}

#[cfg(test)]
mod tests {
    use super::hero::{Ancestry, Class, PeerCard, StatRoll};
    use super::*;
    use super::{
        draw_call, draw_tavern, draw_wait, glide, phase_headline, runes, CallView, Contact,
        Controls, Hero, Identity, Invite, KeyCode, Missive, Ordering,
    };

    #[test]
    fn a_host_lets_back_in_everyone_it_let_in() {
        let me = Arc::new(Identity::generate());
        let friend = Identity::generate().public;
        let joiner = Identity::generate().public;
        let raw = [7u8; 16];
        let code = JoinCode {
            digest: join_digest(&raw),
            room: join_room(&me.public, &raw),
        };
        let relay: SocketAddr = "198.51.100.1:7601".parse().unwrap();
        let h = HostSetup {
            me: me.clone(),
            allow: Arc::new(std::sync::Mutex::new(vec![friend])),
            tokens: vec![code],
            relay: Some(relay),
            party_dir: None,
        };
        let rooms = h.rooms(&h.tokens).unwrap();
        assert_eq!(rooms.relay, relay);
        assert!(rooms.rooms.contains(&room_id(&me.public, &friend)));
        assert!(rooms.rooms.contains(&join_room(&me.public, &raw)));
        // Someone who joined with the code (now spent) can come back: they're
        // allowed, and the host waits in their pair room on the relay.
        let later = h.clone();
        h.remember(joiner);
        h.remember(joiner);
        assert_eq!(
            later.allowed(),
            vec![friend, joiner],
            "shared, no duplicates"
        );
        let rooms = later.rooms(&[]).unwrap();
        assert!(rooms.rooms.contains(&room_id(&me.public, &joiner)));
        assert!(!rooms.rooms.contains(&join_room(&me.public, &raw)));
        // Never more rooms than the relay keeps per address.
        for _ in 0..100 {
            h.remember(Identity::generate().public);
        }
        assert_eq!(
            h.rooms(&[code]).unwrap().rooms.len(),
            sending_proto::relay::MAX_ROOMS_PER_ADDR
        );
        let no_relay = HostSetup { relay: None, ..h };
        assert!(no_relay.rooms(&[]).is_none());
    }

    fn sample_hero(name: &str, class: Class) -> Hero {
        let mut h = Hero::new(name, Ancestry::Human, class).unwrap();
        h.base = Some([15, 14, 13, 12, 10, 8]);
        h.xp = 300;
        h.rolls = vec![StatRoll { dice: [6, 5, 4, 3] }; 6];
        h
    }

    fn paint_call(path: &str, route: &str, tune: impl FnOnce(&Controls)) -> String {
        paint_call_at(100, 40, path, route, tune)
    }

    fn paint_call_at(
        w: u16,
        h: u16,
        path: &str,
        route: &str,
        tune: impl FnOnce(&Controls),
    ) -> String {
        let hero = sample_hero("ReXoR", Class::Fighter);
        let friend = sample_hero("Shawna", Class::Bard);
        let peer = PeerCard::parse(&friend.card(17)).unwrap();
        let ctl = Controls::new(true, true);
        tune(&ctl);
        let log = VecDeque::from([Missive::note("the line is up".into())]);
        let roster = vec![(0u8, "ReXoR".into()), (1, "Shawna".into())];
        let sn = "12345 67890 11111 22222 33333 44444 55555 66666 77777 88888 99999 00000";
        let seal = runes(sn);
        let files = Vec::new();
        let levels = vec![(1u8, 0.4f32)];
        let v = CallView {
            hero: &hero,
            peer: Some(&peer),
            name: "Shawna",
            path,
            route,
            sn,
            sn_who: "",
            seal: &seal,
            my_roll: 14,
            rejoined: true,
            since: Duration::from_secs(95),
            controls: &ctl,
            log: &log,
            typing: None,
            picking: None,
            devices: "Mic: fake   Speaker: fake",
            hold_ptt: true,
            ptt_key: "space".into(),
            ptt_code: KeyCode::Char(' '),
            tick: 4,
            roster: &roster,
            is_host: false,
            my_id: None,
            mic_level: 0.36,
            peer_level: 0.16,
            speaker_levels: &levels,
            loss: 0.4,
            files: &files,
        };
        let mut c = Canvas::new(w, h);
        draw_call(&mut c, &v);
        c.plain()
    }

    #[test]
    fn call_screen_states_are_words_and_meters_are_eighths() {
        let live = paint_call("DIRECT", "to 10.0.0.8:7777", |ctl| {
            ctl.muted.store(false, Ordering::Relaxed);
            ctl.deafened.store(false, Ordering::Relaxed);
            ctl.transmitting.store(true, Ordering::Relaxed);
            ctl.talk.store(true, Ordering::Relaxed);
        });
        assert!(live.contains("SPEAKING"), "{live}");
        assert!(live.contains("DIRECT"));
        assert!(live.contains("ENCRYPTED"));
        assert!(live.contains("MIC LIVE"));
        assert!(live.contains("SOUND ON"));
        assert!(live.contains("Shawna"));
        assert!(live.contains('%'));
        assert!(
            live.contains('█') || live.contains('▌') || live.contains('▊'),
            "{live}"
        );
        assert!(live.contains("12345"));
        assert!(live.contains("01:35"), "clock");

        let silent = paint_call("DIRECT", "to 10.0.0.8:7777", |ctl| {
            ctl.muted.store(true, Ordering::Relaxed);
            ctl.deafened.store(true, Ordering::Relaxed);
        });
        assert!(silent.contains("SILENT"), "{silent}");
        assert!(silent.contains("MIC OFF"));
        assert!(silent.contains("SOUND OFF"));

        let relay = paint_call(
            "RELAY",
            "via the relay, still trying for a direct path",
            |ctl| {
                ctl.muted.store(false, Ordering::Relaxed);
                ctl.deafened.store(false, Ordering::Relaxed);
                ctl.ptt_mode.store(true, Ordering::Relaxed);
                ctl.talk.store(false, Ordering::Relaxed);
            },
        );
        assert!(relay.contains("RELAY"), "{relay}");
        assert!(relay.contains("READY"));
        assert!(relay.contains("MIC READY"));
        assert!(relay.contains("hold space"));
    }

    #[test]
    fn group_roster_shows_who_and_a_level() {
        let hero = sample_hero("ReXoR", Class::Fighter);
        let ctl = Controls::new(false, true);
        ctl.muted.store(false, Ordering::Relaxed);
        ctl.deafened.store(false, Ordering::Relaxed);
        let log = VecDeque::new();
        let roster = vec![
            (0u8, "ReXoR".into()),
            (1, "Shawna".into()),
            (2, "Brett".into()),
        ];
        let levels = vec![(1u8, 0.5f32), (2, 0.0)];
        let sn = "11111 22222 33333 44444 55555 66666 77777 88888 99999 00000 12345 67890";
        let seal = runes(sn);
        let files = Vec::new();
        let v = CallView {
            hero: &hero,
            peer: None,
            name: "Shawna",
            path: "DIRECT",
            route: "to 10.0.0.8:7777",
            sn,
            sn_who: "Shawna",
            seal: &seal,
            my_roll: 8,
            rejoined: true,
            since: Duration::from_secs(10),
            controls: &ctl,
            log: &log,
            typing: None,
            picking: None,
            devices: "",
            hold_ptt: false,
            ptt_key: "space".into(),
            ptt_code: KeyCode::Char(' '),
            tick: 1,
            roster: &roster,
            is_host: true,
            my_id: Some(0),
            mic_level: 0.0,
            peer_level: 0.5,
            speaker_levels: &levels,
            loss: 8.0,
            files: &files,
        };
        let mut c = Canvas::new(100, 36);
        draw_call(&mut c, &v);
        let text = c.plain();
        assert!(text.contains("party of 3"), "{text}");
        assert!(text.contains("ON THE LINE (3)"));
        assert!(text.contains('●') && text.contains('○'));
        assert!(text.contains('%'));
        assert!(text.contains("HIGH"), "loss is a word, not only a colour");
        assert!(text.contains("ENCRYPTED"));
        // Narrow and short screens still draw without panicking.
        let mut small = Canvas::new(80, 24);
        draw_call(&mut small, &v);
        let small = small.plain();
        assert!(small.contains("ON THE LINE"));
        assert!(small.contains("ENCRYPTED"));
        assert!(
            small.contains("12345 67890"),
            "the safety number stays whole on a narrow screen:\n{small}"
        );
    }

    #[test]
    fn tavern_and_phases_read_without_colour() {
        let me = Identity::generate();
        let hero = sample_hero("ReXoR", Class::Fighter);
        let party = [Contact {
            name: "Shawna".into(),
            invite: Invite {
                id: Identity::generate().public,
                addr: Some("10.0.0.8:7777".into()),
                token: None,
            },
        }];
        let mut c = Canvas::new(100, 28);
        draw_tavern(&mut c, &me, &hero, &party, 0, None, 2);
        let text = c.plain();
        assert!(text.contains("THE WHISPERING TAVERN"), "{text}");
        assert!(text.contains("Shawna"));
        assert!(text.contains("can be reached"));
        assert!(text.contains("YOU"));
        let (word, phase) = phase_headline("ATTUNED");
        assert_eq!(word, "A T T U N I N G");
        assert_eq!(phase, "WAITING");
        let (word, phase) = phase_headline("CASTING SENDING");
        assert_eq!(word, "C A S T I N G");
        assert_eq!(phase, "CALLING");
        let (word, phase) = phase_headline("RECONNECTING");
        assert_eq!(word, "R E C O N N E C T I N G");
        assert_eq!(phase, "CALLING BACK");

        let mut w = Canvas::new(100, 32);
        draw_wait(
            &mut w,
            "CASTING SENDING",
            &[
                "You speak Shawna's name and shape the words of the spell...".into(),
                String::new(),
                "(Is Shawna attuned, waiting for a Sending? They press `a` in their tavern.)"
                    .into(),
            ],
            None,
            Duration::from_secs(3),
        );
        let waiting = w.plain();
        assert!(waiting.contains("C A S T I N G"), "{waiting}");
        assert!(waiting.contains("CALLING"));
        assert!(waiting.contains("ENCRYPTED once connected"));
        assert!(waiting.contains("3s"));
        assert!(waiting.contains("Shawna"));
    }

    #[test]
    fn glide_eases_toward_the_level() {
        let up = glide(0.0, 1.0);
        assert!(up > 0.4 && up < 0.7, "{up}");
        let down = glide(1.0, 0.0);
        assert!(down > 0.6 && down < 0.8, "{down}");
        assert_eq!(glide(0.5, 0.502), 0.502);
    }
}
