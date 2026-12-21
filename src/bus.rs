//! System bus for Sinclair Spectrum
//!
//! The Spectrum bus connects the Z80 CPU, memory, and I/O devices.
//! Memory-mapped I/O is used extensively.

use crate::emulator::{Cpu, Memory, Video, Audio};
use crate::tape::Tape;
use std::collections::VecDeque;

/// System interface for CPU - combines memory and I/O operations
pub trait System {
    fn read(&self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);
    fn io_read(&mut self, port: u16) -> u8;
    fn io_write(&mut self, port: u16, value: u8);
}

/// I/O ports used by the Spectrum
pub mod ports {
    // Keyboard matrix ports
    pub const KEYBOARD_ROW_BASE: u16 = 0xFEFE;

    // Border color port
    pub const BORDER: u16 = 0x0001;

    // Beeper
    pub const BEEPER: u16 = 0x0010;  // Channel 1
    pub const BEEPER2: u16 = 0x0011; // Channel 2

    // AY-3-8912 PSG (128K models)
    pub const AY_DATA: u16 = 0x00FD;
    pub const AY_ADDRESS: u16 = 0x00FF;
}

/// Entry of the ROM routine LD-BYTES (load or verify a block of bytes)
const LD_BYTES: u16 = 0x0556;
/// Where LD-BYTES returns: it restores the border, checks BREAK and enables interrupts
const SA_LD_RET: u16 = 0x053F;
/// Frames the ROM needs to reach the copyright screen
const BOOT_FRAMES: u64 = 150;

/// Never keep more than this many events nobody has taken
const MAX_EVENTS: usize = 64;

/// Something the user may want to be told about
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusEvent {
    /// The tape started to play in real time
    TapeStarted,
    /// The tape reached its end
    TapeFinished,
    /// A block was loaded at once (fast load): the number of the block, from 1
    BlockLoaded(usize),
}

/// System bus connecting all components
pub struct Bus {
    /// Z80 CPU
    pub cpu: Cpu,
    /// Main memory
    pub memory: Memory,
    /// Video system
    pub video: Video,
    /// Audio system
    pub audio: Audio,
    /// Keyboard state: 8 rows x 5 keys (bit 0 = key pressed)
    keyboard: [u8; 8],
    /// Tape in the tape player, if any
    pub tape: Option<Tape>,
    /// Load standard-speed blocks at once instead of playing them in real time
    pub fast_load: bool,
    /// Play the tape signal through the speaker (the loading sound)
    pub tape_sound: bool,
    /// Number of frames run so far
    frame_no: u64,
    /// Key events to do at a frame number: (frame, row, bit, pressed)
    typing: VecDeque<(u64, usize, u8, bool)>,
    /// Events not yet taken by the front end
    events: VecDeque<BusEvent>,
    /// Addresses where a run stops (set by the MCP server)
    pub breakpoints: Vec<u16>,
    /// The breakpoint that stopped the last run, until it is taken
    pub break_hit: Option<u16>,
    /// Keys the user pressed since recording started, if recording is on
    recording: Option<Vec<KeyEvent>>,
    /// Frame number at which recording started
    recording_start: u64,
    /// Clock time at which recording started
    recording_clock: std::time::Instant,
    /// The same moment as a UTC date and time, for the log header
    recording_utc: String,
    /// The last finished recording
    last_recording: Vec<KeyEvent>,
}

/// A key the user pressed or released. `frame` and `ms` are counted from the start of recording.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEvent {
    pub frame: u64,
    /// Milliseconds of real time (not emulated time)
    pub ms: u64,
    pub key: String,
    pub pressed: bool,
}

impl Bus {
    /// Create a new system bus
    pub fn new() -> Self {
        Self {
            cpu: Cpu::new(),
            memory: Memory::new(),
            video: Video::new(),
            audio: Audio::new(),
            keyboard: [0x00; 8], // All keys released (0 = released, 1 = pressed)
            tape: None,
            fast_load: true,
            tape_sound: true,
            frame_no: 0,
            typing: VecDeque::new(),
            events: VecDeque::new(),
            breakpoints: Vec::new(),
            break_hit: None,
            recording: None,
            recording_start: 0,
            recording_clock: std::time::Instant::now(),
            recording_utc: String::new(),
            last_recording: Vec::new(),
        }
    }

    /// Take the events that happened since the last call
    pub fn take_events(&mut self) -> Vec<BusEvent> {
        self.events.drain(..).collect()
    }

