//! Tiny optional relay. It pairs two peers that present the same room tag
//! and forwards their (already end-to-end encrypted) datagrams. It keeps no
//! logs of traffic, stores nothing on disk, and cannot decrypt anything.

use clap::Parser;
use sending_proto::relay::{Action, RelayState};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "sending-relay",
    version,
    about = "Blind UDP relay for sending (sees only ciphertext)"
)]
struct Args {
    /// Address to listen on.
    #[arg(long, default_value = "0.0.0.0:7601")]
    listen: String,
    /// Print room/member counts every minute (never addresses or contents).
    #[arg(long)]
    stats: bool,
    /// Only let in addresses that prove they receive this relay's packets
    /// (they echo a cookie from its answer), so nobody can enrol someone
    /// else's address by forging it and use the relay to send them traffic.
    /// Needs every client to be a version with relay cookies; older ones
    /// can't use a strict relay.
    #[arg(long)]
    strict: bool,
}

fn main() -> std::io::Result<()> {
    let args = Args::parse();
    let sock = UdpSocket::bind(&args.listen)?;
    sock.set_read_timeout(Some(Duration::from_secs(1)))?;
    eprintln!(
        "{}-relay listening on {}{}",
        sending_proto::APP_NAME,
        sock.local_addr()?,
        if args.strict { " (strict)" } else { "" }
    );
    let mut state = if args.strict {
        RelayState::strict()
    } else {
        RelayState::new()
    };
    let mut buf = [0u8; sending_proto::packet::MAX_PACKET + 64];
    let mut last_expire = Instant::now();
    let mut last_stats = Instant::now();
    let mut last_err: Option<Instant> = None;
    loop {
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if n <= sending_proto::packet::MAX_PACKET {
                    match state.handle(from, &buf[..n], Instant::now()) {
                        Action::Forward(to) => {
                            let _ = sock.send_to(&buf[..n], to);
                        }
                        Action::Reply(r) => {
                            let _ = sock.send_to(&r, from);
                        }
                        Action::Nothing => {}
                    }
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionRefused
                ) => {}
            // Anything else (the network went away, a full buffer) must not take
            // the relay down for everyone: say so now and then, wait, carry on.
            Err(e) => {
                if last_err.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                    eprintln!("socket error (continuing): {e}");
                    last_err = Some(Instant::now());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if last_expire.elapsed() > Duration::from_secs(5) {
            state.expire(Instant::now());
            last_expire = Instant::now();
        }
        if args.stats && last_stats.elapsed() > Duration::from_secs(60) {
            eprintln!("rooms: {}", state.room_count());
            last_stats = Instant::now();
        }
    }
}
