//! End-to-end tests over real UDP sockets on localhost.

use sending_proto::identity::Identity;
use sending_proto::packet;
use sending_proto::relay::{room_id, Action, RelayState};
use sending_proto::session::{Connection, Event, Route, SessionError};
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn sock() -> Arc<UdpSocket> {
    Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap())
}

fn next_event(c: &Connection, want: impl Fn(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(e) = c.recv().unwrap() {
            if want(&e) {
                return e;
            }
        }
    }
    panic!("event not received");
}

#[test]
fn direct_call_exchanges_audio_text_and_bye() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        let c = Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5)))
            .unwrap();
        assert_eq!(c.remote, a_pub);
        let e = next_event(&c, |e| matches!(e, Event::Audio { .. }));
        assert_eq!(
            e,
            Event::Audio {
                seq: 0,
                data: vec![1, 2, 3]
            }
        );
        let e = next_event(&c, |e| matches!(e, Event::Text(_)));
        assert_eq!(e, Event::Text("hello".into()));
        c.send_audio(&[9, 9]).unwrap();
        next_event(&c, |e| *e == Event::Bye);
        c.safety_number()
    });
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(baddr),
        Duration::from_secs(5),
    )
    .unwrap();
    c.send_audio(&[1, 2, 3]).unwrap();
    c.send_text("hello").unwrap();
    let e = next_event(&c, |e| matches!(e, Event::Audio { .. }));
    assert_eq!(
        e,
        Event::Audio {
            seq: 0,
            data: vec![9, 9]
        }
    );
    c.send_bye().unwrap();
    let callee_sn = callee.join().unwrap();
    assert_eq!(callee_sn, c.safety_number());
}

#[test]
fn stranger_gets_silence() {
    let bob = Identity::generate();
    let b_pub = bob.public;
    let friend = Identity::generate().public;
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(
            bs,
            &bob,
            &[friend],
            None,
            &[],
            Some(Duration::from_millis(1500)),
        )
    });
    let mallory = Identity::generate();
    let r = Connection::connect(
        sock(),
        &mallory,
        b_pub,
        Route::Direct(baddr),
        Duration::from_millis(1200),
    );
    assert!(matches!(r, Err(SessionError::Timeout)));
    assert!(matches!(callee.join().unwrap(), Err(SessionError::Timeout)));
}

#[test]
fn wrong_callee_key_cannot_answer() {
    // The caller expects key K but the listener holds a different key:
    // the listener cannot even decrypt message 1.
    let alice = Identity::generate();
    let a_pub = alice.public;
    let impostor = Identity::generate();
    let expected = Identity::generate().public;
    let s = sock();
    let addr = s.local_addr().unwrap();
    let t = thread::spawn(move || {
        Connection::accept(
            s,
            &impostor,
            &[a_pub],
            None,
            &[],
            Some(Duration::from_millis(1500)),
        )
    });
    let r = Connection::connect(
        sock(),
        &alice,
        expected,
        Route::Direct(addr),
        Duration::from_millis(1200),
    );
    assert!(matches!(r, Err(SessionError::Timeout)));
    assert!(t.join().unwrap().is_err());
}

#[test]
fn replayed_handshake_is_never_confirmed() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    // Attacker captures Alice's HS1 by standing where Bob should be.
    let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
    attacker
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let att_addr = attacker.local_addr().unwrap();
    let cap = thread::spawn(move || {
        let _ = Connection::connect(
            sock(),
            &alice,
            b_pub,
            Route::Direct(att_addr),
            Duration::from_millis(600),
        );
    });
    let mut buf = [0u8; 2048];
    let (n, _) = attacker.recv_from(&mut buf).unwrap();
    assert_eq!(buf[0], packet::HS1);
    let hs1 = buf[..n].to_vec();
    cap.join().unwrap();
    // Replay it to the real Bob.
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(2)))
    });
    attacker.send_to(&hs1, baddr).unwrap();
    // Bob answers (he can't tell yet) ...
    // (skip Alice's own HS1 retransmissions still in the attacker's queue)
    loop {
        let (_, from) = attacker.recv_from(&mut buf).unwrap();
        if from == baddr {
            break;
        }
    }
    assert_eq!(buf[0], packet::HS2);
    // ... but the attacker can't produce an authenticated packet, so no call.
    let mut fake = vec![packet::DATA];
    fake.extend_from_slice(&0u64.to_be_bytes());
    fake.extend_from_slice(&[0u8; 40]);
    attacker.send_to(&fake, baddr).unwrap();
    assert!(matches!(callee.join().unwrap(), Err(SessionError::Timeout)));
}

