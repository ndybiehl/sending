//! End-to-end tests over real UDP sockets on localhost.

use sending_proto::identity::Identity;
use sending_proto::packet;
use sending_proto::relay::{room_id, RelayState};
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
            if let Some(to) = st.handle(from, &buf[..n], Instant::now()) {
                relay.send_to(&buf[..n], to).unwrap();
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
            &[code],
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
            &[code],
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
