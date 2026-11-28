use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{execute, terminal};
use sending::call::{Call, CallEvent, Controls};
use sending::codec::DEFAULT_BITRATE;
use sending::config::{Contact, Home};
use sending::{audio, APP_NAME};
use sending_proto::identity::{safety_number, Invite, PublicId};
use sending_proto::relay::room_id;
use sending_proto::session::{Connection, Route};
use sending_proto::{stun, DEFAULT_PORT};
use std::io::Write;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = APP_NAME, version, about = "Private, peer-to-peer, end-to-end encrypted voice calls")]
struct Cli {
    /// Config directory (identity + contacts). Default: your OS config dir.
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show your ID (creates one on first run).
    Id,
    /// Print an invite to give a friend (out of band: in person, Signal, ...).
    Invite {
        /// Address they should call you on, e.g. 192.168.1.20:7600 or my.host:7600.
        #[arg(long)]
        addr: Option<String>,
        /// Ask a STUN server for your public address (tells that server your IP).
        #[arg(long, value_name = "HOST:PORT", num_args = 0..=1, default_missing_value = "stun.l.google.com:19302")]
        stun: Option<String>,
        /// Local UDP port you will listen on.
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Save a friend's invite under a short name.
    Add { name: String, invite: String },
    /// List saved contacts.
    Contacts,
    /// List audio devices.
    Devices,
    /// Wait for a call from a contact.
    Listen {
        /// Only accept these contacts (default: all saved contacts).
        #[arg(long = "from")]
        from: Vec<String>,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// Send hole-punching packets to the caller's public address.
        #[arg(long, value_name = "HOST:PORT")]
        punch: Vec<String>,
        #[command(flatten)]
        opts: CallOpts,
    },
    /// Call a contact (by name) or an invite.
    Call {
        who: String,
        /// Local UDP port (0 = any).
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[command(flatten)]
        opts: CallOpts,
    },
}

#[derive(Args, Clone)]
struct CallOpts {
    /// Push-to-talk instead of voice activation.
    #[arg(long)]
    ptt: bool,
    /// Input device (substring match; see `devices`).
    #[arg(long)]
    input: Option<String>,
    /// Output device (substring match).
    #[arg(long)]
    output: Option<String>,
    /// Disable noise suppression.
    #[arg(long)]
    no_denoise: bool,
    /// Opus bitrate in bits/s (constant bitrate).
    #[arg(long, default_value_t = DEFAULT_BITRATE)]
    bitrate: i32,
    /// Jitter buffer in 20 ms frames (higher = smoother on bad networks, more delay).
    #[arg(long, default_value_t = 3)]
    jitter: usize,
    /// Use a relay (only when a direct connection is impossible). It sees ciphertext only.
    #[arg(long, value_name = "HOST:PORT")]
    relay: Option<String>,
}

fn resolve(addr: &str, default_port: u16) -> Result<SocketAddr> {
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    let home = Home::new(cli.home)?;
    let (me, created) = home.identity()?;
    if created {
        println!(
            "A new identity was created for you. Its private key never leaves {}.",
            home.dir.display()
        );
        println!("Speak, and they will hear you; no one else.\n");
    }
    match cli.cmd {
        Cmd::Id => {
            println!("Your ID: {}", me.public);
        }
        Cmd::Invite {
            addr,
            stun: stun_server,
            port,
        } => {
            let addr = match (addr, stun_server) {
                (Some(a), _) => Some(a),
                (None, Some(s)) => {
                    let sock = UdpSocket::bind(("0.0.0.0", port))?;
                    let server = resolve(&s, 3478)?;
                    let public = stun::discover(&sock, server, Duration::from_secs(3))?;
                    eprintln!("STUN says your public address is {public} (the port is only valid while your NAT keeps this mapping).");
                    Some(public.to_string())
                }
                (None, None) => None,
            };
            println!(
                "{}",
                Invite {
                    id: me.public,
                    addr
                }
                .encode()
            );
        }
        Cmd::Add { name, invite } => {
            let invite = Invite::parse(&invite).map_err(|e| anyhow::anyhow!("{e}"))?;
            if invite.id == me.public {
                bail!("that's your own invite");
            }
            println!("Saved {name}.");
            println!(
                "Safety number with {name}: {}",
                safety_number(&me.public, &invite.id)
            );
            println!("Compare it with them (in person or by voice) to be sure the invite wasn't swapped.");
            home.save_contact(Contact { name, invite })?;
        }
        Cmd::Contacts => {
            for c in home.contacts()? {
                println!(
                    "{:<12} {}  safety {}",
                    c.name,
                    c.invite.encode(),
                    &safety_number(&me.public, &c.invite.id)[..11]
                );
            }
        }
        Cmd::Devices => {
            let (ins, outs) = audio::list_devices()?;
            println!("Inputs:");
            for d in ins {
                println!("  {d}");
            }
            println!("Outputs:");
            for d in outs {
                println!("  {d}");
            }
        }
        Cmd::Listen {
            from,
            port,
            punch,
            opts,
        } => {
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
                bail!("no contacts to accept calls from; add one with `{APP_NAME} add <name> <invite>`");
            }
            let ids: Vec<PublicId> = allowed.iter().map(|(_, i)| *i).collect();
            let sock = Arc::new(
                UdpSocket::bind(("::", port)).or_else(|_| UdpSocket::bind(("0.0.0.0", port)))?,
            );
            let punch: Vec<SocketAddr> = punch
                .iter()
                .map(|p| resolve(p, DEFAULT_PORT).map(|a| map_for(&sock, a)))
                .collect::<Result<_>>()?;
            let route = match &opts.relay {
                Some(r) if ids.len() == 1 => Some(Route::Relay {
                    relay: map_for(&sock, resolve(r, 7601)?),
                    room: room_id(&me.public, &ids[0]),
                }),
                Some(_) => bail!("--relay needs exactly one --from contact"),
                None => None,
            };
            println!(
                "Listening on UDP {} for: {}",
                sock.local_addr()?,
                allowed
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            println!("(Strangers get no reply at all.) Ctrl-C to stop.");
            let conn = Connection::accept(sock, &me, &ids, route, &punch, None)?;
            let name = allowed
                .iter()
                .find(|(_, i)| *i == conn.remote)
                .map(|(n, _)| n.clone())
                .unwrap_or_default();
            run_call(conn, &name, &opts)?;
        }
        Cmd::Call { who, port, opts } => {
            let (name, invite) = home.resolve(&who)?;
            let name = name.unwrap_or_else(|| invite.id.short());
            let sock = Arc::new(
                UdpSocket::bind(("::", port)).or_else(|_| UdpSocket::bind(("0.0.0.0", port)))?,
            );
            let route = match &opts.relay {
                Some(r) => Route::Relay {
                    relay: resolve(r, 7601)?,
                    room: room_id(&me.public, &invite.id),
                },
                None => Route::Direct(invite.socket_addr().with_context(|| {
                    format!(
                        "{name}'s invite has no address; ask for one with --addr, or use --relay"
                    )
                })?),
            };
            let route = match route {
                // A dual-stack socket needs IPv4 targets as v4-mapped addresses.
                Route::Direct(a) => Route::Direct(map_for(&sock, a)),
                Route::Relay { relay, room } => Route::Relay {
                    relay: map_for(&sock, relay),
                    room,
                },
            };
            println!("Calling {name}...");
            let conn = Connection::connect(sock, &me, invite.id, route, Duration::from_secs(20))
                .map_err(|e| {
                    anyhow::anyhow!("{e} (is {name} listening, and is the port reachable?)")
                })?;
            run_call(conn, &name, &opts)?;
        }
    }
    Ok(())
}

fn map_for(sock: &UdpSocket, a: SocketAddr) -> SocketAddr {
    match (sock.local_addr(), a) {
        (Ok(SocketAddr::V6(_)), SocketAddr::V4(v4)) => {
            SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port())
        }
        _ => a,
    }
}