#[test]
fn tampered_and_replayed_packets_are_dropped() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    // A man-in-the-middle UDP proxy that duplicates and corrupts packets.
    let proxy = UdpSocket::bind("127.0.0.1:0").unwrap();
    let paddr = proxy.local_addr().unwrap();
    thread::spawn(move || {
        let mut client: Option<SocketAddr> = None;
        let mut buf = [0u8; 2048];
        proxy
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        while let Ok((n, from)) = proxy.recv_from(&mut buf) {
            if from == baddr {
                if let Some(c) = client {
                    proxy.send_to(&buf[..n], c).unwrap();
                }
            } else {
                client = Some(from);
                proxy.send_to(&buf[..n], baddr).unwrap();
                if buf[0] == packet::DATA {
                    proxy.send_to(&buf[..n], baddr).unwrap(); // replay
                    let mut bad = buf[..n].to_vec();
                    let last = bad.len() - 1;
                    bad[last] ^= 1; // tamper
                    proxy.send_to(&bad, baddr).unwrap();
                }
            }
        }
    });
    let callee = thread::spawn(move || {
        let c = Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5)))
            .unwrap();
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Some(Event::Audio { seq, .. }) = c.recv().unwrap() {
                got.push(seq);
            }
        }
        got
    });
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(paddr),
        Duration::from_secs(5),
    )
    .unwrap();
    for i in 0..10u8 {
        c.send_audio(&[i; 20]).unwrap();
        thread::sleep(Duration::from_millis(10));
    }
    let got = callee.join().unwrap();
    assert_eq!(
        got,
        (0..10).collect::<Vec<u32>>(),
        "each frame exactly once"
    );
}

#[test]
fn call_through_relay() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let room = room_id(&a_pub, &b_pub);
    let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
    let raddr = relay.local_addr().unwrap();
    thread::spawn(move || {
        let mut st = RelayState::new();
        let mut buf = [0u8; 2048];
        relay
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        while let Ok((n, from)) = relay.recv_from(&mut buf) {
            match st.handle(from, &buf[..n], Instant::now()) {
                Action::Forward(to) => {
                    relay.send_to(&buf[..n], to).unwrap();
                }
                Action::Reply(r) => {
                    relay.send_to(&r, from).unwrap();
                }
                Action::Nothing => {}
            }
        }
    });
    let route = Route::Relay { relay: raddr, room };
    let r2 = route.clone();
    let callee = thread::spawn(move || {
        let c = Connection::accept(
            sock(),
            &bob,
            &[a_pub],
            Some(r2),
            &[],
            Some(Duration::from_secs(5)),
        )
        .unwrap();
        assert!(c.is_relayed());
        next_event(&c, |e| matches!(e, Event::Text(_)))
    });
    thread::sleep(Duration::from_millis(100));
    let c = Connection::connect(sock(), &alice, b_pub, route, Duration::from_secs(5)).unwrap();
    c.send_text("via relay").unwrap();
    assert_eq!(callee.join().unwrap(), Event::Text("via relay".into()));
}

#[test]
fn character_card_crosses_and_is_size_capped() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        let c = Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5)))
            .unwrap();
        next_event(&c, |e| matches!(e, Event::Card(_)))
    });
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(baddr),
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(matches!(
        c.send_card(&"x".repeat(packet::MAX_CARD + 1)),
        Err(SessionError::TooLarge)
    ));
    // Lossy UDP: the app sends its card a few times; so do we.
    for _ in 0..3 {
        c.send_card("card-v1|Thalia|elf|bard|1").unwrap();
    }
    assert_eq!(
        callee.join().unwrap(),
        Event::Card("card-v1|Thalia|elf|bard|1".into())
    );
}

#[test]
fn join_code_lets_a_stranger_in_once_and_wrong_codes_get_silence() {
    use std::sync::atomic::AtomicBool;
    let host = Identity::generate();
    let guest = Identity::generate();
    let h_pub = host.public;
    let code = [42u8; 16];

    // Right code: connects, and the host learns which code was used.
    let hs = sock();
    let haddr = hs.local_addr().unwrap();
    let t = thread::spawn(move || {
        let never = AtomicBool::new(false);
        Connection::accept_with(
            hs,
            &host,
            &[],
            &[sending_proto::identity::join_digest(&code)],
            None,
            &[],
            Some(Duration::from_secs(5)),
            &never,
        )
        .map(|c| (c.remote, c.joined_with))
    });
    let c = Connection::connect_with(
        sock(),
        &guest,
        h_pub,
        Route::Direct(haddr),
        Duration::from_secs(5),
        Some(code),
    )
    .unwrap();
    let (remote, used) = t.join().unwrap().unwrap();
    assert_eq!(remote, guest.public);
    assert_eq!(used, Some(code));
    drop(c);

    // Wrong code: the caller hears nothing and times out.
    let host = Identity::generate();
    let h_pub = host.public;
    let hs = sock();
    let haddr = hs.local_addr().unwrap();
    let t = thread::spawn(move || {
        let never = AtomicBool::new(false);
        Connection::accept_with(
            hs,
            &host,
            &[],
            &[sending_proto::identity::join_digest(&code)],
            None,
            &[],
            Some(Duration::from_secs(2)),
            &never,
        )
        .is_ok()
    });
    let r = Connection::connect_with(
        sock(),
        &guest,
        h_pub,
        Route::Direct(haddr),
        Duration::from_millis(1500),
        Some([7u8; 16]),
    );
    assert!(matches!(r, Err(SessionError::Timeout)));
    assert!(!t.join().unwrap());
}

#[test]
fn caller_tries_every_address_and_keeps_the_one_that_answers() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    // A dead address (nothing listening) listed before the real one.
    let dead: SocketAddr = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let t = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5))).unwrap()
    });
    let c = Connection::connect_any(
        sock(),
        &alice,
        b_pub,
        vec![dead, baddr],
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    assert_eq!(c.peer_addr(), baddr);
    let callee = t.join().unwrap();
    assert_eq!(callee.remote, a_pub);
}

