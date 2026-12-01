//! Desktop window for Sending.
//!
//! The call itself is the same engine and the same protocol 2 wire format as
//! the terminal app. This crate only draws the window and drives that engine.
//! egui/eframe is the UI: one Rust toolkit that builds on macOS, Windows, and
//! Linux, and that uses the screen's own scale so type stays sharp on Retina
//! and other high-density displays.

mod app;
mod character;
mod flow;
mod hotkey;
mod look;
mod quest;
mod png;
mod session;
mod sigil;
pub mod state;
mod theme;

pub use app::run;
