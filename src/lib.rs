//! Spectrust: a Sinclair ZX Spectrum 48K emulator
//!
//! This library provides a Spectrum emulator core with SDL3 video, audio and input.

pub mod emulator;
pub mod bus;
pub mod snapshot;
pub mod tape;
pub mod hud;
pub mod frame_art;
pub mod monitor;
pub mod disasm;
pub mod control;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod pixel_font;

pub use emulator::{Cpu, Memory, Video, Audio, Emulator};
pub use emulator::{SAMPLES_PER_FRAME, SAMPLE_RATE};
pub use bus::{Bus, BusEvent};