fn spawn_relay(secs: u64) -> SocketAddr {
    spawn_relay_kind(secs, false)
}

/// `old`: behave like a relay from before tagged JOINs (ignore them).
fn spawn_relay_kind(secs: u64, old: bool) -> SocketAddr {
    spawn_relay_with(secs, old, RelayState::new())
}

/// A relay started with `--strict`: only addresses that echo its cookie.
fn spawn_strict_relay(secs: u64) -> SocketAddr {
    spawn_relay_with(secs, false, RelayState::strict())
}

fn spawn_relay_with(secs: u64, old: bool, state: RelayState) -> SocketAddr {
    let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
    let raddr = relay.local_addr().unwrap();
    thread::spawn(move || {
        let mut st = state;
        let mut buf = [0u8; 2048];
        relay
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            let Ok((n, from)) = relay.recv_from(&mut buf) else {
                continue;
            };
            if old && buf[0] == packet::JOIN && n != 33 {
                continue;
            }
            match st.handle(from, &buf[..n], Instant::now()) {
                Action::Forward(to) => {
                    let _ = relay.send_to(&buf[..n], to);
                }
                Action::Reply(r) => {
                    let _ = relay.send_to(&r, from);
                }
                Action::Nothing => {}
            }
        }
    });
    raddr
}

#[test]
fn relayed_call_punches_through_to_direct() {
    use sending_proto::session::RelayRooms;
    use std::sync::atomic::AtomicBool;
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let raddr = spawn_relay(15);
    let room = room_id(&a_pub, &b_pub);
    let callee = thread::spawn(move || {
        let never = AtomicBool::new(false);
        let c = Connection::accept_multi(
            sock(),
            &bob,
            &[a_pub],
            &[],
            Some(RelayRooms {
                relay: raddr,
                rooms: vec![room],
            }),
            &[],
            Some(Duration::from_secs(5)),
            &never,
        )
        .unwrap();
        assert!(c.is_relayed(), "starts on the relay");
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end && !c.is_punched() {
            c.tick();
            let _ = c.recv();
        }
        // Keep talking a moment so the other side punches too.
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            c.tick();
            let _ = c.recv();
            let _ = c.send_keepalive();
        }
        c.is_punched()
    });
    thread::sleep(Duration::from_millis(100));
    // No direct address known: only the relay path is offered.
    let c = Connection::connect_paths(
        sock(),
        &alice,
        b_pub,
        vec![],
        Some(Route::Relay { relay: raddr, room }),
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    assert!(c.is_relayed());
    let end = Instant::now() + Duration::from_secs(9);
    while Instant::now() < end && !c.is_punched() {
        c.tick();
        let _ = c.recv();
        let _ = c.send_keepalive();
    }
    assert!(c.is_punched(), "caller never got a direct path");
    assert!(callee.join().unwrap(), "callee never got a direct path");
}

#[test]
fn join_code_works_through_the_relay_alongside_party_rooms() {
    join_code_through(spawn_relay(10));
}

#[test]
fn join_code_works_through_a_strict_relay() {
    join_code_through(spawn_strict_relay(10));
}

fn join_code_through(raddr: SocketAddr) {
    use sending_proto::relay::join_room;
    use sending_proto::session::RelayRooms;
    use std::sync::atomic::AtomicBool;
    let host = Identity::generate();
    let friend = Identity::generate();
    let guest = Identity::generate();
    let (h_pub, f_pub) = (host.public, friend.public);
    let code = [5u8; 16];
    let rooms = vec![room_id(&h_pub, &f_pub), join_room(&h_pub, &code)];
    let t = thread::spawn(move || {
        let never = AtomicBool::new(false);
        Connection::accept_multi(
            sock(),
            &host,
            &[f_pub],
            &[sending_proto::identity::join_digest(&code)],
            Some(RelayRooms {
                relay: raddr,
                rooms,
            }),
            &[],
            Some(Duration::from_secs(6)),
            &never,
        )
        .map(|c| (c.remote, c.joined_with, c.is_relayed()))
    });
    thread::sleep(Duration::from_millis(150));
    let c = Connection::connect_paths(
        sock(),
        &guest,
        h_pub,
        vec![],
        Some(Route::Relay {
            relay: raddr,
            room: join_room(&h_pub, &code),
        }),
        Duration::from_secs(5),
        Some(code),
    )
    .unwrap();
    assert!(c.is_relayed());
    let (remote, used, relayed) = t.join().unwrap().unwrap();
    assert_eq!(remote, guest.public);
    assert_eq!(used, Some(code));
    assert!(relayed);
}

/// Capture one HS1 from `who` calling `callee` that never reaches the callee
/// (the attacker stands where the callee should be).
fn capture_hs1(who: Identity, callee: sending_proto::identity::PublicId) -> Vec<u8> {
    let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
    attacker
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let att_addr = attacker.local_addr().unwrap();
    let cap = thread::spawn(move || {
        let _ = Connection::connect(
            sock(),
            &who,
            callee,
            Route::Direct(att_addr),
            Duration::from_millis(300),
        );
    });
    let mut buf = [0u8; 2048];
    let (n, _) = attacker.recv_from(&mut buf).unwrap();
    assert_eq!(buf[0], packet::HS1);
    cap.join().unwrap();
    buf[..n].to_vec()
}

