//! Tape images (TAP and TZX) and tape playback.
//!
//! A tape is a list of blocks. The player turns each block into a stream of
//! pulses and gives the level of the EAR input at any moment. The ROM loader
//! (and any custom loader) reads that level on bit 6 of the ULA port.
//!
//! Time is counted in T-states of the 3.5 MHz CPU clock.

use std::collections::VecDeque;

/// T-states in one millisecond
const T_PER_MS: u32 = 3500;

/// Standard ROM pulse lengths (T-states)
const PILOT: u16 = 2168;
const SYNC1: u16 = 667;
const SYNC2: u16 = 735;
const ZERO: u16 = 855;
const ONE: u16 = 1710;
const PILOT_HEADER: u16 = 8063;
const PILOT_DATA: u16 = 3223;

/// Stop expanding blocks after this many steps that give no pulse
/// (protects against a tape that jumps to itself)
const MAX_IDLE_STEPS: u32 = 10_000;

/// Check a file name for a tape extension
pub fn is_tape_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".tap") || lower.ends_with(".tzx")
}

/// Read and parse a tape file
pub fn load_file(path: &str) -> Result<Tape, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read '{}': {}", path, e))?;
    Tape::parse(&data, path)
}

/// One block of a tape image
#[derive(Clone, Debug, PartialEq)]
enum Block {
    /// Pilot tone, sync pulses, data bits, then a pause
    Data {
        pilot: u16,
        pilot_pulses: u16,
        sync: Option<(u16, u16)>,
        zero: u16,
        one: u16,
        used_bits: u8,
        pause_ms: u16,
        data: Vec<u8>,
    },
    /// A row of equal pulses
    Tone { length: u16, count: u16 },
    /// A list of pulse lengths
    Pulses(Vec<u16>),
    /// Samples of the signal, one bit each
    Direct { t_per_sample: u16, used_bits: u8, pause_ms: u16, data: Vec<u8> },
    /// Silence
    Pause(u16),
    /// Stop the tape
    Stop,
    /// Set the signal level
    Level(bool),
    LoopStart(u16),
    LoopEnd,
    /// Jump by this many blocks (relative to this block)
    Jump(i16),
    /// A block with text or other data that does not change the signal
    Info,
}

impl Block {
    /// Data block with the timings of the ROM routines
    fn standard(data: Vec<u8>, pause_ms: u16) -> Block {
        let pilot_pulses = if data.first().map_or(true, |&f| f < 0x80) {
            PILOT_HEADER
        } else {
            PILOT_DATA
        };
        Block::Data {
            pilot: PILOT,
            pilot_pulses,
            sync: Some((SYNC1, SYNC2)),
            zero: ZERO,
            one: ONE,
            used_bits: 8,
            pause_ms,
            data,
        }
    }

    /// The bytes of a block that the ROM loader can read at standard speed
    fn standard_bytes(&self) -> Option<&[u8]> {
        match self {
            Block::Data {
                pilot: PILOT,
                sync: Some((SYNC1, SYNC2)),
                zero: ZERO,
                one: ONE,
                used_bits: 8,
                data,
                ..
            } => Some(data),
            _ => None,
        }
    }
}

/// One step of the signal
#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    /// Flip the level, then hold it for this many T-states
    Edge(u32),
    /// Hold the level for this many T-states
    Hold(u32),
    /// Set the level
    Level(bool),
}

/// A tape image and its playback state
#[derive(Clone, Debug)]
pub struct Tape {
    blocks: Vec<Block>,
    /// Index of the next block to turn into pulses
    next: usize,
    queue: VecDeque<Item>,
    /// Open loops: index of the first block in the loop and the repeats left
    loops: Vec<(usize, u16)>,
    /// T-states left in the current hold
    remaining: u32,
    ear: bool,
    playing: bool,
}

impl Tape {
    fn new(blocks: Vec<Block>) -> Tape {
        Tape {
            blocks,
            next: 0,
            queue: VecDeque::new(),
            loops: Vec::new(),
            remaining: 0,
            ear: false,
            playing: false,
        }
    }

