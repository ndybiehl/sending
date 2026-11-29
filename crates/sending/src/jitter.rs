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

pub struct JitterBuffer {
    decoder: Decoder,
    packets: BTreeMap<u32, Vec<u8>>,
    next: u32,
    playing: bool,
    missing_run: u32,
    /// Frames to hold before starting playback (20 ms each).
    pub target: usize,
    pub stats: JitterStats,
    /// Peak level of the last played frame (for a level meter).
    pub level: f32,
    /// "Sound off": keep receiving (and metering `level`) but play silence.
    pub silence_output: bool,
    /// Copy of every frame handed to the speaker, for the echo canceller.
    pub tap: Option<std::sync::mpsc::SyncSender<Vec<f32>>>,
}

impl JitterBuffer {
    pub fn new(target_frames: usize) -> Self {
        JitterBuffer {
            decoder: Decoder::new().expect("opus decoder"),
            packets: BTreeMap::new(),
            next: 0,
            playing: false,
            missing_run: 0,
            target: target_frames.max(1),
            stats: JitterStats::default(),
            level: 0.0,
            silence_output: false,
            tap: None,
        }
    }

    pub fn push(&mut self, seq: u32, data: Vec<u8>) {
        if self.playing && seq < self.next {
            self.stats.late += 1;
            return;
        }
        self.packets.insert(seq, data);
        while self.packets.len() > MAX_HELD {
            self.packets.pop_first();
        }
    }

    pub fn buffered(&self) -> usize {
        self.packets.len()
    }

    /// Produce the next 20 ms of audio.
    pub fn pop(&mut self, out: &mut [f32]) -> Frame {
        let kind = self.pop_inner(out);
        if self.silence_output {
            out.fill(0.0);
        }
        if let Some(t) = &self.tap {
            // Never block the audio thread; a dropped reference frame is harmless.
            let _ = t.try_send(out.to_vec());
        }
        kind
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
                self.next = first + 1;
                self.stats.skipped += 1;
            }
        }
        // Skip a gap we'd never fill (stream jumped ahead).
        if let Some((&first, _)) = self.packets.iter().next() {
            if first > self.next + MAX_HELD as u32 {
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
        } else if let Some(p) = self.packets.get(&(self.next + 1)) {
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