/// A UDP proxy between one client and `server`. `hook` sees every datagram
/// from the client before it is forwarded and may delay or drop it
/// (return false); `back` does the same for datagrams from the server.
fn spawn_proxy(
    server: SocketAddr,
    secs: u64,
    mut hook: impl FnMut(&[u8]) -> bool + Send + 'static,
    mut back: impl FnMut(&[u8]) -> bool + Send + 'static,
) -> SocketAddr {
    let proxy = UdpSocket::bind("127.0.0.1:0").unwrap();
    let paddr = proxy.local_addr().unwrap();
    thread::spawn(move || {
        let mut client: Option<SocketAddr> = None;
        let mut buf = [0u8; 2048];
        proxy
            .set_read_timeout(Some(Duration::from_secs(secs)))
            .unwrap();
        while let Ok((n, from)) = proxy.recv_from(&mut buf) {
            if from == server {
                if let Some(c) = client {
                    if back(&buf[..n]) {
                        let _ = proxy.send_to(&buf[..n], c);
                    }
                }
            } else {
                client = Some(from);
                if hook(&buf[..n]) {
                    let _ = proxy.send_to(&buf[..n], server);
                }
            }
        }
    });
    paddr
}

#[test]
fn replayed_handshake_cannot_push_out_the_real_caller() {
    let alice = Identity::generate();
    let alice2 = Identity::from_private(*alice.private_bytes());
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    // An HS1 of Alice's that Bob never saw (captured on the way).
    let old_hs1 = capture_hs1(alice2, b_pub);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5)))
    });
    // Right after Bob answers the real call, and before Alice's confirming
    // packet arrives, the attacker replays the old HS1 at Bob.
    let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut replayed = false;
    let paddr = spawn_proxy(
        baddr,
        6,
        move |pkt| {
            if pkt[0] == packet::DATA && !replayed {
                replayed = true;
                attacker.send_to(&old_hs1, baddr).unwrap();
                thread::sleep(Duration::from_millis(150));
            }
            true
        },
        |_| true,
    );
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(paddr),
        Duration::from_secs(5),
    )
    .unwrap();
    c.send_text("still me").unwrap();
    let got = callee
        .join()
        .unwrap()
        .expect("the real caller gets through");
    assert_eq!(got.remote, a_pub);
    assert_eq!(
        next_event(&got, |e| matches!(e, Event::Text(_))),
        Event::Text("still me".into())
    );
}

#[test]
fn handshake_replayed_after_the_call_gets_no_answer() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let bob2 = Identity::from_private(*bob.private_bytes());
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5))).unwrap()
    });
    // Record Alice's HS1 on its way to Bob.
    let seen: Arc<std::sync::Mutex<Option<Vec<u8>>>> = Arc::default();
    let rec = seen.clone();
    let paddr = spawn_proxy(
        baddr,
        6,
        move |pkt| {
            if pkt[0] == packet::HS1 {
                rec.lock().unwrap().get_or_insert_with(|| pkt.to_vec());
            }
            true
        },
        |_| true,
    );
    let _a = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(paddr),
        Duration::from_secs(5),
    )
    .unwrap();
    let _b = callee.join();
    let hs1 = seen.lock().unwrap().clone().unwrap();
    // Bob listens again (new socket, new listener); the replay gets silence.
    let bs2 = sock();
    let baddr2 = bs2.local_addr().unwrap();
    let callee2 = thread::spawn(move || {
        Connection::accept(
            bs2,
            &bob2,
            &[a_pub],
            None,
            &[],
            Some(Duration::from_millis(1500)),
        )
    });
    let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
    attacker
        .set_read_timeout(Some(Duration::from_millis(800)))
        .unwrap();
    attacker.send_to(&hs1, baddr2).unwrap();
    let mut buf = [0u8; 2048];
    assert!(
        attacker.recv_from(&mut buf).is_err(),
        "a replayed handshake must not be answered"
    );
    assert!(matches!(
        callee2.join().unwrap(),
        Err(SessionError::Timeout)
    ));
}

#[test]
fn lost_answers_are_recovered_by_retransmission() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(6))).unwrap()
    });
    // The first two HS2s are lost; Alice's retransmitted (identical) HS1 must
    // still be answered.
    let mut dropped = 0;
    let paddr = spawn_proxy(
        baddr,
        8,
        |_| true,
        move |pkt| {
            if pkt[0] == packet::HS2 && dropped < 2 {
                dropped += 1;
                return false;
            }
            true
        },
    );
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(paddr),
        Duration::from_secs(5),
    )
    .unwrap();
    c.send_text("third time").unwrap();
    let b = callee.join().unwrap();
    assert_eq!(
        next_event(&b, |e| matches!(e, Event::Text(_))),
        Event::Text("third time".into())
    );
}

