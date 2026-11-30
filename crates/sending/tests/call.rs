//! A full two-peer voice call over localhost UDP, without audio hardware:
//! a synthetic 440 Hz tone goes in on one side and must come out the other.

use sending::call::{Call, CallEvent, Controls};
use sending::codec::{DEFAULT_BITRATE, FRAME};
use sending_proto::identity::Identity;
use sending_proto::session::{Connection, Route};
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

/// Dominant frequency estimate from zero crossings.
fn freq(x: &[f32]) -> f32 {
    let zc = x
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    zc as f32 / 2.0 / (x.len() as f32 / 48_000.0)
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn connect_pair() -> (Connection, Connection) {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
    let baddr = bs.local_addr().unwrap();
    let t = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(5))).unwrap()
    });
    let a = Connection::connect(
        Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap()),
        &alice,
        b_pub,
        Route::Direct(baddr),
        Duration::from_secs(5),
    )
    .unwrap();
    (a, t.join().unwrap())
}

/// Feed `secs` of tone from A (paced like a real mic) and collect what B plays.
fn run(mute_a: bool, ptt_a: Option<bool>) -> Vec<f32> {
    let (a, b) = connect_pair();
    let (a_tx, a_rx) = mpsc::sync_channel(16);
    let (_b_tx, b_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let a_ctl = Controls::new(ptt_a.is_some(), false);
    a_ctl.muted.store(mute_a, Ordering::Relaxed);
    if let Some(talk) = ptt_a {
        a_ctl.talk.store(talk, Ordering::Relaxed);
    }
    let call_a = Call::start(
        Arc::new(a),
        a_rx,
        a_ctl,
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();
    let call_b = Call::start(
        Arc::new(b),
        b_rx,
        Controls::new(false, true),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();

    let start = Instant::now();
    let mut played = Vec::new();
    let mut frame = vec![0.0f32; FRAME];
    for k in 0..75 {
        a_tx.send(tone(k)).unwrap();
        // "Speaker" on B pulls one frame per 20 ms tick.
        let tick = start + Duration::from_millis(20 * (k as u64 + 1));
        if let Some(d) = tick.checked_duration_since(Instant::now()) {
            thread::sleep(d);
        }
        call_b.jitter.lock().unwrap().pop(&mut frame);
        played.extend_from_slice(&frame);
    }
    let stats = call_b.jitter.lock().unwrap().stats;
    assert!(
        stats.played > 40,
        "B should have received a steady stream even when A is quiet: {stats:?}"
    );
    call_a.hang_up();
    call_b.hang_up();
    played
}

#[test]
fn tone_crosses_the_call() {
    let out = run(false, None);
    // Skip the first 10 frames (prebuffer + codec warm-up).
    let tail = &out[FRAME * 10..];
    let level = rms(tail);
    let f = freq(tail);
    assert!(level > 0.1, "too quiet: {level}");
    assert!((f - 440.0).abs() < 25.0, "wrong pitch: {f}");
}

#[test]
fn muted_sends_silence_but_keeps_the_stream() {
    let out = run(true, None);
    assert!(rms(&out[FRAME * 10..]) < 0.01);
}

#[test]
fn push_to_talk_gates_audio() {
    assert!(rms(&run(false, Some(false))[FRAME * 10..]) < 0.01);
    assert!(rms(&run(false, Some(true))[FRAME * 10..]) > 0.1);
}

#[test]
fn character_cards_cross_both_ways() {
    let (a, b) = connect_pair();
    let (a_tx, a_rx) = mpsc::sync_channel(16);
    let (b_tx, b_rx) = mpsc::sync_channel(16);
    let a_ctl = Controls::new(false, false);
    *a_ctl.card.lock().unwrap() = Some("card-v1|Ayla".into());
    let b_ctl = Controls::new(false, false);
    *b_ctl.card.lock().unwrap() = Some("card-v1|Brom".into());
    let call_a = Call::start(
        Arc::new(a),
        a_rx,
        a_ctl,
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();
    let call_b = Call::start(
        Arc::new(b),
        b_rx,
        b_ctl,
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();
    let card = |call: &Call| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(CallEvent::Card(c)) = call.events.recv_timeout(Duration::from_millis(50)) {
                return c;
            }
        }
        panic!("no card");
    };
    for k in 0..10 {
        a_tx.send(tone(k)).unwrap();
        b_tx.send(tone(k)).unwrap();
    }
    assert_eq!(card(&call_b), "card-v1|Ayla");
    assert_eq!(card(&call_a), "card-v1|Brom");
    call_a.hang_up();
    call_b.hang_up();
}

#[test]
fn letting_go_of_push_to_talk_keeps_the_last_syllable() {
    // Hold the key for 40 frames, then let go: a short tail still goes out
    // (what was said just before letting go), then silence.
    let (a, b) = connect_pair();
    let (a_tx, a_rx) = mpsc::sync_channel(16);
    let (_b_tx, b_rx) = mpsc::sync_channel::<Vec<f32>>(16);
    let a_ctl = Controls::new(true, false);
    a_ctl.talk.store(true, Ordering::Relaxed);
    let call_a = Call::start(
        Arc::new(a),
        a_rx,
        a_ctl.clone(),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();
    let call_b = Call::start(
        Arc::new(b),
        b_rx,
        Controls::new(false, true),
        DEFAULT_BITRATE,
        3,
        std::env::temp_dir(),
    )
    .unwrap();
    let start = Instant::now();
    let mut loud = Vec::new();
    let mut frame = vec![0.0f32; FRAME];
    for k in 0..100 {
        if k == 40 {
            // Let the frames already sent clear the pipeline first.
            thread::sleep(Duration::from_millis(30));
            a_ctl.talk.store(false, Ordering::Relaxed);
        }
        a_tx.send(tone(k)).unwrap();
        let tick = start + Duration::from_millis(20 * (k as u64 + 1));
        if let Some(d) = tick.checked_duration_since(Instant::now()) {
            thread::sleep(d);
        }
        call_b.jitter.lock().unwrap().pop(&mut frame);
        loud.push(rms(&frame) > 0.05);
    }
    call_a.hang_up();
    call_b.hang_up();
    let last_loud = loud.iter().rposition(|l| *l).expect("tone never arrived");
    let first_loud = loud.iter().position(|l| *l).unwrap();
    // 40 held frames plus the tail, give or take codec ramp-up. A busy
    // machine can deliver one frame a little late, which stretches the span.
    let span = last_loud - first_loud + 1;
    let want = 40 + sending::call::PTT_TAIL_FRAMES as usize;
    assert!(
        span + 3 >= want && span <= want + 6,
        "heard {span} frames, expected about {want}: {loud:?}"
    );
    assert!(loud[90..].iter().all(|l| !l), "silence after the tail");
}
