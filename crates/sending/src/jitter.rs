//! Jitter buffer: reorders packets, hides loss (Opus FEC, then PLC), and
//! keeps latency low.
//!
//! Latency control, per speaker:
//! * The *target* depth starts at the configured number of frames (the
//!   `--jitter` setting, also the floor) and rises when packets arrive
//!   unevenly: it follows the 95th percentile of how late packets are
//!   relative to the earliest ones over the last few seconds.
//! * A late packet is waited for (concealing meanwhile) rather than skipped,
//!   which adds a frame of delay; so does a sender whose clock runs a little
//!   fast. Whatever the buffer held *beyond* the target for a whole 2 s
//!   window is surplus, and is trimmed one frame at a time, preferably while
//!   the speaker is quiet so the skip isn't heard.

use crate::codec::{Decoder, FRAME};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

const MAX_HELD: usize = 50; // 1 s
const MAX_CONCEAL: u32 = 10; // then go quiet and re-buffer
/// Highest target the jitter estimate may push the buffer to (240 ms):
/// beyond that, conversation suffers more than from the odd concealed frame.
pub const MAX_TARGET: usize = 12;
/// Frames per latency-trimming window (2 s).
const WINDOW: u32 = 100;
/// Output level below which a frame counts as a pause (a skip there is
/// inaudible).
const QUIET: f32 = 0.02;
/// Trim even mid-speech once a surplus has waited this many frames for a pause.
const TRIM_PATIENCE: u32 = 3 * WINDOW;
/// Packet arrivals kept for the jitter estimate (5 s).
const ARRIVALS: usize = 250;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JitterStats {
    pub played: u64,
    pub fec: u64,
    pub concealed: u64,
    pub late: u64,
    pub skipped: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Normal,
    Fec,
    Concealed,
    Silence,
}

/// Plays one or more voices: each speaker (a group call has several) gets
/// its own reordering buffer and Opus decoder, and their audio is mixed.
/// A 1:1 call simply has one stream, numbered 0.
pub struct JitterBuffer {
    streams: std::collections::BTreeMap<u8, Stream>,
    target: usize,
    /// Totals across all speakers.
    pub stats: JitterStats,
    /// Peak level of the last mixed frame (for a level meter).
    pub level: f32,
    /// "Sound off": keep receiving (and metering `level`) but play silence.
    pub silence_output: bool,
    /// Copy of every frame handed to the speaker, for the echo canceller.
    pub tap: Option<std::sync::mpsc::SyncSender<Vec<f32>>>,
    scratch: Vec<f32>,
}

/// Most voices mixed at once.
pub const MAX_SPEAKERS: usize = 16;

impl JitterBuffer {
    pub fn new(target_frames: usize) -> Self {
        JitterBuffer {
            streams: std::collections::BTreeMap::new(),
            target: target_frames.max(1),
            stats: JitterStats::default(),
            level: 0.0,
            silence_output: false,
            tap: None,
            scratch: vec![0.0; FRAME],
        }
    }

    /// A packet from the (only) other person in a 1:1 call, or the host.
    pub fn push(&mut self, seq: u32, data: Vec<u8>) {
        self.push_from(0, seq, data)
    }

    /// A packet from speaker `id` in a group call.
    pub fn push_from(&mut self, id: u8, seq: u32, data: Vec<u8>) {
        self.push_from_at(id, seq, data, Instant::now())
    }

    /// Like [`JitterBuffer::push_from`], for a packet that arrived at `at`.
    pub fn push_from_at(&mut self, id: u8, seq: u32, data: Vec<u8>, at: Instant) {
        if !self.streams.contains_key(&id) && self.streams.len() >= MAX_SPEAKERS {
            return;
        }
        let target = self.target;
        self.streams
            .entry(id)
            .or_insert_with(|| Stream::new(target))
            .push(seq, data, at);
        self.sum_stats();
    }

    /// The current target depth of each speaker's buffer, in frames.
    pub fn targets(&self) -> Vec<(u8, usize)> {
        self.streams.iter().map(|(id, s)| (*id, s.target)).collect()
    }