/// A relayed call between two fresh identities on the given sockets; both
/// sides tick and receive (calling `each` on every round) until both have
/// punched through or `secs` pass. Returns (caller punched, callee punched).
fn punch_run(
    raddr: SocketAddr,
    socks: (Arc<UdpSocket>, Arc<UdpSocket>),
    secs: u64,
    each: impl Fn(&Connection) + Send + Sync + 'static,
) -> (bool, bool) {
    use sending_proto::session::RelayRooms;
    use std::sync::atomic::AtomicBool;
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let room = room_id(&a_pub, &b_pub);
    let relay_for = |s: &UdpSocket| match s.local_addr().unwrap() {
        SocketAddr::V6(_) => match raddr {
            SocketAddr::V4(v4) => SocketAddr::new(v4.ip().to_ipv6_mapped().into(), v4.port()),
            v6 => v6,
        },
        _ => raddr,
    };
    let (sa, sb) = socks;
    let (ra, rb) = (relay_for(&sa), relay_for(&sb));
    let each = Arc::new(each);
    let each2 = each.clone();
    let callee = thread::spawn(move || {
        let never = AtomicBool::new(false);
        let c = Connection::accept_multi(
            sb,
            &bob,
            &[a_pub],
            &[],
            Some(RelayRooms {
                relay: rb,
                rooms: vec![room],
            }),
            &[],
            Some(Duration::from_secs(5)),
            &never,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            each2(&c);
            c.tick();
            let _ = c.recv();
            let _ = c.send_keepalive();
        }
        c.is_punched()
    });
    thread::sleep(Duration::from_millis(100));
    let c = Connection::connect_paths(
        sa,
        &alice,
        b_pub,
        vec![],
        Some(Route::Relay { relay: ra, room }),
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    assert!(c.is_relayed());
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        each(&c);
        c.tick();
        let _ = c.recv();
        let _ = c.send_keepalive();
    }
    (c.is_punched(), callee.join().unwrap())
}

fn dual_stack_sock() -> Arc<UdpSocket> {
    Arc::new(sending_proto::bind_udp("[::]:0").unwrap())
}

#[test]
fn punching_works_on_dual_stack_sockets() {
    // The app binds `[::]` (dual-stack). The relay reports IPv4 addresses,
    // which such a socket can only send to in v4-mapped form.
    let raddr = spawn_relay(12);
    let (a, b) = punch_run(raddr, (dual_stack_sock(), dual_stack_sock()), 5, |_| ());
    assert!(a && b, "caller punched: {a}, callee punched: {b}");
}

#[test]
fn punching_still_works_with_an_old_relay() {
    // An older relay ignores tagged JOINs and answers without the tag; after
    // a short grace period its (unproven) answer is used as before.
    let raddr = spawn_relay_kind(14, true);
    let (a, b) = punch_run(raddr, (sock(), sock()), 7, |_| ());
    assert!(a && b, "caller punched: {a}, callee punched: {b}");
}

#[test]
fn forged_relay_answer_is_not_announced() {
    // Someone who can forge datagrams from the relay's address keeps telling
    // the caller "your public address is <mine>". The relay tags its real
    // answers, so the caller never passes the forged one to its friend, and
    // the friend never sends anything to the forger.
    use sending_proto::relay::seen_packet;
    let raddr = spawn_relay(12);
    let forger = UdpSocket::bind("127.0.0.1:0").unwrap();
    let faddr = forger.local_addr().unwrap();
    let (a, b) = punch_run(raddr, (sock(), sock()), 5, move |c| {
        if c.is_relayed() || c.is_punched() {
            c.process(&seen_packet(faddr), raddr);
        }
    });
    assert!(a && b, "the real path still punches: {a} {b}");
    forger.set_nonblocking(true).unwrap();
    let mut buf = [0u8; 2048];
    assert!(
        forger.recv_from(&mut buf).is_err(),
        "the friend probed the forger's address"
    );
}

#[test]
fn hub_queue_is_bounded_and_ignores_filler() {
    use sending_proto::session::Hub;
    let hs = sock();
    let haddr = hs.local_addr().unwrap();
    let (hub, joins) = Hub::start(hs).unwrap();
    let flood = UdpSocket::bind("127.0.0.1:0").unwrap();
    // Nobody is taking newcomers while a stranger floods the port.
    for i in 0..1500u32 {
        let mut p = vec![packet::HS1; 120];
        p[1..5].copy_from_slice(&i.to_be_bytes());
        let _ = flood.send_to(&p, haddr);
        if i % 5 == 0 {
            let _ = flood.send_to(&[packet::PUNCH; 17], haddr);
            let _ = flood.send_to(&[0x00, 1, 2, 3], haddr);
        }
        if i % 100 == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }
    thread::sleep(Duration::from_millis(300));
    let mut queued = 0;
    while let Ok((d, _)) = joins.try_recv() {
        assert_eq!(d[0], packet::HS1, "only handshakes are queued");
        queued += 1;
    }
    assert!(queued > 0 && queued <= 256, "queued {queued}");
    hub.stop();
}

