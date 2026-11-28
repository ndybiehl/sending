//! The desktop app: audio capture/playback, Opus, noise suppression, the
//! call engine, and on-disk config. Network + crypto live in `sending-proto`.

pub mod audio;
pub mod call;
pub mod codec;
pub mod config;
pub mod dsp;
pub mod jitter;

pub use sending_proto::APP_NAME;