    /// Someone left: drop their buffer.
    pub fn remove(&mut self, id: u8) {
        self.streams.remove(&id);
    }

    /// Keep only the speakers `keep` says yes to (a guest prunes people the
    /// host no longer lists).
    pub fn retain(&mut self, keep: impl Fn(u8) -> bool) {
        self.streams.retain(|id, _| keep(*id));
    }

    /// Current level per speaker (for "who's talking").
    pub fn levels(&self) -> Vec<(u8, f32)> {
        self.streams.iter().map(|(id, s)| (*id, s.level)).collect()
    }

    pub fn buffered(&self) -> usize {
        self.streams.values().map(|s| s.buffered()).sum()
    }

    fn sum_stats(&mut self) {
        let mut t = JitterStats::default();
        for s in self.streams.values() {
            t.played += s.stats.played;
            t.fec += s.stats.fec;
            t.concealed += s.stats.concealed;
            t.late += s.stats.late;
            t.skipped += s.stats.skipped;
        }
        self.stats = t;
    }

    /// Produce the next 20 ms of audio (all speakers mixed).
    pub fn pop(&mut self, out: &mut [f32]) -> Frame {
        assert_eq!(out.len(), FRAME);
        out.fill(0.0);
        let mut best = Frame::Silence;
        let rank = |f: &Frame| match f {
            Frame::Normal => 3,
            Frame::Fec => 2,
            Frame::Concealed => 1,
            Frame::Silence => 0,
        };
        let mut level = 0.0f32;
        for s in self.streams.values_mut() {
            let k = s.pop_inner(&mut self.scratch);
            for (o, x) in out.iter_mut().zip(&self.scratch) {
                *o += x;
            }
            level = level.max(s.level);
            if rank(&k) > rank(&best) {
                best = k;
            }
        }
        if self.streams.len() > 1 {
            // Several people at once can exceed full scale; clip gently.
            for o in out.iter_mut() {
                *o = o.clamp(-1.0, 1.0);
            }
        }
        self.level = level;
        self.sum_stats();
        if self.silence_output {
            out.fill(0.0);
        }
        if let Some(t) = &self.tap {
            // Never block the audio thread; a dropped reference frame is harmless.
            let _ = t.try_send(out.to_vec());
        }
        best
    }
}

/// When packets arrived, to measure how unevenly they come.
#[derive(Default)]
struct Arrivals {
    /// The first packet's sequence number and arrival time: the reference.
    origin: Option<(u32, Instant)>,
    /// Recent (expected, arrival - expected) times in ms since the origin.
    transit: VecDeque<(f64, f64)>,
    last_seq: Option<u32>,
    last_at: Option<Instant>,
    since_estimate: u32,
}

impl Arrivals {
    fn add(&mut self, seq: u32, at: Instant) {
        // A jump this big is a new stream (or a reset), not network delay;
        // after a long silence the old timings say nothing about now.
        if self.last_seq.is_some_and(|l| l.abs_diff(seq) > 1000)
            || self
                .last_at
                .is_some_and(|t| at.saturating_duration_since(t).as_secs() >= 5)
        {
            *self = Arrivals::default();
        }
        self.last_seq = Some(seq);
        self.last_at = Some(at);
        let (s0, t0) = *self.origin.get_or_insert((seq, at));
        let expected = seq.wrapping_sub(s0) as i32 as f64 * 20.0;
        let actual = at.saturating_duration_since(t0).as_secs_f64() * 1000.0;
        self.transit.push_back((expected, actual - expected));
        if self.transit.len() > ARRIVALS {
            self.transit.pop_front();
        }
        self.since_estimate += 1;
    }