    fn push_event(&mut self, event: BusEvent) {
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    /// Put a tape in the tape player. It starts when the ROM loader runs.
    pub fn insert_tape(&mut self, tape: Tape) {
        self.tape = Some(tape);
    }

    /// Type `LOAD ""` and ENTER on the keyboard, starting after the ROM has booted
    pub fn type_load_command(&mut self) {
        const J: (usize, u8) = (6, 3);
        const SYMBOL_SHIFT: (usize, u8) = (7, 1);
        const P: (usize, u8) = (5, 0);
        const ENTER: (usize, u8) = (6, 0);
        let mut at = self.frame_no + BOOT_FRAMES;
        let mut press = |keys: &[(usize, u8)]| {
            for &(row, bit) in keys {
                self.typing.push_back((at, row, bit, true));
                self.typing.push_back((at + 6, row, bit, false));
            }
            at += 12;
        };
        press(&[J]);
        press(&[SYMBOL_SHIFT, P]);
        press(&[SYMBOL_SHIFT, P]);
        press(&[ENTER]);
        // Keys typed together must be pressed together: sort the events by frame
        let mut events: Vec<_> = self.typing.drain(..).collect();
        events.sort_by_key(|e| e.0);
        self.typing.extend(events);
    }

    /// Frame where the next queued key press can start
    fn typing_cursor(&self) -> u64 {
        self.typing.back().map_or(0, |e| e.0 + 1).max(self.frame_no + 1)
    }

    /// Queue one key press: all `keys` go down together at frame `at` and come up
    /// `hold` frames later. Returns the frame of the release.
    fn queue_press(&mut self, at: u64, keys: &[(usize, u8)], hold: u64) -> u64 {
        let up = at + hold.max(1);
        for &(row, bit) in keys {
            self.typing.push_back((at, row, bit, true));
        }
        for &(row, bit) in keys {
            self.typing.push_back((up, row, bit, false));
        }
        up
    }

    /// Press `keys` together for `hold` frames, after the keys already queued.
    /// Key names are the ones `key_by_name` knows.
    pub fn press_keys(&mut self, names: &[&str], hold: u64) -> Result<(), String> {
        let keys = names
            .iter()
            .map(|n| key_by_name(n).ok_or_else(|| format!("unknown key {:?}", n)))
            .collect::<Result<Vec<_>, _>>()?;
        let at = self.typing_cursor();
        self.queue_press(at, &keys, hold);
        Ok(())
    }

    /// Type text as key presses (not as ASCII: on the Spectrum the key P in keyword
    /// mode gives PRINT). Letters, digits, space, newline (ENTER) and the symbols
    /// that need SYMBOL SHIFT are supported. Returns the number of characters
    /// queued, or an error that names the first unsupported one.
    pub fn type_text(&mut self, text: &str) -> Result<usize, String> {
        let mut presses: Vec<Vec<(usize, u8)>> = Vec::new();
        for c in text.chars() {
            let key = |name: &str| key_by_name(name).expect("key table");
            let keys = match c {
                'a'..='z' | '0'..='9' | ' ' | '\n' => vec![key(&c.to_string())],
                'A'..='Z' => vec![key("CAPS"), key(&c.to_string())],
                _ => {
                    let base = match c {
                        '"' => "P", ';' => "O", ',' => "N", '.' => "M", '=' => "L", '+' => "K",
                        '-' => "J", '*' => "B", '/' => "V", ':' => "Z", '(' => "8", ')' => "9",
                        '<' => "R", '>' => "T", '?' => "C", '$' => "4", '#' => "3", '%' => "5",
                        '&' => "6", '\'' => "7", '_' => "0", '!' => "1", '@' => "2",
                        _ => return Err(format!("cannot type the character {:?}", c)),
                    };
                    vec![key("SYMBOL"), key(base)]
                }
            };
            presses.push(keys);
        }
        let mut at = self.typing_cursor();
        let n = presses.len();
        for keys in presses {
            // The ROM accepts the same key again only after it was up for about 5 frames
            at = self.queue_press(at, &keys, 4) + 6;
        }
        Ok(n)
    }

    /// Reset the system
    pub fn reset(&mut self) {
        self.cpu.reset();
        self.memory.reset();
        self.video.reset();
        self.audio.reset();
        self.keyboard = [0x00; 8];
        self.typing.clear();
        if let Some(tape) = &mut self.tape {
            tape.rewind();
        }
    }

    /// Set a key pressed state directly by matrix coordinates (for testing)
    pub fn set_key_matrix(&mut self, row: usize, bit: u8, pressed: bool) {
        if row < 8 && bit < 5 {
            if pressed {
                self.keyboard[row] |= 1 << bit;
            } else {
                self.keyboard[row] &= !(1 << bit);
            }
        }
    }

    /// Read an I/O port directly (for testing)
    pub fn io_read_port(&mut self, port: u16) -> u8 {
        let mut sys = BusSystem {
            memory: &mut self.memory,
            video: &mut self.video,
            audio: &mut self.audio,
            keyboard: &mut self.keyboard,
            ear_in: self.tape.as_ref().map(|t| t.ear()),
            t_states: self.cpu.t_states,
        };
        sys.io_read(port)
    }

    /// Write an I/O port directly (for testing)
    pub fn io_write_port(&mut self, port: u16, value: u8) {
        let mut sys = BusSystem {
            memory: &mut self.memory,
            video: &mut self.video,
            audio: &mut self.audio,
            keyboard: &mut self.keyboard,
            ear_in: self.tape.as_ref().map(|t| t.ear()),
            t_states: self.cpu.t_states,
        };
        sys.io_write(port, value);
    }

    /// Set a key pressed state (SDL3 Keycode -> Spectrum matrix)
    #[cfg(feature = "video")]
    pub fn key_down(&mut self, keycode: sdl3::keyboard::Keycode) {
        if let Some((row, bit)) = Self::keycode_to_matrix(keycode) {
            self.user_key(row, bit, true);
        }
    }

    /// Clear a key pressed state (SDL3 Keycode -> Spectrum matrix)
    #[cfg(feature = "video")]
    pub fn key_up(&mut self, keycode: sdl3::keyboard::Keycode) {
        if let Some((row, bit)) = Self::keycode_to_matrix(keycode) {
            self.user_key(row, bit, false);
        }
    }

    /// A key pressed or released by the person at the keyboard. It is recorded when
    /// recording is on; keys typed by the MCP server never come through here.
    pub fn user_key(&mut self, row: usize, bit: u8, pressed: bool) {
        if row >= 8 || bit >= 5 {
            return;
        }
        let was_down = self.keyboard[row] & (1 << bit) != 0;
        if pressed {
            self.keyboard[row] |= 1 << bit;
        } else {
            self.keyboard[row] &= !(1 << bit);
        }
        // Key repeat sends more key-down events: log only a change
        if let (Some(rec), true) = (&mut self.recording, was_down != pressed) {
            if let Some(key) = key_name(row, bit) {
                rec.push(KeyEvent {
                    frame: self.frame_no.saturating_sub(self.recording_start),
                    ms: self.recording_clock.elapsed().as_millis() as u64,
                    key,
                    pressed,
                });
            }
        }
    }

    /// Start recording the keys the user presses. Frames are counted from now.
    pub fn start_recording(&mut self) {
        self.recording = Some(Vec::new());
        self.recording_start = self.frame_no;
        self.recording_clock = std::time::Instant::now();
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.recording_utc = utc_iso(unix);
    }

    /// UTC date and time at which the current or last recording started, like `2026-12-21T10:15:30Z`
    pub fn recording_started(&self) -> &str {
        &self.recording_utc
    }

    /// Stop recording and keep what was recorded for `key_log`. Returns the number of events.
    pub fn stop_recording(&mut self) -> usize {
        if let Some(events) = self.recording.take() {
            self.last_recording = events;
        }
        self.last_recording.len()
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The keys recorded so far, or in the last finished recording, as text:
    /// one line `<frame> <ms> <KEY> down|up` per event. The frame and the milliseconds
    /// of real time are counted from the start of recording.
    pub fn key_log(&self) -> String {
        let events = self.recording.as_ref().unwrap_or(&self.last_recording);
        let mut text = String::new();
        for e in events {
            text.push_str(&format!("{} {} {} {}\n", e.frame, e.ms, e.key, if e.pressed { "down" } else { "up" }));
        }
        text
    }

    /// Map SDL3 Keycode to Spectrum keyboard matrix (row, bit)
    /// Row 0 (0xFEFE): CAPS SHIFT, Z, X, C, V
    /// Row 1 (0xFDFE): A, S, D, F, G
    /// Row 2 (0xFBFE): Q, W, E, R, T
    /// Row 3 (0xF7FE): 1, 2, 3, 4, 5
    /// Row 4 (0xEFFE): 0, 9, 8, 7, 6
    /// Row 5 (0xDFFE): P, O, I, U, Y
    /// Row 6 (0xBFFE): ENTER, L, K, J, H
    /// Row 7 (0x7FFE): SPACE, SYM SHIFT, M, N, B
    #[cfg(feature = "video")]
    fn keycode_to_matrix(keycode: sdl3::keyboard::Keycode) -> Option<(usize, u8)> {
        use sdl3::keyboard::Keycode;
        Some(match keycode {
            // Row 0: CAPS SHIFT, Z, X, C, V
            Keycode::LShift | Keycode::RShift => (0, 0),  // CAPS SHIFT (both shifts)
            Keycode::Z => (0, 1),
            Keycode::X => (0, 2),
            Keycode::C => (0, 3),
            Keycode::V => (0, 4),
            
            // Row 1: A, S, D, F, G
            Keycode::A => (1, 0),
            Keycode::S => (1, 1),
            Keycode::D => (1, 2),
            Keycode::F => (1, 3),
            Keycode::G => (1, 4),
            
            // Row 2: Q, W, E, R, T
            Keycode::Q => (2, 0),
            Keycode::W => (2, 1),
            Keycode::E => (2, 2),
            Keycode::R => (2, 3),
            Keycode::T => (2, 4),
            
            // Row 3: 1, 2, 3, 4, 5
            Keycode::_1 => (3, 0),
            Keycode::_2 => (3, 1),
            Keycode::_3 => (3, 2),
            Keycode::_4 => (3, 3),
            Keycode::_5 => (3, 4),
            
            // Row 4: 0, 9, 8, 7, 6
            Keycode::_0 => (4, 0),
            Keycode::_9 => (4, 1),
            Keycode::_8 => (4, 2),
            Keycode::_7 => (4, 3),
            Keycode::_6 => (4, 4),
            
            // Row 5: P, O, I, U, Y
            Keycode::P => (5, 0),
            Keycode::O => (5, 1),
            Keycode::I => (5, 2),
            Keycode::U => (5, 3),
            Keycode::Y => (5, 4),
            
            // Row 6: ENTER, L, K, J, H
            Keycode::Return => (6, 0),
            Keycode::L => (6, 1),
            Keycode::K => (6, 2),
            Keycode::J => (6, 3),
            Keycode::H => (6, 4),
            
            // Row 7: SPACE, SYM SHIFT, M, N, B
            Keycode::Space => (7, 0),
            Keycode::LAlt | Keycode::RAlt => (7, 1),  // SYM SHIFT (Alt keys)
            Keycode::M => (7, 2),
            Keycode::N => (7, 3),
            Keycode::B => (7, 4),
            
            _ => return None,
        })
    }

    /// Set a key pressed state (row, bit) - for testing without SDL3
    #[cfg(not(feature = "video"))]
    pub fn set_key(&mut self, row: usize, bit: u8, pressed: bool) {
        if row < 8 && bit < 5 {
            if pressed {
                self.keyboard[row] |= 1 << bit;
            } else {
                self.keyboard[row] &= !(1 << bit);
            }
        }
    }
}

/// System implementation that borrows Bus components separately
/// This avoids the double-mutable-borrow issue when calling cpu.step()
struct BusSystem<'a> {
    memory: &'a mut Memory,
    video: &'a mut Video,
    audio: &'a mut Audio,
    keyboard: &'a mut [u8; 8],
    /// Level of the tape signal on the EAR input (None when there is no tape)
    ear_in: Option<bool>,
    /// T-state at the start of the current instruction (timestamps audio writes)
    t_states: u32,
}

impl<'a> System for BusSystem<'a> {
    fn read(&self, addr: u16) -> u8 {
        self.memory.read(addr)
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.memory.write(addr, value);
    }

