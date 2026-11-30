use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use sending::codec::DEFAULT_BITRATE;
use sending::config::{Contact, Home};
use sending::hero::{self, Hero};
use sending::table::{self, CallSettings, TavernAction};
use sending::tui::{self, Term};
use sending::{audio, APP_NAME};
use sending_proto::identity::{safety_number, Identity, Invite};
use sending_proto::{stun, DEFAULT_PORT};
use std::io::IsTerminal;
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Program version and the wire protocol it speaks (everyone you call needs
/// the same protocol).
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (protocol 2)");

#[derive(Parser)]
#[command(
    name = APP_NAME,
    version = VERSION,
    about = "Private, peer-to-peer, end-to-end encrypted voice calls, cast like a spell.\n\
             Run with no command to enter the tavern."
)]
struct Cli {
    /// Config directory (identity, contacts, character). Default: your OS config dir.
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show your ID (creates one on first run).
    Id,
    /// Invite a friend: prints the two lines to send them (install + join).
    #[command(visible_alias = "sigil")]
    Invite {
        /// Address they should call you on, e.g. 192.168.1.20:7600 or my.host:7600
        /// (default: every address this computer has: home network, Tailscale,
        /// and the public one if your router opens the port).
        #[arg(long)]
        addr: Option<String>,
        /// Print a plain, reusable sigil without a one-time join code.
        #[arg(long)]
        plain: bool,
        /// Ask a STUN server for your public address (tells that server your IP).
        #[arg(long, value_name = "HOST:PORT", num_args = 0..=1, default_missing_value = "stun.l.google.com:19302")]
        stun: Option<String>,
        /// Local UDP port you will listen on.
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
    },
    /// Join a friend with the line they sent you: `sending join '<code>'`.
    Join {
        /// The whole line your friend sent, e.g. 'sending:abcd...@192.168.1.20:7600#k3x...'
        /// (keep the quotes).
        code: String,
        #[command(flatten)]
        opts: CallOpts,
    },
    /// Add a friend to your party from their sigil.
    #[command(visible_alias = "recruit")]
    Add {
        /// What you'll call them: one word (letters, digits, - _ . ').
        name: String,
        /// Their sigil, `sending:<id>@<addresses>` (from `sending invite --plain`).
        invite: String,
    },
    /// List your party.
    #[command(visible_alias = "party")]
    Contacts,
    /// List audio devices.
    Devices,
    /// Choose your push-to-talk key: `sending ptt-key` (then press it) or
    /// `sending ptt-key f13`.
    PttKey {
        /// A key name: space, tab, f1-f24, insert, home, end, pageup, pagedown,
        /// arrows, or one character (not m s v e n t f q y x w).
        key: Option<String>,
    },
    /// Set your own relay (e.g. on a Raspberry Pi): `sending relay host:port`,
    /// `sending relay off`, or just `sending relay` to show it.
    Relay {
        /// host:port of your relay (port 7601 if left out), or `off`.
        target: Option<String>,
    },
    /// Protect your identity key with a passphrase (or change or remove it).
    Passphrase,
    /// Show your character sheet.
    Hero,
    /// Check what matters for reaching friends: your port, your addresses,
    /// your router and your relay. Asks your router for its public address
    /// (unless --no-router) and your relay who you are (if you have one).
    #[command(visible_alias = "scry")]
    Doctor {
        /// The UDP port you attune on.
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// Relay to check (default: yours, from `sending relay`).
        #[arg(long, value_name = "HOST:PORT")]
        relay: Option<String>,
        /// Don't ask the router anything.
        #[arg(long)]
        no_router: bool,
    },
    /// Attune: wait for a Sending from your party.
    #[command(visible_alias = "attune")]
    Listen {
        /// Only accept these contacts (default: your whole party).
        #[arg(long = "from")]
        from: Vec<String>,
        /// UDP port to listen on (friends' invites name it).
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        /// Send hole-punching packets to the caller's public address.
        #[arg(long, value_name = "HOST:PORT")]
        punch: Vec<String>,
        #[command(flatten)]
        opts: CallOpts,
    },
    /// Cast Sending: call a party member (by name) or a sigil.
    #[command(visible_alias = "cast")]
    Call {
        /// A name from `sending party`, or a sigil.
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
    /// Voice activation (your voice opens the mic) instead of push-to-talk.
    #[arg(long)]
    vox: bool,
    /// Push-to-talk (the default; kept for older scripts).
    #[arg(long, hide = true)]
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
    /// Opus bitrate in bits/s, 8000-128000 (constant bitrate).
    #[arg(long, default_value_t = DEFAULT_BITRATE,
          value_parser = clap::value_parser!(i32).range(8_000..=128_000))]
    bitrate: i32,
    /// Smallest jitter buffer, in 20 ms frames (1-12). It grows by itself
    /// when packets arrive unevenly and shrinks back when they don't.
    #[arg(long, default_value_t = 3,
          value_parser = clap::value_parser!(u8).range(1..=12))]
    jitter: u8,
    /// Use a relay (only when a direct connection is impossible). It sees ciphertext only.
    #[arg(long, value_name = "HOST:PORT")]
    relay: Option<String>,
    /// Don't send your character card to the person you're talking to.
    #[arg(long)]
    no_card: bool,
    /// Folder for files you accept during a call (default: your Downloads folder).
    #[arg(long, value_name = "DIR")]
    save_dir: Option<std::path::PathBuf>,
    /// Start with your microphone live instead of silenced.
    #[arg(long)]
    unmuted: bool,
    /// Turn off echo cancellation (only if you always use headphones).
    #[arg(long)]
    no_echo_cancel: bool,
    /// Turn off automatic gain (quiet mics stay quiet).
    #[arg(long)]
    no_agc: bool,
    /// Start with sound on (hear them right away) instead of off.
    #[arg(long)]
    sound_on: bool,
    /// Don't ask your router to open the port while waiting for a call.
    #[arg(long)]
    no_router: bool,
}

