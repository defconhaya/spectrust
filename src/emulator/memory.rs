//! Memory system for Sinclair Spectrum
//!
//! The Spectrum has a 64KB address space:
//! - 0x0000-0x3FFF: ROM (16KB)
//! - 0x4000-0x7FFF: RAM (16KB, always accessible)
//! - 0x8000-0xBFFF: RAM (16KB, banked on 128K models)
//! - 0xC000-0xFFFF: RAM (16KB, always accessible)

const RAM_SIZE: usize = 64 * 1024; // 64KB total
const ROM_SIZE: usize = 16 * 1024;

/// Memory representation
pub struct Memory {
    pub ram: Vec<u8>,    // Public for video/audio access
    pub rom: Vec<u8>,    // Public for display/debugging
}

impl Memory {
    /// Create a new memory system
    pub fn new() -> Self {
        Self {
            ram: vec![0u8; RAM_SIZE],
            rom: Self::default_rom(),
        }
    }

    /// Load default 48K ROM (Sinclair 48K ROM image)
    fn default_rom() -> Vec<u8> {
        // Placeholder - ROM should be loaded from file
        // This is the standard Spectrum 48K ROM
        vec![0u8; ROM_SIZE]
    }

    /// Read from memory at the given address
    pub fn read(&self, addr: u16) -> u8 {
        let addr = addr as usize;
        
        // ROM area (0x0000-0x3FFF)
        if addr < 0x4000 {
            return self.rom[addr];
        }
        
        // RAM area
        self.ram[addr]
    }

    /// Read a 16-bit word (little endian)
    pub fn read_word(&self, addr: u16) -> u16 {
        let lo = self.read(addr) as u16;
        let hi = self.read(addr.wrapping_add(1)) as u16;
        (hi << 8) | lo
    }

    /// Write to memory at the given address
    pub fn write(&mut self, addr: u16, value: u8) {
        let addr = addr as usize;
        
        // ROM area (0x0000-0x3FFF) is read-only on 48K Spectrum
        if addr < 0x4000 {
            // Ignore writes to ROM
            return;
        }
        

        
        // RAM area (0x4000-0xFFFF)
        self.ram[addr] = value;
    }

    /// Load a ROM file into memory
    pub fn set_rom(&mut self, rom_data: Vec<u8>) {
        let len = rom_data.len().min(ROM_SIZE);
        self.rom[..len].copy_from_slice(&rom_data[..len]);
    }

    /// Load a RAM image
    pub fn load_ram(&mut self, ram_data: Vec<u8>) {
        let len = ram_data.len().min(RAM_SIZE);
        self.ram[..len].copy_from_slice(&ram_data[..len]);
    }

    /// Reset memory to initial state
    pub fn reset(&mut self) {
        self.ram.fill(0);
        // ROM stays loaded
    }

    /// Get screen memory (0x4000-0x57FF for pixel bitmap)
    pub fn screen_data(&self) -> &[u8] {
        &self.ram[0x4000..0x5800]
    }

    /// Get attribute memory (0x5800-0x5AFF)
    pub fn attribute_data(&self) -> &[u8] {
        &self.ram[0x5800..0x5B00]
    }
}