    fn io_read(&mut self, port: u16) -> u8 {
        // The ULA answers every port with bit 0 = 0 (normally 0xFE).
        // The high byte selects keyboard rows (a 0 bit selects a row).
        // When several rows are selected, their keys are ANDed together.
        if port & 0x01 == 0 {
            let high_byte = (port >> 8) as u8;
            let mut value = 0xFF;
            for row in 0..8u8 {
                if high_byte & (1 << row) == 0 {
                    value &= self.keyboard_read(row);
                }
            }
            // Bit 6 is the EAR input. Without a tape it stays 1.
            if let Some(ear) = self.ear_in {
                value = (value & !0x40) | if ear { 0x40 } else { 0 };
            }
            return value;
        }

        // AY-3-8912: register read on 0xFFFD (A15=1, A14=1, A1=0, A0=1)
        if port & 0xC003 == 0xC001 {
            return self.audio.ay_read();
        }

        // Unmapped ports: floating bus, approximated as 0xFF
        0xFF
    }

    fn io_write(&mut self, port: u16, value: u8) {
        // ULA port (any even port): bits 0-2 = border colour, bit 4 = speaker (EAR)
        if port & 0x01 == 0 {
            self.video.set_border(self.t_states, value & 0x07);
            self.audio.set_ear(self.t_states, (value & 0x10) != 0);
        }

        // AY-3-8912 (128K style decoding): 0xFFFD selects a register, 0xBFFD writes it
        match port & 0xC003 {
            0xC001 => self.audio.ay_select(value),
            0x8001 => self.audio.ay_write(self.t_states, value),
            _ => {}
        }
    }
}

impl<'a> BusSystem<'a> {
    /// Read keyboard row (returns byte where each bit represents a key)
    /// Active low: 0 = key pressed, 1 = key released
    /// Bits 5-7 are always 1 (not connected)
    fn keyboard_read(&self, row: u8) -> u8 {
        if row < 8 {
            // keyboard stores 1=pressed, 0=released; hardware returns 0=pressed, 1=released
            (!self.keyboard[row as usize] & 0x1F) | 0xE0
        } else {
            0xFF
        }
    }
}

impl Bus {
    /// Execute one CPU instruction
    pub fn step(&mut self) {
        let ear_before = self.tape.as_ref().map(|t| t.ear());
        if self.tape.is_some() && self.cpu.regs.pc == LD_BYTES {
            let was_playing = self.tape.as_ref().is_some_and(|t| t.is_playing());
            self.on_loader_entry();
            if !was_playing && self.tape.as_ref().is_some_and(|t| t.is_playing()) {
                self.push_event(BusEvent::TapeStarted);
            }
        }
        let was_playing = self.tape.as_ref().is_some_and(|t| t.is_playing());
        let before = self.cpu.t_states;
        let mut sys = BusSystem {
            memory: &mut self.memory,
            video: &mut self.video,
            audio: &mut self.audio,
            keyboard: &mut self.keyboard,
            ear_in: self.tape.as_ref().map(|t| t.ear()),
            t_states: self.cpu.t_states,
        };
        self.cpu.step(&mut sys);
        if let Some(tape) = &mut self.tape {
            tape.run(self.cpu.t_states.wrapping_sub(before));
            if self.tape_sound && ear_before != Some(tape.ear()) {
                self.audio.set_tape_ear(self.cpu.t_states, tape.ear());
            }
            if was_playing && !tape.is_playing() && tape.is_finished() {
                self.push_event(BusEvent::TapeFinished);
            }
        }
    }

