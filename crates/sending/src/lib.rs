//! The desktop app: audio capture/playback, Opus, noise suppression, the
//! call engine, and on-disk config. Network + crypto live in `sending-proto`.

pub mod audio;
pub mod call;
pub mod codec;
pub mod config;
pub mod creation;
pub mod cue;
pub mod dsp;
pub mod echo;
pub mod gain;
pub mod hero;
pub mod jitter;
pub mod keyfile;
pub mod portmap;
pub mod table;
pub mod transfer;
pub mod tui;

pub use sending_proto::APP_NAME;
