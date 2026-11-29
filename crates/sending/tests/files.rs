//! File transfer over a real encrypted call on localhost, including through
//! a proxy that drops packets, to exercise acks and retransmits.

use sending::call::{Call, CallEvent, Controls};
use sending::codec::DEFAULT_BITRATE;
use sending_proto::identity::Identity;
use sending_proto::session::{Connection, Route};
use std::fs;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sending-files-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn pseudo_random(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// UDP forwarder between a caller and `callee` that drops `loss_pct`% of packets.
fn lossy_proxy(callee: SocketAddr, loss_pct: u64, stop: Arc<AtomicBool>) -> SocketAddr {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let addr = s.local_addr().unwrap();
    thread::spawn(move || {
        let mut caller: Option<SocketAddr> = None;
        let mut buf = [0u8; 2048];
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        while !stop.load(Ordering::Relaxed) {
            let Ok((n, from)) = s.recv_from(&mut buf) else {
                continue;
            };
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            if x % 100 < loss_pct {
                continue;
            }
            let to = if from == callee {
                match caller {
                    Some(c) => c,
                    None => continue,
                }
            } else {
                caller = Some(from);
                callee
            };
            let _ = s.send_to(&buf[..n], to);
        }
    });
    addr
}

struct Pair {
    a: Call,
    b: Call,
    // Keep the capture channels open so the send threads keep running.
    _a_mic: SyncSender<Vec<f32>>,
    _b_mic: SyncSender<Vec<f32>>,
    stop_proxy: Arc<AtomicBool>,
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.stop_proxy.store(true, Ordering::Relaxed);
    }
}

fn start_pair(loss_pct: u64, a_dir: PathBuf, b_dir: PathBuf) -> Pair {
    let alice = Identity::generate();
    let bob = Identity::generate();
    let (a_pub, b_pub) = (alice.public, bob.public);
    let bs = Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap());
    let baddr = bs.local_addr().unwrap();
    let stop_proxy = Arc::new(AtomicBool::new(false));
    let target = if loss_pct > 0 {
        lossy_proxy(baddr, loss_pct, stop_proxy.clone())
    } else {
        baddr
    };
    let t = thread::spawn(move || {
        Connection::accept(bs, &bob, &[a_pub], None, &[], Some(Duration::from_secs(10))).unwrap()
    });
    let a = Connection::connect(
        Arc::new(UdpSocket::bind("127.0.0.1:0").unwrap()),
        &alice,
        b_pub,
        Route::Direct(target),
        Duration::from_secs(10),
    )
    .unwrap();
    let b = t.join().unwrap();
    let (a_mic, a_rx) = mpsc::sync_channel(16);
    let (b_mic, b_rx) = mpsc::sync_channel(16);
    let a = Call::start(
        Arc::new(a),
        a_rx,
        Controls::new(false, false),
        DEFAULT_BITRATE,
        3,
        a_dir,
    )
    .unwrap();
    let b = Call::start(
        Arc::new(b),
        b_rx,
        Controls::new(false, false),
        DEFAULT_BITRATE,
        3,
        b_dir,
    )
    .unwrap();
    Pair {
        a,
        b,
        _a_mic: a_mic,
        _b_mic: b_mic,
        stop_proxy,
    }
}

fn wait_for(call: &Call, secs: u64, want: impl Fn(&CallEvent) -> bool) -> CallEvent {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if let Ok(e) = call.events.recv_timeout(Duration::from_millis(50)) {
            if want(&e) {
                return e;
            }
        }
    }
    panic!("event not received in {secs}s");
}

