//! Quest: a short game of D&D run by a Dungeon Master that lives inside the
//! app. Nothing here touches the window or the network; `app/quest.rs`
//! draws it and `session.rs` carries its messages.

pub mod data;
pub mod dm;
pub mod engine;
pub mod flavor;
pub mod kit;
pub mod rng;
pub mod sane;
pub mod table;
pub mod wire;
