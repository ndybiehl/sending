//! Opus at 48 kHz mono, 20 ms frames, constant bitrate.
//!
//! Constant bitrate matters for privacy: with variable bitrate the *size* of
//! each encrypted packet tracks what is being said closely enough that
//! researchers have recovered phrases from VBR-encrypted VoIP. CBR packets are
//! all the same size.

pub const SAMPLE_RATE: u32 = 48_000;
/// Samples per 20 ms frame.
pub const FRAME: usize = 960;
pub const DEFAULT_BITRATE: i32 = 32_000;
const MAX_OPUS: usize = 1275;

pub struct Encoder {
    inner: opus::Encoder,
}

impl Encoder {
    pub fn new(bitrate: i32) -> Result<Self, opus::Error> {
        let mut e = opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip)?;
        e.set_bitrate(opus::Bitrate::Bits(bitrate))?;
        e.set_vbr(false)?;
        e.set_inband_fec(true)?;
        e.set_packet_loss_perc(10)?;
        Ok(Encoder { inner: e })
    }

    /// Encode exactly one frame of `FRAME` samples in [-1, 1].
    pub fn encode(&mut self, pcm: &[f32]) -> Result<Vec<u8>, opus::Error> {
        assert_eq!(pcm.len(), FRAME);
        let mut out = vec![0u8; MAX_OPUS];
        let n = self.inner.encode_float(pcm, &mut out)?;
        out.truncate(n);
        Ok(out)
    }
}

pub struct Decoder {
    inner: opus::Decoder,
}

impl Decoder {
    pub fn new() -> Result<Self, opus::Error> {
        Ok(Decoder {
            inner: opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono)?,
        })
    }

    /// Decode a packet into `out` (FRAME samples). False if it isn't one
    /// whole 20 ms frame (a shorter Opus frame would leave stale samples in
    /// the rest of `out`; a longer one doesn't fit).
    pub fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> bool {
        matches!(self.inner.decode_float(packet, out, false), Ok(n) if n == out.len())
    }

    /// Recover a lost frame from the *next* packet's forward-error-correction data.
    pub fn decode_fec(&mut self, next_packet: &[u8], out: &mut [f32]) -> bool {
        matches!(self.inner.decode_float(next_packet, out, true), Ok(n) if n == out.len())
    }

    /// Packet-loss concealment: synthesize a plausible frame.
    pub fn conceal(&mut self, out: &mut [f32]) {
        if self.inner.decode_float(&[], out, false).is_err() {
            out.fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_20ms_frames_decode() {
        // A 10 ms Opus frame decodes to 480 samples; accepting it would leave
        // the other 480 samples of the output buffer stale.
        let mut short =
            opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let mut pkt = vec![0u8; MAX_OPUS];
        let n = short.encode_float(&[0.1f32; FRAME / 2], &mut pkt).unwrap();
        let mut d = Decoder::new().unwrap();
        let mut out = vec![0.0f32; FRAME];
        assert!(!d.decode(&pkt[..n], &mut out));
        let mut e = Encoder::new(DEFAULT_BITRATE).unwrap();
        let whole = e.encode(&[0.1f32; FRAME]).unwrap();
        assert!(d.decode(&whole, &mut out));
        assert!(!d.decode(&[0xff, 0xff, 0xff], &mut out), "garbage");
    }

    #[test]
    fn cbr_packets_are_constant_size() {
        let mut e = Encoder::new(DEFAULT_BITRATE).unwrap();
        let mut sizes = std::collections::BTreeSet::new();
        for i in 0..50 {
            let pcm: Vec<f32> = if i % 2 == 0 {
                vec![0.0; FRAME]
            } else {
                (0..FRAME)
                    .map(|n| (n as f32 * 0.05 * i as f32).sin() * 0.5)
                    .collect()
            };
            sizes.insert(e.encode(&pcm).unwrap().len());
        }
        assert_eq!(sizes.len(), 1, "sizes: {sizes:?}");
    }
}