fn transfer(loss_pct: u64, size: usize, name: &str) {
    let src_dir = tmpdir(&format!("src{loss_pct}-{size}"));
    let a_dir = tmpdir(&format!("a{loss_pct}-{size}"));
    let b_dir = tmpdir(&format!("b{loss_pct}-{size}"));
    let data = pseudo_random(size, 42 + loss_pct);
    let src = src_dir.join(name);
    fs::write(&src, &data).unwrap();
    // A file with the same name already exists: it must not be overwritten.
    fs::write(b_dir.join(name), b"keep me").unwrap();

    let p = start_pair(loss_pct, a_dir.clone(), b_dir.clone());
    p.a.files.send_file(&src).unwrap();
    let CallEvent::FileOffered {
        id,
        name: got,
        size: sz,
        ..
    } = wait_for(&p.b, 10, |e| matches!(e, CallEvent::FileOffered { .. }))
    else {
        unreachable!()
    };
    assert_eq!(got, name);
    assert_eq!(sz, size as u64);
    p.b.files.accept(id).unwrap();
    let CallEvent::FileReceived { path, .. } =
        wait_for(&p.b, 60, |e| matches!(e, CallEvent::FileReceived { .. }))
    else {
        unreachable!()
    };
    assert_eq!(fs::read(&path).unwrap(), data, "contents must match");
    assert_ne!(
        path,
        b_dir.join(name),
        "must not overwrite an existing file"
    );
    assert_eq!(fs::read(b_dir.join(name)).unwrap(), b"keep me");
    wait_for(&p.a, 10, |e| matches!(e, CallEvent::FileSent { .. }));
    // No leftover part files.
    let leftovers: Vec<_> = fs::read_dir(&b_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
        .collect();
    assert!(leftovers.is_empty());
    drop(p);
    for d in [src_dir, a_dir, b_dir] {
        let _ = fs::remove_dir_all(d);
    }
}

#[test]
fn file_crosses_the_call() {
    transfer(0, 700_000, "photo.jpg");
}

#[test]
fn file_survives_packet_loss() {
    transfer(10, 300_000, "lossy photo.png");
}

#[test]
fn empty_file_works() {
    transfer(0, 0, "empty.txt");
}

#[test]
fn declined_offer_tells_the_sender_and_writes_nothing() {
    let src_dir = tmpdir("decl-src");
    let b_dir = tmpdir("decl-b");
    let src = src_dir.join("secret.txt");
    fs::write(&src, b"hello").unwrap();
    let p = start_pair(0, tmpdir("decl-a"), b_dir.clone());
    p.a.files.send_file(&src).unwrap();
    let CallEvent::FileOffered { id, .. } =
        wait_for(&p.b, 10, |e| matches!(e, CallEvent::FileOffered { .. }))
    else {
        unreachable!()
    };
    p.b.files.cancel(id).unwrap();
    wait_for(&p.a, 10, |e| matches!(e, CallEvent::FileFailed { .. }));
    assert_eq!(fs::read_dir(&b_dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(src_dir);
    let _ = fs::remove_dir_all(b_dir);
}

#[test]
fn a_flood_of_offers_is_capped() {
    // A peer offering file after file can't pile up unanswered offers without
    // limit; past the cap they are declined automatically.
    let src_dir = tmpdir("flood-src");
    let src = src_dir.join("tiny.txt");
    fs::write(&src, b"x").unwrap();
    let p = start_pair(0, tmpdir("flood-a"), tmpdir("flood-b"));
    for _ in 0..40 {
        p.a.files.send_file(&src).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut declined = 0;
    while declined < 8 && Instant::now() < deadline {
        if let Ok(CallEvent::FileFailed { .. }) = p.a.events.recv_timeout(Duration::from_millis(50))
        {
            declined += 1;
        }
    }
    assert_eq!(declined, 8, "offers past the cap must be declined");
    assert_eq!(p.b.pending_offers().len(), 32);
    let _ = fs::remove_dir_all(src_dir);
}

#[test]
fn offering_a_big_file_does_not_wait_for_its_hash() {
    // Hashing a big file takes a while; the call screen must not freeze for
    // it. (40 MB is plenty to show it: unoptimised test builds hash slowly.)
    let src_dir = tmpdir("big-src");
    let big = src_dir.join("big.bin");
    fs::File::create(&big)
        .unwrap()
        .set_len(40 * 1024 * 1024)
        .unwrap();
    let p = start_pair(0, tmpdir("big-a"), tmpdir("big-b"));
    let t = Instant::now();
    let id = p.a.files.send_file(&big).unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(100),
        "send_file took {:?}",
        t.elapsed()
    );
    // It shows as being prepared, and the offer follows once it's hashed.
    assert!(p
        .a
        .files
        .progress()
        .iter()
        .any(|x| x.id == id && x.phase == sending::transfer::Phase::Preparing));
    let CallEvent::FileOffered { size, .. } =
        wait_for(&p.b, 30, |e| matches!(e, CallEvent::FileOffered { .. }))
    else {
        unreachable!()
    };
    assert_eq!(size, 40 * 1024 * 1024);
    let _ = fs::remove_dir_all(src_dir);
}