    /// The CPU is at the start of the ROM routine LD-BYTES: start the tape,
    /// or load the next block at once
    fn on_loader_entry(&mut self) {
        // Make sure this is the 48K ROM
        if self.memory.read(LD_BYTES) != 0x14 || self.memory.read(SA_LD_RET) != 0xF5 {
            return;
        }
        let Some(tape) = self.tape.as_mut() else { return };
        if self.fast_load {
            if let Some(block) = tape.take_standard_block() {
                let number = tape.blocks_started();
                self.load_block(&block);
                self.push_event(BusEvent::BlockLoaded(number));
                return;
            }
        }
        tape.start();
    }

    /// Do what LD-BYTES does for one block, then return to its exit routine.
    /// A = flag byte, carry = load (not verify), DE = length, IX = address.
    fn load_block(&mut self, block: &[u8]) {
        let regs = &mut self.cpu.regs;
        let flag = regs.a();
        let is_load = regs.f() & 1 != 0;
        let len = regs.de as usize;
        let mut addr = regs.ix;
        let mut left = len;

        let mut ok = !block.is_empty() && block[0] == flag;
        if ok {
            let available = block.len().saturating_sub(2).min(len);
            for &byte in &block[1..1 + available] {
                if is_load {
                    self.memory.write(addr, byte);
                } else if self.memory.read(addr) != byte {
                    ok = false;
                    break;
                }
                addr = addr.wrapping_add(1);
                left -= 1;
            }
            // The block must hold all the bytes and a checksum that makes the XOR zero
            ok = ok && block.len() >= len + 2 && block[..len + 2].iter().fold(0, |a, b| a ^ b) == 0;
        }

        let regs = &mut self.cpu.regs;
        regs.ix = addr;
        regs.de = left as u16;
        let f = regs.f();
        regs.set_f(if ok { f | 1 } else { f & !1 });
        regs.pc = SA_LD_RET;
    }

    /// True, and noted in `break_hit`, when the CPU is at a breakpoint
    fn at_breakpoint(&mut self) -> bool {
        if self.breakpoints.is_empty() {
            return false;
        }
        let pc = self.cpu.regs.pc;
        if self.breakpoints.contains(&pc) {
            self.break_hit = Some(pc);
            return true;
        }
        false
    }

    /// Run up to `n` instructions. Stops early at a breakpoint.
    /// Returns the number of instructions run.
    pub fn run_instructions(&mut self, n: u64) -> u64 {
        for done in 0..n {
            self.step();
            if self.at_breakpoint() {
                return done + 1;
            }
        }
        n
    }