struct RawGuard;
impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = execute!(
            std::io::stdout(),
            crossterm::event::PopKeyboardEnhancementFlags
        );
        let _ = terminal::disable_raw_mode();
    }
}

fn run_call(conn: Connection, name: &str, opts: &CallOpts) -> Result<()> {
    let conn = Arc::new(conn);
    println!(
        "Connected to {name} ({}{}).",
        conn.peer_addr(),
        if conn.is_relayed() {
            ", via relay"
        } else {
            ", direct"
        }
    );
    println!("Safety number: {}", conn.safety_number());
    println!("Read the first few digits to each other. If they differ, hang up.\n");

    let controls = Controls::new(opts.ptt, !opts.no_denoise);
    let (tx, rx) = mpsc::sync_channel(16);
    let mic = audio::open_input(opts.input.as_deref(), tx)?;
    let call = Call::start(conn, rx, controls.clone(), opts.bitrate, opts.jitter)?;
    let spk = audio::open_output(opts.output.as_deref(), call.jitter.clone())?;
    println!(
        "Mic: {} ({} Hz)   Speaker: {} ({} Hz)",
        mic.name, mic.rate, spk.name, spk.rate
    );

    terminal::enable_raw_mode()?;
    let _guard = RawGuard;
    // Real key-release events (true hold-to-talk) where the terminal supports it.
    let hold_ptt = terminal::supports_keyboard_enhancement().unwrap_or(false);
    if hold_ptt {
        let _ = execute!(
            std::io::stdout(),
            crossterm::event::PushKeyboardEnhancementFlags(
                crossterm::event::KeyboardEnhancementFlags::REPORT_EVENT_TYPES
            )
        );
    }
    let ptt_help = if hold_ptt {
        "hold space: talk"
    } else {
        "space: talk on/off"
    };
    print!("Keys: m mute · v voice-activation/push-to-talk · {ptt_help} · n noise suppression · t text · q hang up\r\n");

    let mut typing: Option<String> = None;
    let mut last_status = Instant::now() - Duration::from_secs(1);
    let mut out = std::io::stdout();
    let end = loop {
        if let Ok(ev) = call.events.try_recv() {
            match ev {
                CallEvent::Text(t) => print!("\r\x1b[2K{name}: {t}\r\n"),
                CallEvent::PeerHungUp => break format!("{name} hung up."),
                CallEvent::TimedOut => break "Connection lost.".to_string(),
                CallEvent::Error(e) => break format!("Error: {e}"),
            }
        }
        if controls.stop.load(Ordering::Relaxed) {
            break "Call ended.".into();
        }
        if event::poll(Duration::from_millis(50))? {
            if let TermEvent::Key(k) = event::read()? {
                let ctrl_c =
                    k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c');
                if ctrl_c {
                    break "You hung up.".into();
                }
                if let Some(buf) = typing.as_mut() {
                    if k.kind == KeyEventKind::Release {
                        continue;
                    }
                    match k.code {
                        KeyCode::Enter => {
                            let msg = typing.take().unwrap();
                            if !msg.trim().is_empty() {
                                if let Err(e) = call.conn.send_text(&msg) {
                                    print!("\r\x1b[2K(not sent: {e})\r\n");
                                } else {
                                    print!("\r\x1b[2Kyou: {msg}\r\n");
                                }
                            }
                        }
                        KeyCode::Esc => typing = None,
                        KeyCode::Backspace => {
                            buf.pop();
                        }
                        KeyCode::Char(c) => buf.push(c),
                        _ => {}
                    }
                    last_status = Instant::now() - Duration::from_secs(1);
                    continue;
                }
                match (k.code, k.kind) {
                    (KeyCode::Char(' '), KeyEventKind::Press) if hold_ptt => {
                        controls.talk.store(true, Ordering::Relaxed)
                    }
                    (KeyCode::Char(' '), KeyEventKind::Release) if hold_ptt => {
                        controls.talk.store(false, Ordering::Relaxed)
                    }
                    (KeyCode::Char(' '), KeyEventKind::Press) => Controls::toggle(&controls.talk),
                    (_, KeyEventKind::Release) | (_, KeyEventKind::Repeat) => {}
                    (KeyCode::Char('m'), _) => Controls::toggle(&controls.muted),
                    (KeyCode::Char('v'), _) => Controls::toggle(&controls.ptt_mode),
                    (KeyCode::Char('n'), _) => Controls::toggle(&controls.denoise),
                    (KeyCode::Char('t'), _) => typing = Some(String::new()),
                    (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => break "You hung up.".into(),
                    _ => {}
                }
            }
        }
        if last_status.elapsed() > Duration::from_millis(200) {
            last_status = Instant::now();
            let line = if let Some(t) = &typing {
                format!("message (Enter send, Esc cancel): {t}")
            } else {
                let j = call.jitter.lock().unwrap();
                let st = j.stats;
                let total = (st.played + st.fec + st.concealed).max(1);
                let loss = 100.0 * (st.fec + st.concealed) as f64 / total as f64;
                let meter = |v: f32| {
                    let n = ((v.clamp(0.0, 1.0)).sqrt() * 8.0) as usize;
                    format!("{:<8}", "▮".repeat(n))
                };
                let mode = if controls.ptt_mode.load(Ordering::Relaxed) {
                    "PTT"
                } else {
                    "VOX"
                };
                let state = if controls.muted.load(Ordering::Relaxed) {
                    "MUTED"
                } else if controls.transmitting.load(Ordering::Relaxed) {
                    "● TALKING"
                } else {
                    "  quiet"
                };
                format!(
                    "{state:<9} {mode} you {} {name} {} loss {loss:.1}%  ns {}",
                    meter(controls.mic_level()),
                    meter(j.level),
                    if controls.denoise.load(Ordering::Relaxed) {
                        "on"
                    } else {
                        "off"
                    }
                )
            };
            print!("\r\x1b[2K{line}");
            out.flush()?;
        }
    };
    drop(mic);
    drop(spk);
    call.hang_up();
    drop(_guard);
    println!("\r\x1b[2K{end}");
    Ok(())
}