    /// Parse the bytes of a tape file. The extension of `file_name` selects the format.
    pub fn parse(data: &[u8], file_name: &str) -> Result<Tape, String> {
        let lower = file_name.to_ascii_lowercase();
        let blocks = if lower.ends_with(".tap") {
            parse_tap(data)?
        } else if lower.ends_with(".tzx") {
            parse_tzx(data)?
        } else {
            return Err("the tape file must end in .tap or .tzx".into());
        };
        if blocks.is_empty() {
            return Err("the tape has no blocks".into());
        }
        Ok(Tape::new(blocks))
    }

    /// Level of the EAR input now
    pub fn ear(&self) -> bool {
        self.ear
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Number of blocks on the tape
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Number of blocks started so far. While a block plays, this counts it.
    pub fn blocks_started(&self) -> usize {
        self.next.min(self.blocks.len())
    }

    /// True when all blocks are played
    pub fn is_finished(&self) -> bool {
        self.next >= self.blocks.len() && self.queue.is_empty()
    }

    /// Start (or continue) playback
    pub fn start(&mut self) {
        if !self.is_finished() {
            self.playing = true;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// Go back to the start of the tape and stop
    pub fn rewind(&mut self) {
        self.next = 0;
        self.queue.clear();
        self.loops.clear();
        self.remaining = 0;
        self.ear = false;
        self.playing = false;
    }

    /// Play for this many T-states
    pub fn run(&mut self, mut tstates: u32) {
        if !self.playing {
            return;
        }
        loop {
            if self.remaining > tstates {
                self.remaining -= tstates;
                return;
            }
            tstates -= self.remaining;
            self.remaining = 0;
            match self.next_item() {
                None => {
                    self.playing = false;
                    return;
                }
                Some(Item::Edge(len)) => {
                    self.ear = !self.ear;
                    self.remaining = len;
                }
                Some(Item::Hold(len)) => self.remaining = len,
                Some(Item::Level(level)) => self.ear = level,
            }
        }
    }

    /// Take the next block when the loader can read it at standard speed.
    /// This is the data of the block: the flag byte, the bytes and the checksum.
    /// Use it only between two blocks. The block is skipped on the tape.
    pub fn take_standard_block(&mut self) -> Option<Vec<u8>> {
        // Not in the middle of a block
        if self.queue.iter().any(|i| matches!(i, Item::Edge(_))) {
            return None;
        }
        let mut i = self.next;
        while i < self.blocks.len() {
            match &self.blocks[i] {
                Block::Info | Block::Pause(1..) => i += 1,
                block => {
                    let bytes = block.standard_bytes()?.to_vec();
                    self.next = i + 1;
                    self.queue.clear();
                    self.remaining = 0;
                    self.ear = false;
                    return Some(bytes);
                }
            }
        }
        None
    }

    fn next_item(&mut self) -> Option<Item> {
        for _ in 0..MAX_IDLE_STEPS {
            if let Some(item) = self.queue.pop_front() {
                return Some(item);
            }
            if self.next >= self.blocks.len() {
                return None;
            }
            if !self.expand_next() {
                return None;
            }
        }
        None
    }

    /// Turn the next block into items. Returns false when the tape must stop.
    fn expand_next(&mut self) -> bool {
        let index = self.next;
        self.next += 1;
        match self.blocks[index].clone() {
            Block::Data { pilot, pilot_pulses, sync, zero, one, used_bits, pause_ms, data } => {
                for _ in 0..pilot_pulses {
                    self.queue.push_back(Item::Edge(pilot as u32));
                }
                if let Some((s1, s2)) = sync {
                    self.queue.push_back(Item::Edge(s1 as u32));
                    self.queue.push_back(Item::Edge(s2 as u32));
                }
                let used = if (1..=8).contains(&used_bits) { used_bits } else { 8 };
                for (n, &byte) in data.iter().enumerate() {
                    let bits = if n + 1 == data.len() { used } else { 8 };
                    for b in 0..bits {
                        let len = if byte & (0x80 >> b) != 0 { one } else { zero } as u32;
                        self.queue.push_back(Item::Edge(len));
                        self.queue.push_back(Item::Edge(len));
                    }
                }
                self.push_pause(pause_ms);
            }
            Block::Tone { length, count } => {
                for _ in 0..count {
                    self.queue.push_back(Item::Edge(length as u32));
                }
            }
            Block::Pulses(list) => {
                for len in list {
                    self.queue.push_back(Item::Edge(len as u32));
                }
            }
            Block::Direct { t_per_sample, used_bits, pause_ms, data } => {
                let used = if (1..=8).contains(&used_bits) { used_bits } else { 8 };
                let mut run: Option<(bool, u32)> = None;
                for (n, &byte) in data.iter().enumerate() {
                    let bits = if n + 1 == data.len() { used } else { 8 };
                    for b in 0..bits {
                        let level = byte & (0x80 >> b) != 0;
                        run = match run {
                            Some((l, c)) if l == level => Some((l, c + 1)),
                            Some((l, c)) => {
                                self.queue.push_back(Item::Level(l));
                                self.queue.push_back(Item::Hold(c * t_per_sample as u32));
                                Some((level, 1))
                            }
                            None => Some((level, 1)),
                        };
                    }
                }
                if let Some((l, c)) = run {
                    self.queue.push_back(Item::Level(l));
                    self.queue.push_back(Item::Hold(c * t_per_sample as u32));
                }
                self.push_pause(pause_ms);
            }
            Block::Pause(0) | Block::Stop => return false,
            Block::Pause(ms) => self.push_pause(ms),
            Block::Level(level) => self.queue.push_back(Item::Level(level)),
            Block::LoopStart(count) => self.loops.push((self.next, count.max(1))),
            Block::LoopEnd => {
                if let Some((start, left)) = self.loops.pop() {
                    if left > 1 {
                        self.loops.push((start, left - 1));
                        self.next = start;
                    }
                }
            }
            Block::Jump(offset) => {
                let target = index as i64 + offset as i64;
                self.next = if target < 0 { self.blocks.len() } else { target as usize };
            }
            Block::Info => {}
        }
        true
    }

    fn push_pause(&mut self, ms: u16) {
        if ms > 0 {
            self.queue.push_back(Item::Level(false));
            self.queue.push_back(Item::Hold(ms as u32 * T_PER_MS));
        }
    }
}

// ---- TAP

fn parse_tap(data: &[u8]) -> Result<Vec<Block>, String> {
    let mut blocks = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        if pos + 2 > data.len() {
            return Err("the TAP file ends in the middle of a block length".into());
        }
        let len = data[pos] as usize | (data[pos + 1] as usize) << 8;
        pos += 2;
        if pos + len > data.len() {
            return Err(format!(
                "block {} is cut: it needs {} bytes and the file has {}",
                blocks.len() + 1,
                len,
                data.len() - pos
            ));
        }
        blocks.push(Block::standard(data[pos..pos + len].to_vec(), 1000));
        pos += len;
    }
    Ok(blocks)
}

// ---- TZX

/// Reads the fields of a TZX block
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos + n > self.data.len() {
            return Err("the TZX file ends in the middle of a block".into());
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.bytes(2)?;
        Ok(b[0] as u16 | (b[1] as u16) << 8)
    }
    fn u24(&mut self) -> Result<usize, String> {
        let b = self.bytes(3)?;
        Ok(b[0] as usize | (b[1] as usize) << 8 | (b[2] as usize) << 16)
    }
    fn u32(&mut self) -> Result<usize, String> {
        let b = self.bytes(4)?;
        Ok(b[0] as usize | (b[1] as usize) << 8 | (b[2] as usize) << 16 | (b[3] as usize) << 24)
    }
}

fn parse_tzx(data: &[u8]) -> Result<Vec<Block>, String> {
    if data.len() < 10 || &data[..7] != b"ZXTape!" || data[7] != 0x1A {
        return Err("this is not a TZX file (the header is wrong)".into());
    }
    let mut r = Reader { data, pos: 10 };
    let mut blocks = Vec::new();
    while r.pos < data.len() {
        let id = r.u8()?;
        let block = match id {
            0x10 => {
                let pause = r.u16()?;
                let len = r.u16()? as usize;
                Block::standard(r.bytes(len)?.to_vec(), pause)
            }
            0x11 => {
                let pilot = r.u16()?;
                let s1 = r.u16()?;
                let s2 = r.u16()?;
                let zero = r.u16()?;
                let one = r.u16()?;
                let pilot_pulses = r.u16()?;
                let used_bits = r.u8()?;
                let pause_ms = r.u16()?;
                let len = r.u24()?;
                Block::Data {
                    pilot,
                    pilot_pulses,
                    sync: Some((s1, s2)),
                    zero,
                    one,
                    used_bits,
                    pause_ms,
                    data: r.bytes(len)?.to_vec(),
                }
            }
            0x12 => Block::Tone { length: r.u16()?, count: r.u16()? },
            0x13 => {
                let n = r.u8()? as usize;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(r.u16()?);
                }
                Block::Pulses(list)
            }
            0x14 => {
                let zero = r.u16()?;
                let one = r.u16()?;
                let used_bits = r.u8()?;
                let pause_ms = r.u16()?;
                let len = r.u24()?;
                Block::Data {
                    pilot: 0,
                    pilot_pulses: 0,
                    sync: None,
                    zero,
                    one,
                    used_bits,
                    pause_ms,
                    data: r.bytes(len)?.to_vec(),
                }
            }
            0x15 => {
                let t_per_sample = r.u16()?;
                let pause_ms = r.u16()?;
                let used_bits = r.u8()?;
                let len = r.u24()?;
                Block::Direct { t_per_sample, used_bits, pause_ms, data: r.bytes(len)?.to_vec() }
            }
            0x20 => Block::Pause(r.u16()?),
            0x21 => {
                let n = r.u8()? as usize;
                r.bytes(n)?;
                Block::Info
            }
            0x22 => Block::Info,
            0x23 => Block::Jump(r.u16()? as i16),
            0x24 => Block::LoopStart(r.u16()?),
            0x25 => Block::LoopEnd,
            0x2A => {
                r.bytes(4)?;
                Block::Stop // "stop the tape if in 48K mode": this emulator is a 48K
            }
            0x2B => {
                r.bytes(4)?;
                Block::Level(r.u8()? != 0)
            }
            0x30 => {
                let n = r.u8()? as usize;
                r.bytes(n)?;
                Block::Info
            }
            0x31 => {
                r.u8()?;
                let n = r.u8()? as usize;
                r.bytes(n)?;
                Block::Info
            }
            0x32 | 0x28 => {
                let n = r.u16()? as usize;
                r.bytes(n)?;
                Block::Info
            }
            0x33 => {
                let n = r.u8()? as usize;
                r.bytes(n * 3)?;
                Block::Info
            }
            0x35 => {
                r.bytes(10)?;
                let n = r.u32()?;
                r.bytes(n)?;
                Block::Info
            }
            0x5A => {
                r.bytes(9)?;
                Block::Info
            }
            0x26 | 0x27 => {
                return Err(format!("block type 0x{:02X} (call sequence) is not supported", id))
            }
            0x16 | 0x17 | 0x18 | 0x19 => {
                return Err(format!("block type 0x{:02X} is not supported", id))
            }
            _ => return Err(format!("unknown TZX block type 0x{:02X}", id)),
        };
        blocks.push(block);
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(blocks: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for b in blocks {
            out.extend_from_slice(&(b.len() as u16).to_le_bytes());
            out.extend_from_slice(b);
        }
        out
    }

    fn tzx(body: &[u8]) -> Vec<u8> {
        let mut out = b"ZXTape!\x1A\x01\x14".to_vec();
        out.extend_from_slice(body);
        out
    }

    fn items(tape: &mut Tape) -> Vec<Item> {
        let mut v = Vec::new();
        while let Some(i) = tape.next_item() {
            v.push(i);
        }
        v
    }

    #[test]
    fn tap_blocks_are_read() {
        let t = Tape::parse(&tap(&[&[0, 1, 2], &[0xFF, 9]]), "a.TAP").unwrap();
        assert_eq!(t.blocks.len(), 2);
        assert_eq!(t.blocks[1].standard_bytes(), Some(&[0xFF, 9][..]));
    }

    #[test]
    fn tap_errors_are_reported() {
        assert!(Tape::parse(&[5], "a.tap").unwrap_err().contains("block length"));
        let cut = [3, 0, 1, 2]; // says 3 bytes, has 2
        assert!(Tape::parse(&cut, "a.tap").unwrap_err().contains("cut"));
        assert!(Tape::parse(&[], "a.tap").unwrap_err().contains("no blocks"));
        assert!(Tape::parse(&[0], "a.wav").unwrap_err().contains(".tap or .tzx"));
    }

    #[test]
    fn header_pilot_is_longer_than_data_pilot() {
        let mut head = Tape::parse(&tap(&[&[0x00]]), "a.tap").unwrap();
        let mut data = Tape::parse(&tap(&[&[0xFF]]), "a.tap").unwrap();
        let count = |t: &mut Tape| items(t).iter().filter(|i| **i == Item::Edge(2168)).count();
        assert_eq!(count(&mut head), 8063);
        assert_eq!(count(&mut data), 3223);
    }

    #[test]
    fn data_block_pulses_follow_the_rom_timing() {
        let mut t = Tape::parse(&tap(&[&[0xFF, 0x80]]), "a.tap").unwrap();
        let v = items(&mut t);
        let pilot = 3223;
        assert!(v[..pilot].iter().all(|i| *i == Item::Edge(2168)));
        assert_eq!(v[pilot], Item::Edge(667));
        assert_eq!(v[pilot + 1], Item::Edge(735));
        // byte 0xFF: eight one-bits, two pulses each
        assert!(v[pilot + 2..pilot + 18].iter().all(|i| *i == Item::Edge(1710)));
        // byte 0x80: a one-bit and seven zero-bits
        assert_eq!(v[pilot + 18], Item::Edge(1710));
        assert_eq!(v[pilot + 19], Item::Edge(1710));
        assert!(v[pilot + 20..pilot + 34].iter().all(|i| *i == Item::Edge(855)));
        // one second of pause at the end
        assert_eq!(v[pilot + 34], Item::Level(false));
        assert_eq!(v[pilot + 35], Item::Hold(3_500_000));
        assert_eq!(v.len(), pilot + 36);
    }

    #[test]
    fn the_last_byte_can_use_fewer_bits() {
        // block 0x14: zero=100, one=200, used bits=3, pause=0, length=1, data=0b1010_0000
        let body = [0x14, 100, 0, 200, 0, 3, 0, 0, 1, 0, 0, 0b1010_0000];
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        let v: Vec<u32> = items(&mut t)
            .iter()
            .map(|i| if let Item::Edge(n) = i { *n } else { 0 })
            .collect();
        assert_eq!(v, vec![200, 200, 100, 100, 200, 200]); // bits 1, 0, 1
    }

    #[test]
    fn run_flips_the_level_at_each_edge() {
        // block 0x12: three pulses of 100 T-states
        let body = [0x12, 100, 0, 3, 0];
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        t.start();
        t.run(0);
        assert!(t.ear());
        t.run(99);
        assert!(t.ear());
        t.run(1);
        assert!(!t.ear());
        t.run(100);
        assert!(t.ear());
        assert!(t.is_playing());
        t.run(100); // the third pulse ends: the tape is over
        assert!(!t.is_playing());
        assert!(t.is_finished());
    }

    #[test]
    fn a_stopped_tape_does_not_move() {
        let mut t = Tape::parse(&tzx(&[0x12, 100, 0, 3, 0]), "a.tzx").unwrap();
        t.run(1000);
        assert!(!t.ear());
        assert!(!t.is_playing());
    }

    #[test]
    fn long_runs_in_one_call_give_the_same_result_as_small_steps() {
        let body = [0x12, 7, 0, 200, 0];
        let mut a = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        let mut b = a.clone();
        a.start();
        b.start();
        a.run(1000);
        for _ in 0..1000 {
            b.run(1);
        }
        assert_eq!(a.ear(), b.ear());
        assert_eq!(a.remaining, b.remaining);
    }

    #[test]
    fn pause_zero_stops_the_tape_and_start_continues() {
        // pulse block, stop (pause 0), pulse block
        let body = [0x12, 10, 0, 1, 0, 0x20, 0, 0, 0x12, 10, 0, 1, 0];
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        t.start();
        t.run(100);
        assert!(!t.is_playing());
        assert!(!t.is_finished());
        t.start();
        t.run(5);
        assert!(t.is_playing());
        t.run(100);
        assert!(t.is_finished());
    }

    #[test]
    fn loops_repeat_their_blocks() {
        // loop 3 times: one pulse block
        let body = [0x24, 3, 0, 0x12, 10, 0, 2, 0, 0x25];
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        assert_eq!(items(&mut t).len(), 6);
    }

    #[test]
    fn a_tape_that_jumps_to_itself_does_not_hang() {
        let mut t = Tape::parse(&tzx(&[0x23, 0, 0]), "a.tzx").unwrap();
        t.start();
        t.run(1_000_000);
        assert!(!t.is_playing());
    }

    #[test]
    fn direct_recording_gives_levels_and_holds() {
        // 10 T-states per sample, no pause, 8 bits, data 0b1100_0001
        let body = [0x15, 10, 0, 0, 0, 8, 1, 0, 0, 0b1100_0001];
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        assert_eq!(
            items(&mut t),
            vec![
                Item::Level(true),
                Item::Hold(20),
                Item::Level(false),
                Item::Hold(50),
                Item::Level(true),
                Item::Hold(10),
            ]
        );
    }

    #[test]
    fn info_blocks_are_skipped() {
        let mut body = vec![0x30, 3, b'a', b'b', b'c'];
        body.extend_from_slice(&[0x32, 2, 0, 1, 2]);
        body.extend_from_slice(&[0x5A, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[0x12, 10, 0, 1, 0]);
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        assert_eq!(items(&mut t), vec![Item::Edge(10)]);
    }

    #[test]
    fn tzx_errors_are_reported() {
        assert!(Tape::parse(b"nope", "a.tzx").unwrap_err().contains("not a TZX"));
        assert!(Tape::parse(&tzx(&[0x77]), "a.tzx").unwrap_err().contains("0x77"));
        assert!(Tape::parse(&tzx(&[0x26, 0, 0]), "a.tzx").unwrap_err().contains("not supported"));
        assert!(Tape::parse(&tzx(&[0x10, 0, 0, 9, 0, 1]), "a.tzx").unwrap_err().contains("ends"));
    }

    #[test]
    fn standard_blocks_can_be_taken_in_order() {
        let mut t = Tape::parse(&tap(&[&[0, 1, 1], &[0xFF, 2, 0xFD]]), "a.tap").unwrap();
        assert_eq!(t.take_standard_block(), Some(vec![0, 1, 1]));
        assert_eq!(t.take_standard_block(), Some(vec![0xFF, 2, 0xFD]));
        assert_eq!(t.take_standard_block(), None);
        assert!(t.is_finished());
    }

    #[test]
    fn a_turbo_block_is_not_taken() {
        // block 0x11 with a pilot of 1000 T-states
        let mut body = vec![0x11, 0xE8, 3, 0x9B, 2, 0xDF, 2, 0x57, 3, 0xAE, 6, 0x10, 0, 8, 0, 0];
        body.extend_from_slice(&[1, 0, 0, 0xFF]);
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        assert_eq!(t.take_standard_block(), None);
    }

    #[test]
    fn a_standard_0x11_block_is_taken() {
        // the same timings as the ROM: 2168, 667, 735, 855, 1710, 3223 pulses
        let mut body = vec![0x11, 0x78, 8, 0x9B, 2, 0xDF, 2, 0x57, 3, 0xAE, 6, 0x97, 0x0C, 8, 0, 0];
        body.extend_from_slice(&[2, 0, 0, 0xFF, 0x01]);
        let mut t = Tape::parse(&tzx(&body), "a.tzx").unwrap();
        assert_eq!(t.take_standard_block(), Some(vec![0xFF, 0x01]));
    }

    #[test]
    fn a_block_in_progress_is_not_taken() {
        let mut t = Tape::parse(&tap(&[&[0, 1, 1], &[0xFF, 2, 0xFD]]), "a.tap").unwrap();
        t.start();
        t.run(10_000); // inside the pilot tone of the first block
        assert_eq!(t.take_standard_block(), None);
    }

    #[test]
    fn rewind_goes_back_to_the_start() {
        let mut t = Tape::parse(&tap(&[&[0, 1, 1]]), "a.tap").unwrap();
        t.take_standard_block();
        assert!(t.is_finished());
        t.rewind();
        assert!(!t.is_finished());
        assert_eq!(t.take_standard_block(), Some(vec![0, 1, 1]));
    }
}