    /// Run one frame (69888 T-states, 50 Hz PAL) and render its audio and video
    pub fn frame(&mut self) {
        // Key events typed by the program
        while let Some(&(at, row, bit, pressed)) = self.typing.front() {
            if at > self.frame_no {
                break;
            }
            self.set_key_matrix(row, bit, pressed);
            self.typing.pop_front();
        }
        // The ULA raises INT at the start of the frame. The pulse is short: if the CPU
        // does not accept it (IFF1 = 0), it is missed.
        self.cpu.request_interrupt();

        let t_start = self.cpu.t_states;
        while self.cpu.t_states.wrapping_sub(t_start) < 69888 {
            self.step();
            if self.at_breakpoint() {
                break;
            }
        }
        self.cpu.clear_interrupt();
        self.audio.end_frame(t_start, self.cpu.t_states);
        self.video.end_frame_border(t_start);
        self.video.update(&self.memory);
        self.frame_no += 1;
    }
}


/// Seconds since 1970-01-01 as a UTC date and time, like `2026-12-21T10:15:30Z`
fn utc_iso(unix: u64) -> String {
    let (days, secs) = ((unix / 86_400) as i64, unix % 86_400);
    // Civil date from a day count (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, secs / 3600, secs % 3600 / 60, secs % 60
    )
}

/// Letters and digits of the keyboard matrix, one string per row, one char per bit
const KEY_ROWS: [&str; 8] = ["#ZXCV", "ASDFG", "QWERT", "12345", "09876", "POIUY", "#LKJH", "##MNB"];

/// Name of the key at a keyboard matrix position: the inverse of `key_by_name`
pub fn key_name(row: usize, bit: u8) -> Option<String> {
    match (row, bit) {
        (0, 0) => return Some("CAPS".into()),
        (7, 1) => return Some("SYMBOL".into()),
        (6, 0) => return Some("ENTER".into()),
        (7, 0) => return Some("SPACE".into()),
        _ => {}
    }
    let c = KEY_ROWS.get(row)?.chars().nth(bit as usize)?;
    (c != '#').then(|| c.to_string())
}

