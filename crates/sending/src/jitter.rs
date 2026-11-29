//! Jitter buffer: reorders packets, hides loss (Opus FEC, then PLC), and
//! keeps latency bounded.

use crate::codec::{Decoder, FRAME};
use std::collections::BTreeMap;

const MAX_HELD: usize = 50; // 1 s
const MAX_CONCEAL: u32 = 10; // then go quiet and re-buffer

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
        if !self.streams.contains_key(&id) && self.streams.len() >= MAX_SPEAKERS {
            return;
        }
        let target = self.target;
        self.streams
            .entry(id)
            .or_insert_with(|| Stream::new(target))
            .push(seq, data);
        self.sum_stats();
    }

    /// Someone left: drop their buffer.
    pub fn remove(&mut self, id: u8) {
        self.streams.remove(&id);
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

/// One speaker's packets and decoder.
struct Stream {
    decoder: Decoder,
    packets: BTreeMap<u32, Vec<u8>>,
    next: u32,
    playing: bool,
    missing_run: u32,
    /// Frames to hold before starting playback (20 ms each).
    target: usize,
    stats: JitterStats,
    /// Peak level of the last played frame (for a level meter).
    level: f32,
}

impl Stream {
    fn new(target_frames: usize) -> Self {
        Stream {
            decoder: Decoder::new().expect("opus decoder"),
            packets: BTreeMap::new(),
            next: 0,
            playing: false,
            missing_run: 0,
            target: target_frames.max(1),
            stats: JitterStats::default(),
            level: 0.0,
        }
    }

    fn push(&mut self, seq: u32, data: Vec<u8>) {
        if self.playing && seq < self.next {
            self.stats.late += 1;
            return;
        }
        self.packets.insert(seq, data);
        while self.packets.len() > MAX_HELD {
            self.packets.pop_first();
        }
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
        // Too much queued (sender clock faster, or a burst): drop a frame.
        if self.packets.len() > self.target + 8 {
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
