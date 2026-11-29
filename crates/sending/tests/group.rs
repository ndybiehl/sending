//! A three-person group call over localhost: the host forwards each guest's
//! voice to the others, sends the list of who is on the line, and passes
//! group messages on with the sender's name.

use sending::call::{Call, CallEvent, Controls};
use sending::codec::{DEFAULT_BITRATE, FRAME};
use sending_proto::identity::Identity;
use sending_proto::session::{Connection, Hub, Route};
use std::net::UdpSocket;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn tone(k: usize) -> Vec<f32> {
    (0..FRAME)
        .map(|i| (((k * FRAME + i) as f32) * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.4)
        .collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn freq(x: &[f32]) -> f32 {
    let zc = x
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    zc as f32 / 2.0 / (x.len() as f32 / 48_000.0)
}

fn sock() -> Arc<UdpSocket> {
    Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap())
}

fn guest(
    me: &Identity,
    host: sending_proto::identity::PublicId,
    addr: std::net::SocketAddr,
) -> Connection {
    Connection::connect(
        sock(),
        me,
        host,
        Route::Direct(addr),
        Duration::from_secs(5),
    )
    .unwrap()
}

#[test]
fn three_people_hear_each_other_through_the_host() {
    let host_id = Identity::generate();
    let alice = Identity::generate();
    let carol = Identity::generate();
    let (h_pub, a_pub, c_pub) = (host_id.public, alice.public, carol.public);
    let hs = sock();
    let haddr = hs.local_addr().unwrap();

    // Alice calls first; the host accepts her the usual way.
    let hs2 = hs.clone();
    let host_thread = thread::spawn(move || {
        let first = Connection::accept(
            hs2.clone(),
            &host_id,
            &[a_pub, c_pub],
            None,
            &[],
            Some(Duration::from_secs(5)),
        )
        .unwrap();
        (host_id, first)
    });
    let a_conn = guest(&alice, h_pub, haddr);
    let (host_id, first) = host_thread.join().unwrap();

    // The host starts a shared-port call and keeps the door open.
    let (hub, joins) = Hub::start(hs.clone()).unwrap();
    let (h_mic, h_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let h_ctl = Controls::new(false, false);
    let host = Call::start_hosted(
        hub,
        Arc::new(first),
        h_rx,
        h_ctl.clone(),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
        "Host".into(),
    )
    .unwrap();
    let door = host.door().unwrap();
    let (ctl, hs3) = (h_ctl.clone(), hs.clone());
    let door_thread = thread::spawn(move || {
        while !ctl.stop.load(Ordering::Relaxed) {
            if let Ok(c) = Connection::accept_queued(
                hs3.clone(),
                &joins,
                &host_id,
                &[a_pub, c_pub],
                &[],
                None,
                Some(Duration::from_millis(500)),
                &ctl.stop,
            ) {
                door.admit(c).unwrap();
            }
        }
    });

    let (a_mic, a_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let alice_call = Call::start(
        Arc::new(a_conn),
        a_rx,
        Controls::new(false, false),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();

    // Carol joins the call already in progress.
    thread::sleep(Duration::from_millis(200));
    let c_conn = guest(&carol, h_pub, haddr);
    let (c_mic, c_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let carol_call = Call::start(
        Arc::new(c_conn),
        c_rx,
        Controls::new(false, false),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();

    // Alice talks for 1.5 s; the host and Carol "play" what arrives.
    let start = Instant::now();
    let (mut at_host, mut at_carol) = (Vec::new(), Vec::new());
    let mut frame = vec![0.0f32; FRAME];
    for k in 0..75 {
        a_mic.send(tone(k)).unwrap();
        let _ = h_mic.try_send(vec![0.0; FRAME]);
        let _ = c_mic.try_send(vec![0.0; FRAME]);
        let tick = start + Duration::from_millis(20 * (k as u64 + 1));
        if let Some(d) = tick.checked_duration_since(Instant::now()) {
            thread::sleep(d);
        }
        host.jitter.lock().unwrap().pop(&mut frame);
        at_host.extend_from_slice(&frame);
        carol_call.jitter.lock().unwrap().pop(&mut frame);
        at_carol.extend_from_slice(&frame);
    }
    for (who, out) in [("host", &at_host), ("Carol", &at_carol)] {
        let tail = &out[FRAME * 25..];
        assert!(rms(tail) > 0.1, "{who} didn't hear Alice: {}", rms(tail));
        assert!(
            (freq(tail) - 440.0).abs() < 30.0,
            "{who} heard the wrong pitch: {}",
            freq(tail)
        );
    }

    // Carol sees all three on the line.
    let deadline = Instant::now() + Duration::from_secs(6);
    while carol_call.roster().len() < 3 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    let names: Vec<String> = carol_call.roster().into_iter().map(|(_, n)| n).collect();
    assert_eq!(names.len(), 3, "roster: {names:?}");
    assert_eq!(names[0], "Host");

    // Each guest knows which entry on the roster is them.
    let deadline = Instant::now() + Duration::from_secs(6);
    while (alice_call.my_id().is_none() || carol_call.my_id().is_none())
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(100));
    }
    let (a_id, c_id) = (alice_call.my_id().unwrap(), carol_call.my_id().unwrap());
    assert!(a_id != 0 && c_id != 0 && a_id != c_id, "{a_id} {c_id}");
    assert_eq!(host.my_id(), Some(0));

    // The host can check each guest's safety number on its own, and each
    // matches what that guest sees for the host.
    let at_host: Vec<String> = host
        .safety_numbers()
        .into_iter()
        .map(|(_, _, sn)| sn)
        .collect();
    assert_eq!(at_host.len(), 2, "one number per guest");
    assert_ne!(at_host[0], at_host[1]);
    for guest in [&alice_call, &carol_call] {
        let mine = guest.safety_numbers();
        assert_eq!(mine.len(), 1);
        assert!(at_host.contains(&mine[0].2));
    }

    // A message from Carol reaches Alice with Carol's name on it.
    carol_call.send_text("hello party").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got = None;
    while got.is_none() && Instant::now() < deadline {
        if let Ok(CallEvent::GroupText { from, text }) =
            alice_call.events.recv_timeout(Duration::from_millis(100))
        {
            got = Some((from, text));
        }
    }
    let (from, text) = got.expect("Alice never got Carol's message");
    assert_eq!(text, "hello party");
    assert!(from.starts_with("guest"), "from {from}");

    // Carol hangs up: the call goes on for the others.
    carol_call.hang_up();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut left = false;
    while !left && Instant::now() < deadline {
        left = matches!(
            host.events.recv_timeout(Duration::from_millis(100)),
            Ok(CallEvent::Left { .. })
        );
    }
    assert!(left, "host never noticed Carol leave");
    assert_eq!(host.guests(), 1);
    assert!(!h_ctl.stop.load(Ordering::Relaxed), "call should continue");

    alice_call.hang_up();
    host.hang_up();
    door_thread.join().unwrap();
}

#[test]
fn guest_calling_back_from_the_same_address_gets_straight_back_in() {
    let host_id = Identity::generate();
    let carol = Identity::generate();
    let (h_pub, c_pub) = (host_id.public, carol.public);
    let hs = sock();
    let haddr = hs.local_addr().unwrap();
    let hs2 = hs.clone();
    let host_thread = thread::spawn(move || {
        let first = Connection::accept(
            hs2,
            &host_id,
            &[c_pub],
            None,
            &[],
            Some(Duration::from_secs(5)),
        )
        .unwrap();
        (host_id, first)
    });
    // Carol's socket stays the same across her two calls (same address).
    let c_sock = sock();
    let first_leg = Connection::connect(
        c_sock.clone(),
        &carol,
        h_pub,
        Route::Direct(haddr),
        Duration::from_secs(5),
    )
    .unwrap();
    let (host_id, first) = host_thread.join().unwrap();
    let (hub, joins) = Hub::start(hs.clone()).unwrap();
    let (_h_mic, h_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let h_ctl = Controls::new(false, false);
    let host = Call::start_hosted(
        hub,
        Arc::new(first),
        h_rx,
        h_ctl.clone(),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
        "Host".into(),
    )
    .unwrap();
    let door = host.door().unwrap();
    let (ctl, hs3) = (h_ctl.clone(), hs.clone());
    let door_thread = thread::spawn(move || {
        while !ctl.stop.load(Ordering::Relaxed) {
            if let Ok(c) = Connection::accept_queued(
                hs3.clone(),
                &joins,
                &host_id,
                &[c_pub],
                &[],
                None,
                None,
                &ctl.stop,
            ) {
                door.admit(c).unwrap();
            }
        }
    });
    assert_eq!(host.guests(), 1);
    // Carol's line drops (her old session just stops) and she calls back
    // from the same address while the host still has her old leg.
    drop(first_leg);
    let again = Connection::connect(
        c_sock,
        &carol,
        h_pub,
        Route::Direct(haddr),
        Duration::from_secs(3),
    )
    .expect("the host must answer a guest calling back");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut rejoined = None;
    while rejoined.is_none() && Instant::now() < deadline {
        if let Ok(CallEvent::Joined { id, .. }) =
            host.events.recv_timeout(Duration::from_millis(100))
        {
            rejoined = Some(id);
        }
        let _ = again.send_keepalive();
    }
    let id = rejoined.expect("the host never let her back in");
    assert_ne!(id, 0, "a guest never gets the host's number");
    // Her old leg was replaced, not kept alongside: one guest, call goes on.
    assert_eq!(host.guests(), 1);
    assert_eq!(host.roster().len(), 2, "{:?}", host.roster());
    assert!(!h_ctl.stop.load(Ordering::Relaxed));
    host.hang_up();
    door_thread.join().unwrap();
}

#[test]
fn hosting_frees_the_port_as_soon_as_the_call_ends() {
    // After a hosted call drops, `attune` binds the same port again at once
    // to wait for the reconnect; nothing may still be holding the socket.
    let host_id = Identity::generate();
    let carol = Identity::generate();
    let (h_pub, c_pub) = (host_id.public, carol.public);
    let hs = sock();
    let haddr = hs.local_addr().unwrap();
    let hs2 = hs.clone();
    let host_thread = thread::spawn(move || {
        let first = Connection::accept(
            hs2,
            &host_id,
            &[c_pub],
            None,
            &[],
            Some(Duration::from_secs(5)),
        )
        .unwrap();
        (host_id, first)
    });
    let _carol_leg = guest(&carol, h_pub, haddr);
    let (host_id, first) = host_thread.join().unwrap();
    let (hub, joins) = Hub::start(hs.clone()).unwrap();
    let (_h_mic, h_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let h_ctl = Controls::new(false, false);
    let host = Call::start_hosted(
        hub,
        Arc::new(first),
        h_rx,
        h_ctl.clone(),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
        "Host".into(),
    )
    .unwrap();
    let door = host.door().unwrap();
    let (ctl, hs3) = (h_ctl.clone(), hs.clone());
    let door_thread = thread::spawn(move || {
        while !ctl.stop.load(Ordering::Relaxed) {
            if let Ok(c) = Connection::accept_queued(
                hs3.clone(),
                &joins,
                &host_id,
                &[c_pub],
                &[],
                None,
                None,
                &ctl.stop,
            ) {
                let _ = door.admit(c);
            }
        }
    });
    drop(hs);
    thread::sleep(Duration::from_millis(300));
    host.hang_up();
    door_thread.join().unwrap();
    UdpSocket::bind(haddr).expect("the port must be free right after hanging up");
}
