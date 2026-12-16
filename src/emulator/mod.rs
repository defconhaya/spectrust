//! Emulator components for Sinclair Spectrum

mod cpu;
mod memory;
mod video;
mod audio;
mod ay;

pub use cpu::{Cpu, Registers};
pub use memory::Memory;
pub use video::{Video, BORDER_SIZE};
pub use audio::Audio;
pub use audio::{SAMPLES_PER_FRAME, SAMPLE_RATE};
pub use ay::Ay;

use crate::bus::System;

/// Main emulator struct combining all components
pub struct Emulator {
    pub cpu: Cpu,
    pub memory: Memory,
    pub video: Video,
    pub audio: Audio,
}

/// System implementation for Emulator that avoids double-borrow
struct EmulatorSystem<'a> {
    memory: &'a mut Memory,
}

impl<'a> System for EmulatorSystem<'a> {
    fn read(&self, addr: u16) -> u8 {
        self.memory.read(addr)
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.memory.write(addr, value);
    }

    fn io_read(&mut self, _port: u16) -> u8 {
        0xFF // No I/O devices in basic emulator
    }

    fn io_write(&mut self, _port: u16, _value: u8) {
        // No I/O devices in basic emulator
    }
}

impl Emulator {
    /// Create a new emulator instance
    pub fn new() -> Self {
        Self {
            cpu: Cpu::new(),
            memory: Memory::new(),
            video: Video::new(),
            audio: Audio::new(),
        }
    }

    /// Run one frame (full emulation step)
    pub fn frame(&mut self) {
        // TODO: Implement frame timing
        // The Z80 and ULA run cooperatively
        // Approximately 69888 T-states per frame at 50Hz
        for _ in 0..69888 {
            let mut sys = EmulatorSystem {
                memory: &mut self.memory,
            };
            self.cpu.step(&mut sys);
        }
    }

    /// Reset the emulator
    pub fn reset(&mut self) {
        self.cpu.reset();
        self.memory.reset();
        self.video.reset();
        self.audio.reset();
    }
}