#[test]
fn a_friend_with_a_wrong_clock_gets_silence_but_we_learn_why() {
    use sending_proto::session::recent_clock_refusal;
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let callee = thread::spawn(move || {
        Connection::accept(
            bs,
            &bob,
            &[a_pub],
            None,
            &[],
            Some(Duration::from_millis(1500)),
        )
    });
    // Alice's clock is an hour behind: her HS1 carries that time.
    let params: snow::params::NoiseParams = sending_proto::NOISE_PARAMS.parse().unwrap();
    let prologue = sending_proto::prologue();
    let mut hs = snow::Builder::new(params)
        .prologue(&prologue)
        .unwrap()
        .local_private_key(alice.private_bytes())
        .unwrap()
        .remote_public_key(&b_pub.0)
        .unwrap()
        .build_initiator()
        .unwrap();
    let then = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 3600;
    let mut msg = vec![0u8; 256];
    msg[0] = packet::HS1;
    let n = hs
        .write_message(&then.to_be_bytes(), &mut msg[1..])
        .unwrap();
    msg.truncate(1 + n);
    sending_proto::handshake::seal_hs1(&mut msg, &b_pub, None);
    let caller = UdpSocket::bind("127.0.0.1:0").unwrap();
    caller
        .set_read_timeout(Some(Duration::from_millis(700)))
        .unwrap();
    caller.send_to(&msg, baddr).unwrap();
    let mut buf = [0u8; 512];
    assert!(
        caller.recv_from(&mut buf).is_err(),
        "no answer for a stale clock"
    );
    assert!(matches!(callee.join().unwrap(), Err(SessionError::Timeout)));
    let (who, skew) = recent_clock_refusal().expect("the listener should know why");
    assert_eq!(who, a_pub);
    assert!((-3605..=-3595).contains(&skew), "{skew}");
}

#[test]
fn calls_punch_through_a_strict_relay_too() {
    // A strict relay forwards only for addresses that echoed its cookie:
    // both sides (the caller's handshake loop, the listener, and the call's
    // own upkeep) must get and echo one, and punching must still work.
    let raddr = spawn_strict_relay(12);
    let (a, b) = punch_run(raddr, (dual_stack_sock(), dual_stack_sock()), 5, |_| ());
    assert!(a && b, "caller punched: {a}, callee punched: {b}");
}

#[test]
fn relay_probe_tells_what_a_relay_supports() {
    use sending_proto::relay::probe;
    let me = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mine = me.local_addr().unwrap();
    let current = probe(&me, spawn_relay(5), Duration::from_secs(2)).unwrap();
    assert_eq!(current.seen, mine);
    assert!(current.tags && current.cookies, "{current:?}");
    let strict = probe(&me, spawn_strict_relay(5), Duration::from_secs(2)).unwrap();
    assert!(strict.tags && strict.cookies);
    let old = probe(&me, spawn_relay_kind(5, true), Duration::from_secs(2)).unwrap();
    assert_eq!(old.seen, mine);
    assert!(!old.tags && !old.cookies, "{old:?}");
    // Nobody there.
    let dead = UdpSocket::bind("127.0.0.1:0").unwrap();
    let nowhere = dead.local_addr().unwrap();
    drop(dead);
    let e = probe(&me, nowhere, Duration::from_millis(700)).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn giving_up_on_a_call_stops_the_handshake_at_once() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let alice = Identity::generate();
    let bob = Identity::generate().public;
    let dead = UdpSocket::bind("127.0.0.1:0").unwrap();
    let nowhere = dead.local_addr().unwrap(); // bound but never answers
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let t = thread::spawn(move || {
        let start = Instant::now();
        let r = Connection::connect_paths_cancellable(
            sock(),
            &alice,
            bob,
            vec![nowhere],
            None,
            Duration::from_secs(20),
            None,
            &c2,
        );
        (r.map(|_| ()), start.elapsed())
    });
    thread::sleep(Duration::from_millis(200));
    cancel.store(true, Ordering::Relaxed);
    let (r, took) = t.join().unwrap();
    assert!(matches!(r, Err(SessionError::Timeout)));
    assert!(took < Duration::from_millis(600), "took {took:?}");
    drop(dead);
}

