//! The memory monitor: find the memory cells that hold lives or energy, then
//! poke or freeze them.
//!
//! `search` and `pokes` hold the logic. `ui` draws the monitor window and handles
//! its mouse and keys. None of them uses SDL: the front end passes in events
//! and shows the pixels.

pub mod pokes;
pub mod search;
pub mod ui;

pub use ui::{Input, Key, Monitor, WIN_H, WIN_W};