/// Spectrum keyboard matrix position (row, bit) of a key name: a letter, a digit,
/// `ENTER` (or `\n`), `SPACE` (or ` `), `CAPS` or `SYMBOL`. Names are not case sensitive.
pub fn key_by_name(name: &str) -> Option<(usize, u8)> {
    let upper = name.to_ascii_uppercase();
    match upper.as_str() {
        "CAPS" | "CAPSSHIFT" | "SHIFT" => return Some((0, 0)),
        "SYMBOL" | "SYMBOLSHIFT" | "SYM" => return Some((7, 1)),
        "ENTER" | "RETURN" | "\n" => return Some((6, 0)),
        "SPACE" | " " => return Some((7, 0)),
        _ => {}
    }
    let mut chars = upper.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    KEY_ROWS.iter().enumerate().find_map(|(row, keys)| {
        keys.chars().position(|k| k == c && k != '#').map(|bit| (row, bit as u8))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulator::SAMPLES_PER_FRAME;


    #[test]
    fn key_name_is_the_inverse_of_key_by_name() {
        for row in 0..8 {
            for bit in 0..5u8 {
                if let Some(name) = key_name(row, bit) {
                    assert_eq!(key_by_name(&name), Some((row, bit)), "key {}", name);
                }
            }
        }
        assert_eq!(key_name(7, 0).as_deref(), Some("SPACE"));
        assert_eq!(key_name(0, 1).as_deref(), Some("Z"));
        assert_eq!(key_name(0, 2).as_deref(), Some("X"));
        assert_eq!(key_name(8, 0), None);
    }

    #[test]
    fn user_keys_are_recorded_only_while_recording() {
        let mut bus = Bus::new();
        let (z, space) = (key_by_name("Z").unwrap(), key_by_name("SPACE").unwrap());
        // Not recording: the key works but nothing is logged
        bus.user_key(z.0, z.1, true);
        bus.user_key(z.0, z.1, false);
        assert_eq!(bus.key_log(), "");

        bus.start_recording();
        assert!(bus.is_recording());
        bus.frame();
        bus.frame();
        bus.user_key(z.0, z.1, true);
        bus.user_key(z.0, z.1, true); // key repeat: not logged again
        for _ in 0..3 {
            bus.frame();
        }
        bus.user_key(space.0, space.1, true);
        bus.user_key(z.0, z.1, false);
        bus.user_key(space.0, space.1, false);
        assert_eq!(bus.stop_recording(), 4);
        assert!(!bus.is_recording());
        // Lines are `<frame> <ms> <KEY> <down|up>`: the real-time column is not exact
        let log = bus.key_log();
        let rows: Vec<Vec<&str>> = log.lines().map(|l| l.split(' ').collect()).collect();
        let simple: Vec<(&str, &str, &str)> = rows.iter().map(|r| (r[0], r[2], r[3])).collect();
        assert_eq!(simple, [("2", "Z", "down"), ("5", "SPACE", "down"), ("5", "Z", "up"), ("5", "SPACE", "up")]);
        let ms: Vec<u64> = rows.iter().map(|r| r[1].parse().unwrap()).collect();
        assert!(ms.windows(2).all(|w| w[0] <= w[1]), "time goes forward: {:?}", ms);

        // Keys after the end of recording are not added, and a new recording starts empty
        bus.user_key(z.0, z.1, true);
        assert_eq!(bus.key_log().lines().count(), 4);
        bus.start_recording();
        assert_eq!(bus.key_log(), "");
    }

    #[test]
    fn utc_dates() {
        assert_eq!(utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_iso(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(utc_iso(951_782_400), "2000-02-29T00:00:00Z"); // a leap day
        let mut bus = Bus::new();
        bus.start_recording();
        let started = bus.recording_started();
        assert!(started.starts_with("20") && started.ends_with('Z') && started.len() == 20, "{}", started);
    }

    #[test]
    fn typed_keys_are_not_recorded() {
        let mut bus = Bus::new();
        bus.start_recording();
        bus.press_keys(&["A"], 3).unwrap();
        for _ in 0..10 {
            bus.frame();
        }
        assert_eq!(bus.key_log(), "");
    }

    #[test]
    fn key_names() {
        assert_eq!(key_by_name("j"), Some((6, 3)));
        assert_eq!(key_by_name("P"), Some((5, 0)));
        assert_eq!(key_by_name("enter"), Some((6, 0)));
        assert_eq!(key_by_name("symbol"), Some((7, 1)));
        assert_eq!(key_by_name("0"), Some((4, 0)));
        assert_eq!(key_by_name("#"), None);
        assert_eq!(key_by_name("ab"), None);
    }

    #[test]
    fn type_text_queues_presses_and_rejects_bad_characters() {
        let mut bus = Bus::new();
        assert_eq!(bus.type_text("A\n"), Ok(2));
        // CAPS + A down together, then up, then ENTER down and up
        assert_eq!(bus.typing.len(), 6);
        assert!(bus.type_text("é").is_err());
        assert!(bus.press_keys(&["nope"], 2).is_err());
        // Keys go down during the frames that follow
        for _ in 0..3 {
            bus.frame();
        }
        assert_eq!(bus.keyboard[0] & 1, 1);
        assert_eq!(bus.keyboard[1] & 1, 1);
    }


    #[test]
    fn type_text_leaves_repeated_keys_up_long_enough_for_the_rom() {
        let mut bus = Bus::new();
        bus.type_text("ll").unwrap();
        let l = key_by_name("l").unwrap();
        let events: Vec<_> = bus.typing.iter().filter(|e| (e.1, e.2) == l).collect();
        // down, up, down, up
        assert_eq!(events.len(), 4);
        assert!(events[2].0 - events[1].0 >= 6, "key was up for {} frames", events[2].0 - events[1].0);
    }
    #[test]
    fn breakpoint_stops_the_run() {
        let mut bus = Bus::new();
        // ROM is zeros (NOP): PC walks 0, 1, 2, ...
        bus.breakpoints.push(5);
        let done = bus.run_instructions(100);
        assert_eq!(done, 5);
        assert_eq!(bus.break_hit, Some(5));
        assert_eq!(bus.cpu.regs.pc, 5);
    }
    #[test]
    fn ay_ports_select_write_and_read_back() {
        let mut bus = Bus::new();
        bus.io_write_port(0xFFFD, 1); // select register 1
        bus.io_write_port(0xBFFD, 0xFF); // write it
        assert_eq!(bus.io_read_port(0xFFFD), 0x0F); // only 4 bits are stored
        bus.io_write_port(0xFFFD, 9);
        bus.io_write_port(0xBFFD, 0x12);
        assert_eq!(bus.io_read_port(0xFFFD), 0x12);
    }

    #[test]
    fn ula_port_does_not_touch_the_ay() {
        let mut bus = Bus::new();
        bus.io_write_port(0xFFFD, 2);
        bus.io_write_port(0xBFFD, 0x55);
        bus.io_write_port(0x00FE, 0x07); // border + speaker, even port
        assert_eq!(bus.video.border, 7);
        assert_eq!(bus.io_read_port(0xFFFD), 0x55);
    }

    #[test]
    fn z80_program_plays_an_ay_tone() {
        // Program at 0x8000: set up channel A with tone on, then loop forever
        let code: &[u8] = &[
            0x01, 0xFD, 0xFF, 0x3E, 0x07, 0xED, 0x79, // select R7
            0x01, 0xFD, 0xBF, 0x3E, 0x3E, 0xED, 0x79, // R7 = tone A only
            0x01, 0xFD, 0xFF, 0x3E, 0x00, 0xED, 0x79, // select R0
            0x01, 0xFD, 0xBF, 0x3E, 0x32, 0xED, 0x79, // R0 = 50
            0x01, 0xFD, 0xFF, 0x3E, 0x08, 0xED, 0x79, // select R8
            0x01, 0xFD, 0xBF, 0x3E, 0x0F, 0xED, 0x79, // R8 = 15
            0x18, 0xFE, // JR $
        ];
        let mut bus = Bus::new();
        for (i, b) in code.iter().enumerate() {
            bus.memory.write(0x8000 + i as u16, *b);
        }
        bus.cpu.regs.pc = 0x8000;
        bus.frame();
        let samples = bus.audio.take_samples();
        assert_eq!(samples.len(), crate::emulator::SAMPLES_PER_FRAME);
        let peak = samples.iter().map(|&s| (s as i32).abs()).max().unwrap();
        assert!(peak > 2000, "peak = {}", peak);
    }

    #[test]
    fn z80_program_toggles_the_beeper() {
        // LD A,0x10 / OUT (0xFE),A / XOR A / OUT (0xFE),A / JR back  - a fast square wave
        let code: &[u8] = &[0x3E, 0x10, 0xD3, 0xFE, 0xAF, 0xD3, 0xFE, 0x18, 0xF6, 0x00];
        let mut bus = Bus::new();
        for (i, b) in code.iter().enumerate() {
            bus.memory.write(0x8000 + i as u16, *b);
        }
        bus.cpu.regs.pc = 0x8000;
        bus.frame();
        let samples = bus.audio.take_samples();
        let peak = samples.iter().map(|&s| (s as i32).abs()).max().unwrap();
        assert!(peak > 500, "peak = {}", peak);
    }

    // ---- tape

    /// A ROM image with only the two bytes that identify the 48K loader
    fn fake_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x4000];
        rom[0x0556] = 0x14; // INC D
        rom[0x053F] = 0xF5; // PUSH AF
        rom
    }

    fn tap_bytes(blocks: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for b in blocks {
            out.extend_from_slice(&(b.len() as u16).to_le_bytes());
            out.extend_from_slice(b);
        }
        out
    }

    /// A block as the tape holds it: flag, data and the XOR checksum
    fn block(flag: u8, data: &[u8]) -> Vec<u8> {
        let mut v = vec![flag];
        v.extend_from_slice(data);
        let sum = v.iter().fold(0, |a, b| a ^ b);
        v.push(sum);
        v
    }

    /// A bus with the fake ROM, the tape and the CPU at LD-BYTES
    fn loader_bus(tape_blocks: &[&[u8]], flag: u8, carry: bool, len: u16, addr: u16) -> Bus {
        let mut bus = Bus::new();
        bus.memory.set_rom(fake_rom());
        let tape = Tape::parse(&tap_bytes(tape_blocks), "t.tap").unwrap();
        bus.insert_tape(tape);
        bus.cpu.regs.pc = 0x0556;
        bus.cpu.regs.set_a(flag);
        bus.cpu.regs.set_f(if carry { 1 } else { 0 });
        bus.cpu.regs.de = len;
        bus.cpu.regs.ix = addr;
        bus
    }

    #[test]
    fn fast_load_copies_a_block_and_returns_through_the_rom_exit() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 3, 0x8000);
        bus.step();
        // the step goes to 0x053F and runs its first instruction (PUSH AF)
        assert_eq!(bus.cpu.regs.pc, 0x0540);
        assert_eq!(bus.cpu.regs.f() & 1, 1, "carry = success");
        assert_eq!(bus.cpu.regs.ix, 0x8003);
        assert_eq!(bus.cpu.regs.de, 0);
        assert_eq!(bus.memory.read(0x8000), 1);
        assert_eq!(bus.memory.read(0x8002), 3);
    }

    #[test]
    fn fast_load_fails_when_the_flag_byte_is_wrong() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0x00, true, 3, 0x8000);
        bus.step();
        assert_eq!(bus.cpu.regs.f() & 1, 0);
        assert_eq!(bus.memory.read(0x8000), 0, "nothing is written");
        // the block is used up, as the ROM does
        assert!(bus.tape.as_ref().unwrap().is_finished());
    }

    #[test]
    fn fast_load_fails_on_a_bad_checksum_or_a_short_block() {
        let mut b = block(0xFF, &[1, 2, 3]);
        *b.last_mut().unwrap() ^= 0x55;
        let mut bus = loader_bus(&[&b], 0xFF, true, 3, 0x8000);
        bus.step();
        assert_eq!(bus.cpu.regs.f() & 1, 0);

        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 5, 0x8000); // asks for 5 bytes
        bus.step();
        assert_eq!(bus.cpu.regs.f() & 1, 0);
        assert_eq!(bus.cpu.regs.de, 2, "two bytes are missing");
    }

    #[test]
    fn fast_load_verifies_without_writing() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, false, 3, 0x8000);
        for (i, v) in [1u8, 2, 3].iter().enumerate() {
            bus.memory.write(0x8000 + i as u16, *v);
        }
        bus.step();
        assert_eq!(bus.cpu.regs.f() & 1, 1, "same bytes: success");

        let mut bus = loader_bus(&[&b], 0xFF, false, 3, 0x8000);
        bus.memory.write(0x8001, 9); // differs
        bus.step();
        assert_eq!(bus.cpu.regs.f() & 1, 0);
        assert_eq!(bus.memory.read(0x8001), 9, "verify does not write");
    }

    #[test]
    fn without_fast_load_the_tape_starts_to_play() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 3, 0x8000);
        bus.fast_load = false;
        bus.step();
        assert_eq!(bus.cpu.regs.pc, 0x0557, "INC D ran: the routine is not skipped");
        assert!(bus.tape.as_ref().unwrap().is_playing());
    }

    #[test]
    fn fast_load_reports_the_block_number() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b, &b], 0xFF, true, 3, 0x8000);
        bus.step();
        assert_eq!(bus.take_events(), vec![BusEvent::BlockLoaded(1)]);
        assert!(bus.take_events().is_empty(), "events are taken once");
        bus.cpu.regs.pc = 0x0556;
        bus.step();
        assert_eq!(bus.take_events(), vec![BusEvent::BlockLoaded(2)]);
    }

    #[test]
    fn real_time_loading_reports_the_start_and_the_end_of_the_tape() {
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 3, 0x8000);
        bus.fast_load = false;
        bus.step();
        assert_eq!(bus.take_events(), vec![BusEvent::TapeStarted]);
        let mut events = Vec::new();
        for _ in 0..1000 {
            bus.frame();
            events.extend(bus.take_events());
            if !bus.tape.as_ref().unwrap().is_playing() {
                break;
            }
        }
        assert_eq!(events, vec![BusEvent::TapeFinished]);
    }

    #[test]
    fn untaken_events_are_capped() {
        let b = block(0xFF, &[1]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 1, 0x8000);
        for _ in 0..MAX_EVENTS + 10 {
            bus.push_event(BusEvent::TapeStarted);
        }
        assert_eq!(bus.take_events().len(), MAX_EVENTS);
    }

    #[test]
    fn a_ram_loader_is_left_alone() {
        // other ROM: the byte at 0x0556 is not INC D
        let b = block(0xFF, &[1, 2, 3]);
        let mut bus = loader_bus(&[&b], 0xFF, true, 3, 0x8000);
        bus.memory.set_rom(vec![0u8; 0x4000]);
        bus.step();
        assert_eq!(bus.cpu.regs.pc, 0x0557);
        assert!(!bus.tape.as_ref().unwrap().is_playing());
    }

    #[test]
    fn the_ear_input_is_bit_6_of_the_ula_port() {
        let mut bus = Bus::new();
        assert_eq!(bus.io_read_port(0x7FFE) & 0x40, 0x40, "no tape: bit 6 stays 1");
        // one pulse block: level goes high at once
        let mut body = b"ZXTape!\x1A\x01\x14".to_vec();
        body.extend_from_slice(&[0x12, 0xE8, 0x03, 2, 0]);
        bus.insert_tape(Tape::parse(&body, "t.tzx").unwrap());
        assert_eq!(bus.io_read_port(0x7FFE) & 0x40, 0, "tape stopped, level low");
        bus.tape.as_mut().unwrap().start();
        bus.tape.as_mut().unwrap().run(0);
        assert_eq!(bus.io_read_port(0x7FFE) & 0x40, 0x40);
        bus.tape.as_mut().unwrap().run(1000);
        assert_eq!(bus.io_read_port(0x7FFE) & 0x40, 0);
        // keys still read on bits 0-4
        assert_eq!(bus.io_read_port(0x7FFE) & 0x1F, 0x1F);
    }

    #[test]
    fn the_tape_runs_with_the_cpu_clock() {
        let mut bus = Bus::new();
        let mut body = b"ZXTape!\x1A\x01\x14".to_vec();
        body.extend_from_slice(&[0x12, 0x10, 0x27, 4, 0]); // 4 pulses of 10000 T-states
        bus.insert_tape(Tape::parse(&body, "t.tzx").unwrap());
        bus.tape.as_mut().unwrap().start();
        bus.memory.write(0x8000, 0x18); // JR $
        bus.memory.write(0x8001, 0xFE);
        bus.cpu.regs.pc = 0x8000;
        while bus.cpu.t_states < 25_000 {
            bus.step();
        }
        // after 25000 T-states two edges have passed (at 0 and 10000), a third at 20000
        assert!(bus.tape.as_ref().unwrap().ear());
        while bus.cpu.t_states < 45_000 {
            bus.step();
        }
        assert!(!bus.tape.as_ref().unwrap().is_playing());
    }

    #[test]
    fn typing_presses_and_releases_keys_on_schedule() {
        let mut bus = Bus::new();
        bus.type_load_command();
        let j = || ();
        let _ = j;
        let mut seen_j = false;
        let mut seen_enter = false;
        for _ in 0..400 {
            bus.frame();
            if bus.keyboard[6] & 0x08 != 0 {
                seen_j = true;
            }
            if bus.keyboard[6] & 0x01 != 0 {
                seen_enter = true;
            }
        }
        assert!(seen_j && seen_enter);
        assert_eq!(bus.keyboard, [0; 8], "all keys are up at the end");
    }

    // ---- tape with the real ROM

    /// Load a BASIC program from a tape with the real ROM and check it is in memory
    fn load_basic_from_tape(fast: bool) -> Option<u64> {
        let rom = std::fs::read("ZXS48.ROM").ok()?;
        // 10 REM abc
        let program: [u8; 9] = [0x00, 0x0A, 0x05, 0x00, 0xEA, b'a', b'b', b'c', 0x0D];
        let mut head = vec![0x00u8, 0x00];
        head.extend_from_slice(b"test      ");
        head.extend_from_slice(&(program.len() as u16).to_le_bytes());
        head.extend_from_slice(&0x8000u16.to_le_bytes()); // no auto-run
        head.extend_from_slice(&(program.len() as u16).to_le_bytes());
        let head = {
            let sum = head.iter().fold(0, |a, b| a ^ b);
            head.push(sum);
            head
        };
        let data = block(0xFF, &program);

        let mut bus = Bus::new();
        bus.memory.set_rom(rom);
        bus.fast_load = fast;
        bus.insert_tape(Tape::parse(&tap_bytes(&[&head, &data]), "t.tap").unwrap());
        bus.type_load_command();
        for frame in 0..3000u64 {
            bus.frame();
            let prog = bus.memory.read_word(0x5C53); // PROG: start of the BASIC program
            let loaded = (0..9).all(|i| bus.memory.read(prog.wrapping_add(i)) == program[i as usize]);
            if loaded {
                return Some(frame);
            }
        }
        panic!("the program was not loaded in 3000 frames (fast_load = {})", fast);
    }

    #[test]
    fn the_rom_loads_a_basic_program_with_fast_load() {
        match load_basic_from_tape(true) {
            Some(frame) => assert!(frame < 600, "took {} frames", frame),
            None => eprintln!("ZXS48.ROM not found, skipping"),
        }
    }

    #[test]
    fn the_rom_loads_a_basic_program_in_real_time() {
        match load_basic_from_tape(false) {
            // header and data blocks take about 10 seconds of tape time (500 frames)
            Some(frame) => assert!(frame > 400, "too fast: {} frames", frame),
            None => eprintln!("ZXS48.ROM not found, skipping"),
        }
    }

    #[test]
    fn a_playing_tape_makes_sound_and_can_be_muted() {
        let pilot_tone = |sound: bool| {
            let mut bus = Bus::new();
            bus.tape_sound = sound;
            let mut body = b"ZXTape!".to_vec();
            body.extend_from_slice(&[0x12, 0x78, 0x08, 0xFF, 0xFF]); // 65535 pulses of 2168
            bus.insert_tape(Tape::parse(&body, "t.tzx").unwrap());
            bus.tape.as_mut().unwrap().start();
            bus.memory.write(0x8000, 0x18); // JR $
            bus.memory.write(0x8001, 0xFE);
            bus.cpu.regs.pc = 0x8000;
            bus.frame();
            bus.frame();
            let samples = bus.audio.take_samples();
            samples.iter().skip(SAMPLES_PER_FRAME).map(|&s| (s as i32).abs()).max().unwrap()
        };
        assert!(pilot_tone(true) > 1500, "no loading sound");
        assert!(pilot_tone(false) < 100, "the tape is muted");
    }
}