impl CallOpts {
    fn settings(&self, home: &Home) -> CallSettings {
        let mut s = CallSettings {
            ptt: !self.vox,
            ptt_key: crossterm::event::KeyCode::Char(' '),
            input: self.input.clone(),
            output: self.output.clone(),
            denoise: !self.no_denoise,
            bitrate: self.bitrate,
            jitter: self.jitter as usize,
            relay: self.relay.clone(),
            share_card: !self.no_card,
            save_dir: self.save_dir.clone(),
            start_muted: !self.unmuted,
            start_deafened: !self.sound_on,
            echo_cancel: !self.no_echo_cancel,
            agc: !self.no_agc,
            open_router_port: !self.no_router,
        };
        table::apply_prefs(home, &mut s);
        s
    }
}

fn need_terminal() -> Result<()> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        bail!("{APP_NAME} needs an interactive terminal for this");
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let home = Home::new(cli.home)?;
    let (me, created) = home.identity_with(&mut |prompt| Ok(tui::read_secret(prompt)?))?;
    let me = Arc::new(me);
    let welcome = created.then(|| {
        let dir = home.dir.display().to_string();
        let dir = match dirs::home_dir().map(|h| h.display().to_string()) {
            Some(h) if dir.starts_with(&h) => format!("~{}", &dir[h.len()..]),
            _ => dir,
        };
        format!("A new identity was forged for you. Its private key stays in {dir}.")
    });
    let Some(cmd) = cli.cmd else {
        need_terminal()?;
        return run_tavern(&home, &me, welcome);
    };
    if let Some(w) = &welcome {
        println!("{w}\nSpeak, and they will hear you; no one else.\n");
    }
    match cmd {
        Cmd::Id => println!("Your ID: {}", me.public),
        Cmd::PttKey { key } => {
            let code = match key {
                Some(k) => tui::parse_key(&k).with_context(|| {
                    format!("`{k}` can't be the push-to-talk key (try space, tab, f13, or a symbol like `); m s v e n t f q y x w are taken")
                })?,
                None => {
                    let now = home.ptt_key().unwrap_or_else(|| "space".into());
                    println!("Push-to-talk key is now: {now}");
                    println!("Press the key you want to hold to talk (Esc to keep it):");
                    match tui::read_one_key()? {
                        None => return Ok(()),
                        Some(k) if tui::ptt_key_allowed(k) => k,
                        Some(k) => bail!(
                            "{} is already used on the call screen; pick another",
                            tui::key_name(k)
                        ),
                    }
                }
            };
            home.set_ptt_key(&tui::key_name(code))?;
            println!("Push-to-talk key set to {}.", tui::key_name(code));
            println!("Holding works in terminals that report key releases (Ghostty, kitty, WezTerm); elsewhere a tap turns talking on and off.");
        }
        Cmd::Relay { target } => match target.as_deref() {
            None => match home.default_relay()? {
                Some(r) => println!("Your relay: {r}"),
                None => println!("No relay set. Set one with `{APP_NAME} relay host:port`."),
            },
            Some("off") | Some("none") => {
                home.set_default_relay(None)?;
                println!("Relay removed. Calls go direct only (home network, Tailscale, open ports).");
            }
            Some(r) => {
                let r = if r.contains(':') { r.to_string() } else { format!("{r}:7601") };
                table::resolve(&r, 7601)
                    .with_context(|| format!("can't find {r}; check the name and that it resolves"))?;
                home.set_default_relay(Some(&r))?;
                println!("Relay set to {r}.");
                println!("New invites include it, and calls fall back to it (then try to punch through to direct) when no direct path works.");
            }
        },
        Cmd::Passphrase => {
            let sealed = home.identity_is_sealed()?;
            println!(
                "{}",
                if sealed {
                    "Your identity key is protected. Enter a new passphrase to change it, or \
                     leave it empty to remove the protection."
                } else {
                    "Protect your identity key: anyone who copies it from this computer could \
                     pose as you. With a passphrase, Sending asks for it each time it starts."
                }
            );
            let new = tui::read_secret("New passphrase (empty = no passphrase): ")?;
            if new.is_empty() {
                if sealed {
                    home.set_passphrase(&me, None)?;
                    println!("Passphrase removed. Your key is stored unprotected again.");
                } else {
                    println!("No change.");
                }
            } else {
                if new.chars().count() < 8 {
                    bail!("use at least 8 characters (a few words is best)");
                }
                let again = tui::read_secret("Type it again: ")?;
                if *again != *new {
                    bail!("the two didn't match; nothing changed");
                }
                home.set_passphrase(&me, Some(&new))?;
                println!(
                    "Done. Sending will ask for this passphrase each time it starts. \
                     If you forget it there is no way back: you'd make a new identity and \
                     your friends would invite you again."
                );
                if !sealed {
                    println!(
                        "Backups made before now (Time Machine, synced folders) still hold \
                         the unprotected key."
                    );
                }
            }
        }
        Cmd::Invite {
            addr,
            plain,
            stun: stun_server,
            port,
        } => {
            let addr = match (addr, stun_server) {
                (Some(a), _) => {
                    if !sending_proto::identity::valid_addr_list(&a) {
                        bail!("`{a}` isn't an address list; write host:port, several separated by commas (e.g. 192.168.1.20:7600,my.host:7600)");
                    }
                    Some(a)
                }
                (None, Some(s)) => {
                    let sock = UdpSocket::bind(("0.0.0.0", port))?;
                    let server = table::resolve(&s, 3478)?;
                    let public = stun::discover(&sock, server, Duration::from_secs(3))?;
                    eprintln!("STUN says your public address is {public} (the port is only valid while your NAT keeps this mapping).");
                    Some(public.to_string())
                }
                (None, None) => {
                    let public = sending::portmap::public_ip()
                        .map(|ip| std::net::SocketAddrV4::new(ip, port));
                    let all = table::invite_addresses(&home, port, public);
                    (!all.is_empty()).then(|| all.join(","))
                }
            };
            let token = if plain {
                None
            } else {
                Some(home.new_join_token(&me.public)?)
            };
            let invite = Invite {
                id: me.public,
                addr,
                token,
            }
            .encode();
            if plain {
                println!("{invite}");
            } else {
                println!("Send your friend these two lines (Signal, text, email):\n");
                println!("{}\n", table::join_message(&invite));
                println!("Then run `{APP_NAME} listen` (or press a in the tavern) and wait for them.");
                println!("The join code works once, within 7 days. Whoever has it can call you that one time, so send it privately.");
            }
        }
        Cmd::Add { name, invite } => {
            if !sending::config::valid_contact_name(&name) {
                bail!("`{name}` can't be a name: use one word of letters, digits, - _ . or ' (at most 32)");
            }
            let invite = Invite::parse(&invite).map_err(|e| {
                anyhow::anyhow!("that sigil didn't come through intact ({e}); ask your friend to send it again (it looks like `{APP_NAME}:<55 letters and digits>@<address>`)")
            })?;
            if invite.id == me.public {
                bail!("that's your own sigil");
            }
            let sn = safety_number(&me.public, &invite.id);
            home.save_contact(Contact {
                name: name.clone(),
                invite,
            })?;
            println!("{name} joined your party.");
            println!("Runic seal:    {}", hero::runes(&sn));
            println!("Safety number: {sn}");
            println!("Compare it with them (in person or by voice), at least the first six groups, to be sure the sigil wasn't swapped.");
        }
        Cmd::Contacts => {
            for c in home.contacts()? {
                println!(
                    "{:<12} {}  safety {}",
                    c.name,
                    c.invite.encode(),
                    // The first six groups: what you compare on a call.
                    &safety_number(&me.public, &c.invite.id)[..35]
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
        Cmd::Doctor {
            port,
            relay,
            no_router,
        } => doctor(&home, &me, port, relay, no_router)?,
        Cmd::Hero => match Hero::load(&home.sheet_path())? {
            Some(h) if h.is_complete() => print_sheet(&h),
            Some(_) => println!(
                "Your dice are cast but your scores aren't assigned yet. Run `{APP_NAME}` to finish."
            ),
            None => println!("You have no character yet. Run `{APP_NAME}` to create one."),
        },
        Cmd::Listen {
            from,
            port,
            punch,
            opts,
        } => {
            need_terminal()?;
            let msg = {
                let mut term = Term::enter()?;
                let Some(mut hero) = table::ensure_hero(&mut term, &home)? else {
                    return Ok(());
                };
                table::attune(
                    &mut term,
                    &home,
                    &me,
                    &mut hero,
                    &from,
                    port,
                    &punch,
                    &opts.settings(&home),
                )?
            };
            println!("{msg}");
        }
        Cmd::Join { code, opts } => {
            let inv = Invite::parse(&code)
                .map_err(|e| anyhow::anyhow!("that join line didn't come through intact ({e}); ask your friend to send it again"))?;
            if inv.id == me.public {
                bail!("that's your own join code; send it to your friend instead");
            }
            need_terminal()?;
            let msg = {
                let mut term = Term::enter()?;
                let Some(mut hero) = table::ensure_hero(&mut term, &home)? else {
                    return Ok(());
                };
                table::cast(&mut term, &home, &me, &mut hero, &code, 0, &opts.settings(&home))?
            };
            println!("{msg}");
        }
        Cmd::Call { who, port, opts } => {
            need_terminal()?;
            let msg = {
                let mut term = Term::enter()?;
                let Some(mut hero) = table::ensure_hero(&mut term, &home)? else {
                    return Ok(());
                };
                table::cast(&mut term, &home, &me, &mut hero, &who, port, &opts.settings(&home))?
            };
            println!("{msg}");
        }
    }
    Ok(())
}

fn run_tavern(home: &Home, me: &Arc<Identity>, mut flash: Option<String>) -> Result<()> {
    let mut term = Term::enter()?;
    let Some(mut hero) = table::ensure_hero(&mut term, home)? else {
        return Ok(());
    };
    let mut settings = CallSettings::default();
    table::apply_prefs(home, &mut settings);
    loop {
        let action = table::tavern(&mut term, home, me, &hero, &mut flash)?;
        let result = match action {
            TavernAction::Quit => break,
            TavernAction::Cast(who) => {
                table::cast(&mut term, home, me, &mut hero, &who, 0, &settings)
            }
            TavernAction::Attune => table::attune(
                &mut term,
                home,
                me,
                &mut hero,
                &[],
                DEFAULT_PORT,
                &[],
                &settings,
            ),
        };
        // Errors (no mic, port busy, ...) land back in the tavern, not a crash.
        flash = Some(match result {
            Ok(m) => m,
            Err(e) => format!("The spell fizzles: {e:#}"),
        });
        term.invalidate();
    }
    drop(term);
    println!("You leave the tavern. Safe travels, {}.", hero.name);
    Ok(())
}

/// `sending doctor`: one line per thing that decides who can reach you,
/// then what that means.
fn doctor(
    home: &Home,
    me: &Identity,
    port: u16,
    relay: Option<String>,
    no_router: bool,
) -> Result<()> {
    use std::io::Write;
    let line = |what: &str, mark: &str, text: &str| println!("{what:<10} {mark} {text}");
    line(
        "Version",
        "✓",
        &format!(
            "{APP_NAME} {VERSION}: friends need protocol {} too",
            sending_proto::PROTOCOL_VERSION
        ),
    );
    let sealed = home.identity_is_sealed().unwrap_or(false);
    line(
        "Identity",
        "✓",
        &format!(
            "{} ({})",
            me.public.short(),
            if sealed {
                "protected by a passphrase"
            } else {
                "not protected by a passphrase; see `sending passphrase`"
            }
        ),
    );
    let party = home.contacts()?;
    let reachable = party.iter().filter(|c| c.invite.addr.is_some()).count();
    line(
        "Party",
        if party.is_empty() { "–" } else { "✓" },
        &format!(
            "{} friend{} ({reachable} with an address to call)",
            party.len(),
            if party.len() == 1 { "" } else { "s" }
        ),
    );
    match table::bind(port) {
        Ok(_) => line(&format!("Port {port}"), "✓", "free to attune on"),
        Err(e) => line(&format!("Port {port}"), "✗", &format!("{e:#}")),
    }
    let lan = table::lan_ip().filter(|ip| !ip.is_loopback());
    match lan {
        Some(ip) => line("Home net", "✓", &ip.to_string()),
        None => line("Home net", "✗", "no network connection found"),
    }
    let ts = table::tailscale_ip();
    match ts {
        Some(ip) => line("Tailscale", "✓", &ip.to_string()),
        None => line("Tailscale", "–", "not running"),
    }
    let mut direct_ok = false;
    if no_router {
        line("Router", "–", "not asked (--no-router)");
    } else {
        print!("{:<10} … asking your router (a few seconds)\r", "Router");
        let _ = std::io::stdout().flush();
        match sending::portmap::public_ip() {
            Some(ip) if sending::portmap::is_public(ip) => {
                direct_ok = true;
                line(
                    "Router",
                    "✓",
                    &format!("public address {ip}; it opens the port while you attune"),
                );
            }
            Some(ip) => line(
                "Router",
                "✗",
                &format!(
                    "its \"public\" address {ip} is shared by your provider (CGNAT): \
                     friends elsewhere need Tailscale or a relay"
                ),
            ),
            None => line(
                "Router",
                "✗",
                "didn't answer NAT-PMP or UPnP: it won't open a port by itself",
            ),
        }
    }
    let relay = relay.or_else(|| home.default_relay().ok().flatten());
    let mut relay_ok = false;
    match &relay {
        None => line("Relay", "–", "none set (`sending relay host:port`)"),
        Some(r) => match table::resolve(r, 7601) {
            Err(e) => line("Relay", "✗", &format!("{r}: {e:#}")),
            Ok(addr) => {
                let sock = std::net::UdpSocket::bind(if addr.is_ipv4() {
                    "0.0.0.0:0"
                } else {
                    "[::]:0"
                })?;
                match sending_proto::relay::probe(&sock, addr, Duration::from_secs(3)) {
                    Ok(p) => {
                        relay_ok = true;
                        let version = if p.cookies {
                            "up to date (can run --strict)"
                        } else if p.tags {
                            "fairly new; update it for --strict"
                        } else {
                            "an older version: update it (punching through it isn't protected)"
                        };
                        line(
                            "Relay",
                            if p.cookies { "✓" } else { "!" },
                            &format!(
                                "{r} answers in {} ms, sees you as {}; {version}",
                                p.rtt.as_millis(),
                                p.seen
                            ),
                        );
                    }
                    Err(e) => line(
                        "Relay",
                        "✗",
                        &format!(
                            "{r} doesn't answer{}; is it running, with UDP {} forwarded to it?",
                            if e.kind() == std::io::ErrorKind::TimedOut {
                                String::new()
                            } else {
                                format!(" ({e})")
                            },
                            addr.port()
                        ),
                    ),
                }
            }
        },
    }
    println!();
    if lan.is_some() {
        println!("• Friends on the same network can reach you.");
    }
    if ts.is_some() {
        println!("• Friends on your tailnet can reach you through Tailscale.");
    }
    if direct_ok {
        println!("• Friends elsewhere can reach you directly while you're attuned.");
    } else if relay_ok {
        println!(
            "• Friends elsewhere reach you through your relay; calls then punch through to direct when both routers allow it."
        );
    } else {
        println!(
            "• Friends elsewhere can't reach you yet: set up a relay (see the manual) or use Tailscale."
        );
    }
    println!("• Calls only work if both clocks are right (within 15 minutes).");
    Ok(())
}

fn print_sheet(h: &Hero) {
    println!("{}", h.summary());
    for (abbr, score) in hero::ABILITIES.iter().zip(h.scores()) {
        println!(
            "  {abbr} {score:>2} ({})",
            hero::signed(hero::modifier(score))
        );
    }
    let next = (h.level() + 1).min(hero::MAX_LEVEL);
    println!(
        "  HP {}  AC {}  XP {} (level {next} at {})",
        h.hp(),
        h.ac(),
        h.xp,
        hero::xp_for_level(next)
    );
    println!(
        "  Sendings cast: {}  Natural 20s: {}",
        h.casts, h.natural_20s
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_names_the_protocol_actually_spoken() {
        assert!(
            super::VERSION.ends_with(&format!("(protocol {})", sending_proto::PROTOCOL_VERSION))
        );
    }
}