    /// Frames of delay that cover 95% of recent packets, once there is
    /// enough history. A steady trend (the two clocks running at slightly
    /// different speeds) is fitted out first: that is drift, which trimming
    /// handles, not jitter.
    fn jitter_frames(&self) -> Option<usize> {
        let n = self.transit.len();
        if n < 50 {
            return None;
        }
        let nf = n as f64;
        let (sx, sy) = self
            .transit
            .iter()
            .fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
        let (mx, my) = (sx / nf, sy / nf);
        let (sxy, sxx) = self.transit.iter().fold((0.0, 0.0), |(a, b), (x, y)| {
            (a + (x - mx) * (y - my), b + (x - mx) * (x - mx))
        });
        let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        let resid: Vec<f64> = self
            .transit
            .iter()
            .map(|(x, y)| y - (my + slope * (x - mx)))
            .collect();
        let fastest = resid.iter().copied().fold(f64::INFINITY, f64::min);
        let mut late: Vec<f64> = resid.iter().map(|r| r - fastest).collect();
        late.sort_by(|a, b| a.total_cmp(b));
        let p95 = late[(n * 95 / 100).min(n - 1)];
        Some((p95 / 20.0).ceil() as usize)
    }
}

/// One speaker's packets and decoder.
struct Stream {
    decoder: Decoder,
    packets: BTreeMap<u32, Vec<u8>>,
    next: u32,
    playing: bool,
    missing_run: u32,
    /// Frames to hold before starting playback (20 ms each), and the depth
    /// latency trimming aims for. Never below `floor`.
    target: usize,
    floor: usize,
    arrivals: Arrivals,
    /// Smallest depth seen during the current trimming window.
    window_min: usize,
    window_pops: u32,
    /// Surplus frames waiting to be trimmed, and for how long.
    trim: usize,
    trim_wait: u32,
    stats: JitterStats,
    /// Peak level of the last played frame (for a level meter).
    level: f32,
}

impl Stream {
    fn new(target_frames: usize) -> Self {
        let floor = target_frames.clamp(1, MAX_TARGET);
        Stream {
            decoder: Decoder::new().expect("opus decoder"),
            packets: BTreeMap::new(),
            next: 0,
            playing: false,
            missing_run: 0,
            target: floor,
            floor,
            arrivals: Arrivals::default(),
            window_min: usize::MAX,
            window_pops: 0,
            trim: 0,
            trim_wait: 0,
            stats: JitterStats::default(),
            level: 0.0,
        }
    }

    fn push(&mut self, seq: u32, data: Vec<u8>, at: Instant) {
        self.arrivals.add(seq, at);
        if self.arrivals.since_estimate >= 25 {
            self.arrivals.since_estimate = 0;
            if let Some(j) = self.arrivals.jitter_frames() {
                self.target = (j + 1).clamp(self.floor, MAX_TARGET);
            }
        }
        if self.playing && seq < self.next {
            self.stats.late += 1;
            return;
        }
        self.packets.insert(seq, data);
        while self.packets.len() > MAX_HELD {
            self.packets.pop_first();
        }
    }

    /// Frames ready to play from `next` on.
    fn depth(&self) -> usize {
        self.packets.range(self.next..).count()
    }

    /// Latency trimming: note this frame's depth; at the end of each window,
    /// whatever stayed above the target the whole time is surplus. Returns
    /// true if a frame should be dropped now.
    fn should_trim(&mut self, depth: usize) -> bool {
        self.window_min = self.window_min.min(depth);
        self.window_pops += 1;
        if self.window_pops >= WINDOW {
            if self.window_min != usize::MAX && self.window_min > self.target {
                // Trim gently: at most two frames per window.
                self.trim = (self.window_min - self.target).min(2);
            }
            self.window_min = usize::MAX;
            self.window_pops = 0;
        }
        if self.trim == 0 || depth <= self.target {
            self.trim = if depth <= self.target { 0 } else { self.trim };
            self.trim_wait = 0;
            return false;
        }
        self.trim_wait += 1;
        if self.level < QUIET || self.trim_wait > TRIM_PATIENCE {
            self.trim -= 1;
            self.trim_wait = 0;
            return true;
        }
        false
    }

    fn buffered(&self) -> usize {
        self.packets.len()
    }