/// An HS1 from `from` to `to` in protocol `version` with timestamp `ts`
/// (version 2 sealed with its MACs, as a current client sends it).
fn craft_hs1(
    from: &Identity,
    to: &sending_proto::identity::PublicId,
    version: u8,
    ts: u64,
) -> Vec<u8> {
    let params: snow::params::NoiseParams = sending_proto::NOISE_PARAMS.parse().unwrap();
    let prologue = sending_proto::prologue_for(version);
    let mut hs = snow::Builder::new(params)
        .prologue(&prologue)
        .unwrap()
        .local_private_key(from.private_bytes())
        .unwrap()
        .remote_public_key(&to.0)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut msg = vec![0u8; 256];
    msg[0] = packet::HS1;
    let n = hs.write_message(&ts.to_be_bytes(), &mut msg[1..]).unwrap();
    msg.truncate(1 + n);
    if version >= 2 {
        sending_proto::handshake::seal_hs1(&mut msg, to, None);
    }
    msg
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn handshakes_not_made_for_our_key_cost_no_work() {
    use sending_proto::session::handshake_work_on_this_thread;
    let bob = Identity::generate();
    let b_pub = bob.public;
    let friend = Identity::generate().public;
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let listener = thread::spawn(move || {
        let r = Connection::accept(
            bs,
            &bob,
            &[friend],
            None,
            &[],
            Some(Duration::from_millis(1500)),
        );
        (r.is_err(), handshake_work_on_this_thread())
    });
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    // Garbage of the right length, and real handshakes made for someone else.
    for i in 0..300u32 {
        let mut junk = vec![packet::HS1; 1 + 104 + 32];
        junk[1..5].copy_from_slice(&i.to_be_bytes());
        s.send_to(&junk, baddr).unwrap();
    }
    let other = Identity::generate().public;
    for _ in 0..20 {
        let stranger = Identity::generate();
        s.send_to(&craft_hs1(&stranger, &other, 2, unix_now()), baddr)
            .unwrap();
    }
    // A stranger who does know Bob's key: worth reading (and then refusing).
    for _ in 0..3 {
        let stranger = Identity::generate();
        s.send_to(&craft_hs1(&stranger, &b_pub, 2, unix_now()), baddr)
            .unwrap();
    }
    let (timed_out, work) = listener.join().unwrap();
    assert!(timed_out, "nobody allowed called");
    assert_eq!(work, 3, "only handshakes made for Bob's key cost anything");
}

#[test]
fn a_flooded_listener_wants_cookies_and_friends_still_get_in() {
    use sending_proto::session::handshake_work_on_this_thread;
    let bob = Identity::generate();
    let alice = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let listener = thread::spawn(move || {
        let r = Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(8)));
        (r.map(|c| c.remote), handshake_work_on_this_thread())
    });
    // Someone who knows Bob's key floods him with fresh handshakes (as if
    // from forged addresses: it never answers cookies).
    let flood: Vec<Vec<u8>> = (0..80)
        .map(|_| craft_hs1(&Identity::generate(), &b_pub, 2, unix_now()))
        .collect();
    let f = UdpSocket::bind("127.0.0.1:0").unwrap();
    f.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    for p in &flood {
        f.send_to(p, baddr).unwrap();
    }
    let mut cookies = 0;
    let mut buf = [0u8; 256];
    while let Ok((n, _)) = f.recv_from(&mut buf) {
        if n > 0 && buf[0] == packet::COOKIE {
            cookies += 1;
        }
    }
    assert!(cookies > 0, "a flooded listener answers with cookies");
    // Alice still gets in: she gets a cookie too and answers with it.
    let c = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(baddr),
        Duration::from_secs(5),
    )
    .expect("a real friend must get through a flood");
    c.send_keepalive().unwrap();
    let (who, work) = listener.join().unwrap();
    assert_eq!(who.unwrap(), a_pub);
    assert!(
        work < 40,
        "the flood stopped costing work once cookies were required: {work}"
    );
}

/// What a version-1 peer received over its session: "text:<message>",
/// "bye", "keepalive", ... in order.
type Heard = Arc<std::sync::Mutex<Vec<String>>>;

/// Decrypt version-1 DATA with `t` and note what it was.
fn hear(t: &snow::StatelessTransportState, pkt: &[u8], heard: &Heard) {
    if pkt.len() < 9 + 16 || pkt[0] != packet::DATA {
        return;
    }
    let nonce = u64::from_be_bytes(pkt[1..9].try_into().unwrap());
    let mut out = vec![0u8; pkt.len()];
    let Ok(n) = t.read_message(nonce, &pkt[9..], &mut out) else {
        return;
    };
    let what = match out[..n].first() {
        Some(3) => {
            let len = u16::from_be_bytes([out[1], out[2]]) as usize;
            format!("text:{}", String::from_utf8_lossy(&out[3..3 + len]))
        }
        Some(4) => "bye".into(),
        Some(2) => "keepalive".into(),
        Some(k) => format!("kind {k}"),
        None => return,
    };
    heard.lock().unwrap().push(what);
}

/// A listener running protocol version 1, as in older releases. It answers
/// `allow`'s handshakes and notes what then arrives over the session.
fn spawn_old_listener(
    me: Identity,
    allow: sending_proto::identity::PublicId,
) -> (SocketAddr, Heard) {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = s.local_addr().unwrap();
    let heard: Heard = Arc::default();
    let h2 = heard.clone();
    thread::spawn(move || {
        s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let params: snow::params::NoiseParams = sending_proto::NOISE_PARAMS.parse().unwrap();
        let mut sessions: Vec<snow::StatelessTransportState> = Vec::new();
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = s.recv_from(&mut buf) {
            if buf[0] == packet::DATA {
                for t in &sessions {
                    hear(t, &buf[..n], &h2);
                }
                continue;
            }
            if buf[0] != packet::HS1 {
                continue;
            }
            let prologue = sending_proto::prologue_for(1);
            let mut hs = snow::Builder::new(params.clone())
                .prologue(&prologue)
                .unwrap()
                .local_private_key(me.private_bytes())
                .unwrap()
                .build_responder()
                .unwrap();
            let mut payload = [0u8; 64];
            let Ok(pn) = hs.read_message(&buf[1..n], &mut payload) else {
                continue;
            };
            if (pn != 8 && pn != 24) || hs.get_remote_static() != Some(&allow.0[..]) {
                continue;
            }
            let mut out = vec![0u8; 256];
            out[0] = packet::HS2;
            let m = hs.write_message(&[], &mut out[1..]).unwrap();
            out.truncate(1 + m);
            let _ = s.send_to(&out, from);
            sessions.push(hs.into_stateless_transport_mode().unwrap());
        }
    });
    (addr, heard)
}

