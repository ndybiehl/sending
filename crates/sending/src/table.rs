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
use crate::config::{Contact, Home};
use crate::creation::{draw_backdrop, panel, show_sheet};
use crate::hero::{self, runes, Dice, Hero, OsDice, PeerCard};
use crate::tui::*;
use crate::{audio, APP_NAME};
use anyhow::{bail, Context, Result};
use crossterm::event::{KeyCode, KeyEventKind};
use sending_proto::identity::{safety_number, Identity, Invite, PublicId};
use sending_proto::relay::room_id;
use sending_proto::session::{Connection, Route};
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
}

impl Default for CallSettings {
    fn default() -> Self {
        CallSettings {
            ptt: false,
            input: None,
            output: None,
            denoise: true,
            bitrate: DEFAULT_BITRATE,
            jitter: 3,
            relay: None,
            share_card: true,
            save_dir: None,
            start_muted: true,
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
    Ok(Arc::new(
        UdpSocket::bind(("::", port)).or_else(|_| UdpSocket::bind(("0.0.0.0", port)))?,
    ))
}

/// This machine's LAN address, found by asking the OS which interface it
/// would route through. `connect` on UDP sends nothing.
pub fn lan_ip() -> Option<std::net::IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // TEST-NET-1: never actually contacted
    Some(s.local_addr().ok()?.ip())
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
        let Some(input) = poll(Duration::from_millis(150))? else {
            continue;
        };
        if input == Input::Resize {
            term.invalidate();
            continue;
        }
        if input == Input::Quit {
            return Ok(TavernAction::Quit);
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
            KeyCode::Char('s') => show_sigil(term, me)?,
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
    let flame = ["(", "{", "(", "["][(tick / 3 % 4) as usize];
    c.center(
        0,
        &format!("{flame}✦{flame}  THE WHISPERING TAVERN  {flame}✦{flame}"),
        Style::bold(GOLD),
    );
    c.center(
        1,
        "~ cast Sending to a friend; no one else will hear ~",
        Style::fg(DIM),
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
            "Your party is empty. Trade sigils with a friend: press s to show yours, r to \
             recruit someone with theirs.",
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
        let reach = if p.invite.addr.is_some() {
            "can be reached"
        } else {
            "no address"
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
    c.center(
        fy,
        "Enter cast Sending · a attune (await a Sending) · s your sigil · r recruit",
        Style::fg(DIM),
    );
    c.center(
        fy + 1,
        "c character sheet · q leave the tavern",
        Style::fg(DIM),
    );
}

fn show_sigil(term: &mut Term, me: &Identity) -> Result<()> {
    let addr = lan_ip().map(|ip| SocketAddr::new(ip, DEFAULT_PORT).to_string());
    let sigil = Invite {
        id: me.public,
        addr: addr.clone(),
    }
    .encode();
    let mut note = String::new();
    loop {
        let mut c = term.canvas();
        draw_backdrop(&mut c);
        let (x, y, w) = panel(&mut c, 78, 18, "YOUR SIGIL");
        let mut row = y;
        row += c.para(
            x,
            row,
            w,
            "Give this to a friend out of band: in person, or over a messenger you \
             already trust. With it they can add you to their party and cast Sending to you.",
            Style::fg(PARCHMENT),
        ) + 1;
        row += c.para(x, row, w, &sigil, Style::bold(GOLD)) + 1;
        let where_ = match &addr {
            Some(a) => format!(
                "It points at {a}, this computer on your local network. For calls across \
                 the internet, run `{APP_NAME} sigil --addr host:port` or `--stun`."
            ),
            None => format!("It has no address yet; use `{APP_NAME} sigil --addr host:port`."),
        };
        row += c.para(x, row, w, &where_, Style::fg(DIM)) + 1;
        c.text(x, row, &note, Style::fg(EMERALD));
        c.text(
            x,
            row + 2,
            "y: copy to clipboard   any other key: back",
            Style::fg(DIM),
        );
        term.present(c)?;
        match poll(Duration::from_millis(250))? {
            Some(Input::Resize) => term.invalidate(),
            Some(i) => match pressed(&i) {
                Some(KeyCode::Char('y')) => {
                    note = if copy_to_clipboard(&sigil) {
                        "Copied.".into()
                    } else {
                        "Couldn't reach a clipboard; select the text with your mouse.".into()
                    }
                }
                Some(_) => return Ok(()),
                None if i == Input::Quit => return Ok(()),
                None => {}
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
        c.text(x, y + 12, "Enter: continue   Esc: cancel", Style::fg(DIM));
        term.present(c)?;
        let Some(input) = poll(Duration::from_millis(60))? else {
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
        draw_backdrop(&mut c);
        let (x, y, w) = panel(&mut c, 70, 14, title);
        let mut row = y;
        for l in lines {
            row += c.para(x, row, w, l, Style::fg(PARCHMENT));
        }
        let t = start.elapsed().as_millis() as usize / 120;
        let ring: String = (0..12)
            .map(|i| "ᚠᚢᚦᚨᚱᚲᚷᚹᚺᚾᛁᛃ".chars().nth((i + t) % 12).unwrap())
            .collect();
        c.center_in(x, w, row + 2, &ring, Style::bold(ARCANE));
        c.center_in(
            x,
            w,
            row + 4,
            &format!("{}s", start.elapsed().as_secs()),
            Style::fg(DIM),
        );
        c.text(x, y + 9, "Esc: break off", Style::fg(DIM));
        term.present(c)?;
        if let Some(i) = poll(Duration::from_millis(80))? {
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
    let name = name.unwrap_or_else(|| invite.id.short());
    let sock = bind(port)?;
    let route = match &settings.relay {
        Some(r) => Route::Relay {
            relay: map_for(&sock, resolve(r, 7601)?),
            room: room_id(&me.public, &invite.id),
        },
        None => Route::Direct(map_for(
            &sock,
            invite.socket_addr().with_context(|| {
                format!("{name}'s sigil has no address; ask them for one made with --addr, or use --relay")
            })?,
        )),
    };
    let me2 = Arc::clone(me);
    let id = invite.id;
    let res = wait_screen(
        term,
        "CASTING SENDING",
        &[
            format!("You speak {name}'s name and shape the words of the spell..."),
            String::new(),
            format!("(Is {name} attuned, waiting for a Sending? They press `a` in their tavern.)"),
        ],
        None,
        move || Connection::connect(sock, &me2, id, route, Duration::from_secs(20)),
    )?;
    match res {
        None => Ok("You let the spell fade.".into()),
        Some(Err(e)) => Ok(format!(
            "The spell found no one ({e}). Is {name} attuned, and is the port reachable?"
        )),
        Some(Ok(conn)) => call_screen(term, home, hero, conn, &name, settings),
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
    if allowed.is_empty() {
        bail!("your party is empty; recruit someone first (press r in the tavern)");
    }
    let ids: Vec<PublicId> = allowed.iter().map(|(_, i)| *i).collect();
    let sock = bind(port)?;
    let punch: Vec<SocketAddr> = punch
        .iter()
        .map(|p| resolve(p, DEFAULT_PORT).map(|a| map_for(&sock, a)))
        .collect::<Result<_>>()?;
    let route = match &settings.relay {
        Some(r) if ids.len() == 1 => Some(Route::Relay {
            relay: map_for(&sock, resolve(r, 7601)?),
            room: room_id(&me.public, &ids[0]),
        }),
        Some(_) => bail!("--relay needs exactly one --from contact"),
        None => None,
    };
    let local = sock.local_addr()?;
    let names = allowed
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(", ");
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
        Some(cancel),
        move || Connection::accept_cancellable(sock, &me2, &ids, route, &punch, None, &cancel2),
    )?;
    match res {
        None => Ok("You end your attunement.".into()),
        Some(Err(e)) => Ok(format!("Attunement broke: {e}")),
        Some(Ok(conn)) => {
            let name = allowed
                .iter()
                .find(|(_, i)| *i == conn.remote)
                .map(|(n, _)| n.clone())
                .unwrap_or_default();
            call_screen(term, home, hero, conn, &name, settings)
        }
    }
}

// ---------------------------------------------------------- the call ---

struct Missive {
    from_me: bool,
    /// A note from the app itself (file offers, arrivals), not a chat line.
    note: bool,
    text: String,
}

impl Missive {
    fn note(text: String) -> Self {
        Missive {
            from_me: false,
            note: true,
            text,
        }
    }
}

fn call_screen(
    term: &mut Term,
    home: &Home,
    hero: &mut Hero,
    conn: Connection,
    name: &str,
    settings: &CallSettings,
) -> Result<String> {
    let conn = Arc::new(conn);
    let my_roll = OsDice.roll(20);
    let controls = Controls::new(settings.ptt, settings.denoise);
    // Calls open silenced so nothing goes out before you choose to speak.
    // Silent frames still flow, so the traffic looks the same either way.
    controls
        .muted
        .store(settings.start_muted, Ordering::Relaxed);
    // Always send a card packet (empty when sharing is off), so the traffic
    // looks the same whether or not you share your character.
    *controls.card.lock().unwrap() = Some(if settings.share_card {
        hero.card(my_roll)
    } else {
        String::new()
    });
    let (tx, rx) = mpsc::sync_channel(16);
    let mic = audio::open_input(settings.input.as_deref(), tx)?;
    let call = Call::start(
        conn,
        rx,
        controls.clone(),
        settings.bitrate,
        settings.jitter,
        settings
            .save_dir
            .clone()
            .unwrap_or_else(crate::transfer::default_save_dir),
    )?;
    let spk = audio::open_output(settings.output.as_deref(), call.jitter.clone())?;
    let devices = format!("Mic: {}   Speaker: {}", clean(&mic.name), clean(&spk.name));

    let started = Instant::now();
    let sn = call.conn.safety_number();
    let seal = runes(&sn);
    let route = format!(
        "{} {}",
        if call.conn.is_relayed() {
            "via a courier (relay)"
        } else {
            "direct"
        },
        call.conn.peer_addr()
    );
    let mut peer: Option<PeerCard> = None;
    let mut log: VecDeque<Missive> = VecDeque::new();
    let mut typing: Option<Field> = None;
    // A file path being typed (or dragged onto the terminal, which pastes it).
    let mut picking: Option<Field> = None;
    log.push_back(Missive::note(format!(
        "Press f to send a file or photo; drag it onto this window to paste its path. Files you accept go to {}.",
        call.files.save_dir().display()
    )));
    let mut tick = 0u64;
    let end = loop {
        tick += 1;
        let mut ended: Option<String> = None;
        while let Ok(ev) = call.events.try_recv() {
            match ev {
                CallEvent::Text(t) => {
                    log.push_back(Missive {
                        from_me: false,
                        note: false,
                        text: clean(&t),
                    });
                }
                CallEvent::Card(c) => {
                    if peer.is_none() {
                        peer = PeerCard::parse(&c);
                    }
                }
                CallEvent::PeerHungUp => ended = Some(format!("{name} ended the spell.")),
                CallEvent::TimedOut => {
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
                    clean(&path.display().to_string())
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

        let mut c = term.canvas();
        draw_call(
            &mut c,
            &CallView {
                hero,
                peer: peer.as_ref(),
                name,
                route: &route,
                sn: &sn,
                seal: &seal,
                my_roll,
                since: started.elapsed(),
                call: &call,
                controls: &controls,
                log: &log,
                typing: typing.as_ref(),
                picking: picking.as_ref(),
                devices: &devices,
                hold_ptt: term.key_release,
                tick,
            },
        );
        term.present(c)?;

        let Some(input) = poll(Duration::from_millis(50))? else {
            continue;
        };
        if input == Input::Quit {
            break Some("You end the spell.".into());
        }
        if input == Input::Resize {
            term.invalidate();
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
                    let shown = clean(&path.display().to_string());
                    log.push_back(Missive::note(match call.files.send_file(&path) {
                        Ok(_) => format!("Offered {shown} to {name}; waiting for them to accept."),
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
                    match call.conn.send_text(&msg) {
                        Ok(()) => log.push_back(Missive {
                            from_me: true,
                            note: false,
                            text: clean(&msg),
                        }),
                        Err(e) => log.push_back(Missive {
                            from_me: true,
                            note: false,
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
                let shown = clean(&path.display().to_string());
                log.push_back(Missive::note(match call.files.send_file(&path) {
                    Ok(_) => format!("Offered {shown} to {name}; waiting for them to accept."),
                    Err(e) => format!("Not sent: {}", clean(&e.to_string())),
                }));
            }
            continue;
        }
        let Input::Key(k) = input else { continue };
        match (k.code, k.kind) {
            (KeyCode::Char(' '), KeyEventKind::Press) if term.key_release => {
                controls.talk.store(true, Ordering::Relaxed)
            }
            (KeyCode::Char(' '), KeyEventKind::Release) if term.key_release => {
                controls.talk.store(false, Ordering::Relaxed)
            }
            (KeyCode::Char(' '), KeyEventKind::Press) => Controls::toggle(&controls.talk),
            (_, KeyEventKind::Release) | (_, KeyEventKind::Repeat) => {}
            (KeyCode::Char('m'), _) => Controls::toggle(&controls.muted),
            (KeyCode::Char('v'), _) => Controls::toggle(&controls.ptt_mode),
            (KeyCode::Char('n'), _) => Controls::toggle(&controls.denoise),
            (KeyCode::Char('t'), _) => typing = Some(Field::new(sending_proto::packet::MAX_TEXT)),
            (KeyCode::Char('f'), _) => picking = Some(Field::new(4096)),
            (KeyCode::Char('y'), _) => {
                if let Some(o) = call.files.pending_offers().first() {
                    log.push_back(Missive::note(match call.files.accept(o.id) {
                        Ok(()) => format!("Receiving {}...", clean(&o.name)),
                        Err(e) => format!("Can't accept: {}", clean(&e.to_string())),
                    }));
                }
            }
            (KeyCode::Char('x'), _) => {
                if let Some(o) = call.files.pending_offers().first() {
                    let _ = call.files.cancel(o.id);
                    log.push_back(Missive::note(format!("Declined {}.", clean(&o.name))));
                }
            }
            (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => break Some("You end the spell.".into()),
            _ => {}
        }
    };
    drop(mic);
    drop(spk);
    call.hang_up();

    let secs = started.elapsed().as_secs();
    let reward = hero.award(secs, my_roll);
    // A failed save costs XP, not the call; report it rather than crash.
    let saved = crate::config::write_private(&home.sheet_path(), &hero.to_file_string());
    reward_screen(term, hero, &reward, end.as_deref().unwrap_or(""), secs)?;
    if let Err(e) = saved {
        return Ok(format!("Couldn't save your XP: {e}"));
    }
    Ok(end.unwrap_or_default())
}

struct CallView<'a> {
    hero: &'a Hero,
    peer: Option<&'a PeerCard>,
    name: &'a str,
    route: &'a str,
    sn: &'a str,
    seal: &'a str,
    my_roll: u32,
    since: Duration,
    call: &'a Call,
    controls: &'a Controls,
    log: &'a VecDeque<Missive>,
    typing: Option<&'a Field>,
    picking: Option<&'a Field>,
    devices: &'a str,
    hold_ptt: bool,
    tick: u64,
}

fn meter(v: f32, width: usize) -> String {
    let n = ((v.clamp(0.0, 1.0)).sqrt() * width as f32) as usize;
    format!("{}{}", "▮".repeat(n), "·".repeat(width - n.min(width)))
}

fn draw_call(c: &mut Canvas, v: &CallView) {
    let w = c.w.min(100);
    let x0 = c.w.saturating_sub(w) / 2;
    let secs = v.since.as_secs();
    c.center(
        0,
        &format!(
            "✦ SENDING ✦  linked with {} · {} · {:02}:{:02}",
            v.name,
            v.route,
            secs / 60,
            secs % 60
        ),
        Style::bold(GOLD),
    );

    // Two cards.
    let cw = (w / 2).saturating_sub(1);
    let top = 2u16;
    c.frame(x0, top, cw, 9, "YOU", Style::fg(GOLD));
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
    c.frame(px, top, cw, 9, v.name, Style::fg(GOLD));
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

    // Opening rolls.
    let ry = top + 10;
    let tumbling = v.since < Duration::from_millis(1200);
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

    // The seal.
    let sy = ry + 3;
    c.text(x0, sy, "Runic seal ", Style::fg(DIM));
    c.text(x0 + 11, sy, v.seal, Style::bold(ARCANE));
    c.text(x0, sy + 1, "Safety no. ", Style::fg(DIM));
    c.text(x0 + 11, sy + 1, v.sn, Style::bold(INK));
    c.text(
        x0,
        sy + 2,
        "Read the first digits aloud to each other. If they differ, an impostor walks among you: hang up.",
        Style::fg(DIM),
    );

    // Meters.
    let my = sy + 4;
    let ctl = v.controls;
    let j = v.call.jitter.lock().unwrap();
    let st = j.stats;
    let total = (st.played + st.fec + st.concealed).max(1);
    let loss = 100.0 * (st.fec + st.concealed) as f64 / total as f64;
    let (state, sstyle) = if ctl.muted.load(Ordering::Relaxed) {
        ("SILENCED", Style::bold(BLOOD))
    } else if ctl.transmitting.load(Ordering::Relaxed) {
        ("● SPEAKING", Style::bold(EMERALD))
    } else {
        ("  quiet", Style::fg(DIM))
    };
    let mode = if ctl.ptt_mode.load(Ordering::Relaxed) {
        "concentration (push-to-talk)"
    } else {
        "open voice"
    };
    let mut x = c.text(x0, my, &format!("{state:<11}"), sstyle);
    x = c.text(x, my, "you ", Style::fg(DIM));
    x = c.text(x, my, &meter(ctl.mic_level(), 8), Style::fg(EMERALD));
    x = c.text(x + 2, my, &format!("{} ", v.name), Style::fg(DIM));
    x = c.text(x, my, &meter(j.level, 8), Style::fg(SKY));
    drop(j);
    let weave = if loss > 5.0 {
        Style::bold(BLOOD)
    } else {
        Style::fg(DIM)
    };
    x = c.text(x + 2, my, &format!("weave loss {loss:.1}%"), weave);
    let _ = x;
    c.text(
        x0,
        my + 1,
        &format!(
            "{mode} · noise ward {}",
            if ctl.denoise.load(Ordering::Relaxed) {
                "up"
            } else {
                "down"
            }
        ),
        Style::fg(DIM),
    );

    // Files in flight, one bar each, just above the footer.
    let files = v.call.files.progress();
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
    let ly = my + 3;
    if bottom > ly + 2 {
        c.frame(
            x0,
            ly,
            w,
            bottom - ly,
            "MISSIVES",
            Style::fg(Color::AnsiValue(94)),
        );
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
        c.text(
            x0,
            fy + 1,
            "Type a path or drag a file onto this window · Enter send · Esc cancel",
            Style::fg(DIM),
        );
    } else if let (Some(o), None) = (offer, v.typing) {
        c.text(
            x0,
            fy,
            &format!(
                "{} offers {} ({}) · y accept · x decline",
                v.name,
                clean(&o.name),
                human_size(o.size)
            ),
            Style::bold(EMBER),
        );
        c.text(
            x0,
            fy + 1,
            "Encrypted end to end, like your voice. Only accept files you expect.",
            Style::fg(DIM),
        );
    } else if let Some(f) = v.typing {
        c.text(x0, fy, "Write a missive: ", Style::fg(GOLD));
        f.draw(c, x0 + 17, fy, w.saturating_sub(17), v.tick);
        c.text(x0, fy + 1, "Enter send · Esc cancel", Style::fg(DIM));
    } else {
        let talk = if v.hold_ptt {
            "hold space speak"
        } else {
            "space speak on/off"
        };
        c.text(
            x0,
            fy,
            &format!(
                "m silence · v voice/concentration · {talk} · n noise ward · t missive · f send file · q end"
            ),
            Style::fg(DIM),
        );
        c.text(x0, fy + 1, v.devices, Style::fg(Color::AnsiValue(238)));
    }
}

use crate::transfer::{human_size, Direction, Phase};
use crossterm::style::Color;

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
        c.center_in(x, w, y, why, Style::fg(PARCHMENT));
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
            let glow = if start.elapsed().as_millis() / 300 % 2 == 0 {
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
        if let Some(i) = poll(Duration::from_millis(150))? {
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