    fn pop_inner(&mut self, out: &mut [f32]) -> Frame {
        assert_eq!(out.len(), FRAME);
        if !self.playing {
            if self.packets.len() >= self.target {
                self.playing = true;
                self.next = *self.packets.keys().next().unwrap();
                self.missing_run = 0;
            } else {
                out.fill(0.0);
                self.level = 0.0;
                return Frame::Silence;
            }
        }
        // Far too much queued (a burst after a stall): drop a frame now.
        // Smaller, lasting surpluses are trimmed at quiet moments instead.
        let depth = self.depth();
        let trim = self.should_trim(depth);
        if self.packets.len() > self.target + 8 || trim {
            if let Some((&first, _)) = self.packets.iter().next() {
                self.packets.remove(&first);
                self.next = first.wrapping_add(1);
                self.stats.skipped += 1;
            }
        }
        // Skip a gap we'd never fill (stream jumped ahead).
        if let Some((&first, _)) = self.packets.iter().next() {
            if first > self.next.saturating_add(MAX_HELD as u32) {
                self.next = first;
            }
        }
        let kind = if let Some(p) = self.packets.remove(&self.next) {
            if !self.decoder.decode(&p, out) {
                self.decoder.conceal(out);
            }
            self.missing_run = 0;
            self.stats.played += 1;
            Frame::Normal
        } else if let Some(p) = self.packets.get(&self.next.wrapping_add(1)) {
            let ok = self.decoder.decode_fec(&p.clone(), out);
            if !ok {
                self.decoder.conceal(out);
            }
            self.missing_run = 0;
            self.stats.fec += 1;
            Frame::Fec
        } else {
            self.missing_run += 1;
            if self.missing_run > MAX_CONCEAL {
                self.playing = false;
                out.fill(0.0);
                self.level = 0.0;
                return Frame::Silence;
            }
            self.decoder.conceal(out);
            self.stats.concealed += 1;
            if self.packets.is_empty() {
                // Underrun: nothing newer has arrived, so the packet is most
                // likely late rather than lost. Conceal but keep waiting for
                // it instead of skipping past it (adds one frame of delay,
                // which the "too much queued" rule above trims later).
                self.level = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                return Frame::Concealed;
            }
            Frame::Concealed
        };
        self.next = self.next.wrapping_add(1);
        self.level = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{Encoder, DEFAULT_BITRATE};

    fn frames(n: usize) -> Vec<Vec<u8>> {
        let mut e = Encoder::new(DEFAULT_BITRATE).unwrap();
        (0..n)
            .map(|k| {
                let pcm: Vec<f32> = (0..FRAME)
                    .map(|i| {
                        (((k * FRAME + i) as f32) * 440.0 * std::f32::consts::TAU / 48_000.0).sin()
                            * 0.3
                    })
                    .collect();
                e.encode(&pcm).unwrap()
            })
            .collect()
    }

    #[test]
    fn reorders_and_recovers_loss() {
        let f = frames(10);
        let mut j = JitterBuffer::new(3);
        // Arrive out of order, frame 4 lost.
        for &i in &[1usize, 0, 2, 3, 6, 5, 7, 8, 9] {
            j.push(i as u32, f[i].clone());
        }
        let mut out = vec![0.0; FRAME];
        let kinds: Vec<Frame> = (0..10).map(|_| j.pop(&mut out)).collect();
        assert_eq!(kinds[4], Frame::Fec);
        assert_eq!(kinds.iter().filter(|k| **k == Frame::Normal).count(), 9);
        // A duplicate of an already-played frame is dropped.
        j.push(2, f[2].clone());
        assert_eq!(j.stats.late, 1);
    }

    #[test]
    fn prebuffers_then_goes_quiet_when_stream_stops() {
        let f = frames(2);
        let mut j = JitterBuffer::new(2);
        let mut out = vec![0.0; FRAME];
        j.push(0, f[0].clone());
        assert_eq!(j.pop(&mut out), Frame::Silence);
        j.push(1, f[1].clone());
        assert_eq!(j.pop(&mut out), Frame::Normal);
        assert_eq!(j.pop(&mut out), Frame::Normal);
        for _ in 0..MAX_CONCEAL {
            assert_eq!(j.pop(&mut out), Frame::Concealed);
        }
        assert_eq!(j.pop(&mut out), Frame::Silence);
    }

    #[test]
    fn mixes_several_speakers_and_tracks_each_level() {
        let f = frames(6);
        let mut j = JitterBuffer::new(1);
        let mut out = vec![0.0; FRAME];
        for k in 0..6 {
            j.push_from(1, k, f[k as usize].clone());
        }
        j.pop(&mut out);
        let one = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        for k in 0..6 {
            j.push_from(2, k, f[k as usize].clone());
        }
        j.pop(&mut out);
        j.pop(&mut out);
        let two = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(two > one * 1.5, "second voice should add: {one} -> {two}");
        let levels = j.levels();
        assert_eq!(levels.len(), 2);
        assert!(levels.iter().all(|(_, l)| *l > 0.1));
        j.remove(2);
        assert_eq!(j.levels().len(), 1);
    }

    /// Simulate `secs` of a call on speaker 0: packet `seq` arrives
    /// `arrival(seq)` ms after the start (None: lost), and the speaker pulls a
    /// frame every 20 ms. Returns the buffer depth before each pull.
    fn simulate(
        j: &mut JitterBuffer,
        secs: f64,
        arrival: impl Fn(u32) -> Option<f64>,
    ) -> Vec<usize> {
        simulate_with(j, &frames(50), secs, arrival)
    }

    /// Speech-like: 1 s of tone, then half a second of silence, repeating.
    fn speech(n: usize) -> Vec<Vec<u8>> {
        let mut e = Encoder::new(DEFAULT_BITRATE).unwrap();
        (0..n)
            .map(|k| {
                let pcm: Vec<f32> = (0..FRAME)
                    .map(|i| {
                        if k % 75 < 50 {
                            (((k * FRAME + i) as f32) * 300.0 * std::f32::consts::TAU / 48_000.0)
                                .sin()
                                * 0.3
                        } else {
                            0.0
                        }
                    })
                    .collect();
                e.encode(&pcm).unwrap()
            })
            .collect()
    }

    fn simulate_with(
        j: &mut JitterBuffer,
        f: &[Vec<u8>],
        secs: f64,
        arrival: impl Fn(u32) -> Option<f64>,
    ) -> Vec<usize> {
        let period = f.len();
        let t0 = std::time::Instant::now();
        let pops = (secs * 50.0) as u32;
        let mut packets: Vec<(f64, u32)> = (0..pops + 200)
            .filter_map(|seq| arrival(seq).map(|t| (t, seq)))
            .collect();
        packets.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut next = 0;
        let mut out = vec![0.0; FRAME];
        let mut depths = Vec::new();
        for k in 0..pops {
            let now = k as f64 * 20.0;
            while next < packets.len() && packets[next].0 <= now {
                let (t, seq) = packets[next];
                let at = t0 + std::time::Duration::from_secs_f64(t / 1000.0);
                j.push_from_at(0, seq, f[seq as usize % period].clone(), at);
                next += 1;
            }
            depths.push(j.buffered());
            j.pop(&mut out);
        }
        depths
    }

    fn mean(x: &[usize]) -> f64 {
        x.iter().sum::<usize>() as f64 / x.len().max(1) as f64
    }

    #[test]
    fn a_fast_sender_clock_does_not_build_up_delay() {
        // The sender's clock runs 1% fast: an extra frame every 2 seconds.
        // Without trimming, delay climbs to the 8-frame emergency limit
        // (220 ms). With pauses in the speech, surplus goes in the pauses.
        let mut j = JitterBuffer::new(3);
        let depths = simulate_with(&mut j, &speech(150), 60.0, |seq| Some(seq as f64 * 19.8));
        let tail = mean(&depths[depths.len() - 500..]);
        assert!(tail <= 4.5, "average depth {tail:.1} frames at the end");
        assert_eq!(j.targets(), vec![(0, 3)], "drift is not jitter");
    }

    #[test]
    fn non_stop_talking_is_trimmed_too_just_less_eagerly() {
        // No pauses at all (a continuous tone) and a 0.25% fast clock: the
        // surplus can't wait for a pause forever.
        let mut j = JitterBuffer::new(3);
        let depths = simulate(&mut j, 120.0, |seq| Some(seq as f64 * 19.95));
        let tail = mean(&depths[depths.len() - 500..]);
        assert!(tail <= 5.5, "average depth {tail:.1} frames at the end");
    }

    #[test]
    fn a_network_stall_does_not_leave_lasting_delay() {
        // Everything is held up for 150 ms and then arrives at once. We
        // conceal and wait meanwhile, which adds delay; the surplus is
        // trimmed again within a few windows (in the speech pauses).
        let mut j = JitterBuffer::new(3);
        let stall = |seq: u32| {
            let t = seq as f64 * 20.0;
            Some(if (4000.0..4150.0).contains(&t) {
                4150.0
            } else {
                t
            })
        };
        let depths = simulate_with(&mut j, &speech(150), 20.0, stall);
        let before = mean(&depths[100..200]);
        let after = mean(&depths[depths.len() - 100..]);
        assert!(j.stats.concealed > 0, "the stall must have been felt");
        assert!(after <= before + 1.0, "{before:.1} -> {after:.1}");
        assert_eq!(j.targets(), vec![(0, 3)], "one stall is not jitter");
    }

    #[test]
    fn a_bursty_network_raises_the_target_and_a_calm_one_lowers_it() {
        // Packets come in clumps of four every 80 ms (up to 60 ms late) for
        // 20 s, then evenly again.
        let mut j = JitterBuffer::new(2);
        let bursty = |seq: u32| (seq / 4) as f64 * 80.0 + 60.0;
        simulate(&mut j, 20.0, |seq| Some(bursty(seq)));
        let raised = j.targets()[0].1;
        assert!(raised >= 4, "target {raised}");
        let concealed_bursty = j.stats.concealed;
        // Calm again: back to the configured floor.
        let mut j3 = JitterBuffer::new(2);
        simulate(&mut j3, 30.0, |seq| {
            if seq < 500 {
                Some(bursty(seq))
            } else {
                Some(bursty(500) + (seq - 500) as f64 * 20.0)
            }
        });
        assert_eq!(j3.targets()[0].1, 2, "should relax to the floor");
        // Adapting keeps concealment rare despite the clumps.
        let total = j.stats.played + j.stats.fec + concealed_bursty;
        assert!(
            (concealed_bursty as f64) < 0.05 * total as f64,
            "{:?}",
            j.stats
        );
    }

    #[test]
    fn hostile_sequence_numbers_do_not_panic() {
        // Numbers near the top of the range used to overflow (a panic in
        // debug builds) when a stream started or jumped there.
        let f = frames(3);
        let mut j = JitterBuffer::new(1);
        let mut out = vec![0.0; FRAME];
        for (k, seq) in [u32::MAX - 1, u32::MAX, 0, 5, u32::MAX - 60]
            .into_iter()
            .enumerate()
        {
            j.push(seq, f[k % 3].clone());
            for _ in 0..3 {
                j.pop(&mut out);
            }
        }
        for _ in 0..80 {
            j.pop(&mut out);
        }
    }

    #[test]
    fn late_packet_after_underrun_is_still_played() {
        let f = frames(4);
        let mut j = JitterBuffer::new(1);
        let mut out = vec![0.0; FRAME];
        j.push(0, f[0].clone());
        assert_eq!(j.pop(&mut out), Frame::Normal);
        // Frame 1 is late: we conceal, but don't give up on it.
        assert_eq!(j.pop(&mut out), Frame::Concealed);
        j.push(1, f[1].clone());
        assert_eq!(j.pop(&mut out), Frame::Normal);
        assert_eq!(j.stats.late, 0);
    }
}