#[test]
fn a_caller_is_told_when_the_friend_runs_an_older_version() {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let (old, heard) = spawn_old_listener(bob, a_pub);
    let start = Instant::now();
    let r = Connection::connect(
        sock(),
        &alice,
        b_pub,
        Route::Direct(old),
        Duration::from_secs(6),
    );
    assert!(matches!(r, Err(SessionError::PeerTooOld)), "{:?}", r.err());
    assert!(start.elapsed() < Duration::from_secs(3), "said so promptly");
    // The older side is told too: a message on its call screen, then a
    // hang-up a few seconds later (so it doesn't try to reconnect).
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline && !heard.lock().unwrap().iter().any(|h| h == "bye") {
        thread::sleep(Duration::from_millis(100));
    }
    let heard = heard.lock().unwrap().clone();
    let note = heard
        .iter()
        .position(|h| h.starts_with("text:") && h.contains("out of date"))
        .expect("the old side gets the update note");
    let bye = heard
        .iter()
        .position(|h| h == "bye")
        .expect("and a hang-up");
    assert!(note < bye, "{heard:?}");
}

#[test]
fn an_old_caller_is_told_to_update() {
    // An older release calls a current listener: it can't really connect,
    // but its call screen gets a message saying to update, then a hang-up.
    let bob = Identity::generate();
    let alice = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let listener = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(3)))
    });
    let params: snow::params::NoiseParams = sending_proto::NOISE_PARAMS.parse().unwrap();
    let prologue = sending_proto::prologue_for(1);
    let mut hs = snow::Builder::new(params)
        .prologue(&prologue)
        .unwrap()
        .local_private_key(alice.private_bytes())
        .unwrap()
        .remote_public_key(&b_pub.0)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut hs1 = vec![0u8; 256];
    hs1[0] = packet::HS1;
    let ts = unix_now() & !0xFF; // an old client: no probe marker
    let n = hs.write_message(&ts.to_be_bytes(), &mut hs1[1..]).unwrap();
    hs1.truncate(1 + n);
    let me = UdpSocket::bind("127.0.0.1:0").unwrap();
    me.set_read_timeout(Some(Duration::from_millis(400)))
        .unwrap();
    let mut buf = [0u8; 2048];
    // Retransmit like an old client until the (version-1) answer comes. The
    // first answer is "lost": the retransmission must get it again.
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut lost = false;
    let transport = loop {
        assert!(Instant::now() < deadline, "no answer for the old client");
        me.send_to(&hs1, baddr).unwrap();
        if let Ok((n, _)) = me.recv_from(&mut buf) {
            if n == 49 && buf[0] == packet::HS2 {
                if !lost {
                    lost = true;
                    continue;
                }
                let mut p = [0u8; 64];
                hs.read_message(&buf[1..n], &mut p).unwrap();
                break hs.into_stateless_transport_mode().unwrap();
            }
        }
    };
    // Confirm, as an old client does, with an encrypted keepalive.
    let mut data = vec![packet::DATA];
    data.extend_from_slice(&0u64.to_be_bytes());
    let mut ct = vec![0u8; 64];
    let m = transport.write_message(0, &[2], &mut ct).unwrap();
    data.extend_from_slice(&ct[..m]);
    me.send_to(&data, baddr).unwrap();
    let heard: Heard = Arc::default();
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline && !heard.lock().unwrap().iter().any(|h| h == "bye") {
        if let Ok((n, _)) = me.recv_from(&mut buf) {
            hear(&transport, &buf[..n], &heard);
        }
    }
    let heard = heard.lock().unwrap().clone();
    assert!(
        heard
            .iter()
            .any(|h| h.starts_with("text:") && h.contains("out of date")),
        "{heard:?}"
    );
    assert_eq!(heard.last().map(String::as_str), Some("bye"), "{heard:?}");
    // And it never became a real call on the listener's side.
    assert!(listener.join().unwrap().is_err());
}

#[test]
fn a_listener_notices_a_friend_calling_with_an_older_version() {
    use sending_proto::session::recent_old_version_caller;
    let bob = Identity::generate();
    let alice = Identity::generate();
    let carol = Identity::generate();
    let (a_pub, b_pub, c_pub) = (alice.public, bob.public, carol.public);
    let bs = sock();
    let baddr = bs.local_addr().unwrap();
    let listener = thread::spawn(move || {
        Connection::accept(
            bs,
            &bob,
            &[a_pub, c_pub],
            None,
            &[],
            Some(Duration::from_millis(2600)),
        )
    });
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    // Carol runs a current version: her version probe (a marked v1 HS1)
    // must not be mistaken for an old client.
    let probe_ts = (unix_now() & !0xFF) | 0xA5;
    s.send_to(&craft_hs1(&carol, &b_pub, 1, probe_ts), baddr)
        .unwrap();
    thread::sleep(Duration::from_millis(1200));
    assert_ne!(recent_old_version_caller(), Some(c_pub));
    // A version probe is never answered.
    let mut buf = [0u8; 256];
    assert!(s.recv_from(&mut buf).is_err(), "a probe gets no answer");
    // Alice really runs an old version: noticed, and answered as her
    // version would be (so her screen can be told to update).
    let ts = unix_now() & !0xFF; // any timestamp without the marker
    s.send_to(&craft_hs1(&alice, &b_pub, 1, ts), baddr).unwrap();
    let (n, _) = s
        .recv_from(&mut buf)
        .expect("an old client gets a version-1 answer");
    assert_eq!((n, buf[0]), (49, packet::HS2));
    assert!(listener.join().unwrap().is_err(), "but never a real call");
    assert_eq!(recent_old_version_caller(), Some(a_pub));
}
