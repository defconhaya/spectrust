//! Snapshot loading: `.sna` and `.z80` files for the 48K Spectrum.
//!
//! Supported:
//! - SNA, 48K (49179 bytes)
//! - Z80 versions 1, 2 and 3, 48K machines, compressed and uncompressed
//!
//! Not supported yet: 128K snapshots (they need the 128K memory banks).
//!
//! `parse` turns file bytes into a `Snapshot` and does not touch the machine.
//! `Snapshot::apply` then copies it into a `Bus`.

use crate::bus::Bus;
use crate::emulator::Registers;

const RAM_START: usize = 0x4000;
const RAM_48K: usize = 48 * 1024;
const PAGE_SIZE: usize = 16 * 1024;

/// A parsed 48K snapshot
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub regs: Registers,
    pub border: u8,
    /// RAM contents for 0x4000-0xFFFF (49152 bytes)
    pub ram: Vec<u8>,
    /// AY register values and the selected register, when the file has them
    pub ay: Option<([u8; 16], u8)>,
}

/// Read a snapshot file and load it into the machine
pub fn load_file(bus: &mut Bus, path: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read '{}': {}", path, e))?;
    let snapshot = parse(&data, path)?;
    snapshot.apply(bus);
    Ok(())
}

/// True when the file name has a snapshot extension (`.sna` or `.z80`)
pub fn is_snapshot_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".sna") || lower.ends_with(".z80")
}

/// Parse the bytes of a snapshot file. `file_name` selects the format by extension.
pub fn parse(data: &[u8], file_name: &str) -> Result<Snapshot, String> {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".sna") {
        parse_sna(data)
    } else if lower.ends_with(".z80") {
        parse_z80(data)
    } else {
        Err(format!("'{}' is not a .sna or .z80 file", file_name))
    }
}

impl Snapshot {
    /// Copy the snapshot into the machine. The ROM is not changed.
    pub fn apply(&self, bus: &mut Bus) {
        bus.cpu.regs = self.regs.clone();
        bus.cpu.clear_interrupt();
        let t = bus.cpu.t_states;
        bus.video.set_border(t, self.border & 7);
        bus.memory.ram[RAM_START..RAM_START + RAM_48K].copy_from_slice(&self.ram);
        if let Some((regs, selected)) = self.ay {
            let t = bus.cpu.t_states;
            for (r, v) in regs.iter().enumerate() {
                bus.audio.ay_select(r as u8);
                bus.audio.ay_write(t, *v);
            }
            bus.audio.ay_select(selected);
        }
    }
}

/// Write the machine as a 48K SNA file (49179 bytes). SNA has no PC field, so the
/// PC is pushed on the stack in the saved copy. The running machine is not changed.
pub fn to_sna(bus: &Bus) -> Result<Vec<u8>, String> {
    let r = &bus.cpu.regs;
    let sp = r.sp.wrapping_sub(2);
    if (sp as usize) < RAM_START {
        return Err(format!("the stack pointer 0x{:04X} is too low to save the PC on the stack", r.sp));
    }
    let mut ram = bus.memory.ram[RAM_START..RAM_START + RAM_48K].to_vec();
    ram[sp as usize - RAM_START] = r.pc as u8;
    ram[sp as usize - RAM_START + 1] = (r.pc >> 8) as u8;

    let mut out = Vec::with_capacity(27 + RAM_48K);
    let w16 = |out: &mut Vec<u8>, v: u16| out.extend_from_slice(&v.to_le_bytes());
    out.push(r.i);
    for v in [r.hl_prime, r.de_prime, r.bc_prime, r.af_prime, r.hl, r.de, r.bc, r.iy, r.ix] {
        w16(&mut out, v);
    }
    out.push(if r.iff2 { 0x04 } else { 0 });
    out.push(r.r);
    w16(&mut out, r.af);
    w16(&mut out, sp);
    out.push(r.im);
    out.push(bus.video.border & 7);
    out.extend_from_slice(&ram);
    Ok(out)
}

/// Save the machine to a `.sna` file
pub fn save_sna(bus: &Bus, path: &str) -> Result<(), String> {
    let data = to_sna(bus)?;
    std::fs::write(path, data).map_err(|e| format!("cannot write '{}': {}", path, e))
}

fn le16(data: &[u8], at: usize) -> u16 {
    data[at] as u16 | ((data[at + 1] as u16) << 8)
}

// ------------------------------------------------------------------------- SNA

fn parse_sna(data: &[u8]) -> Result<Snapshot, String> {
    match data.len() {
        49179 => {}
        131103 | 147487 => {
            return Err("this is a 128K SNA snapshot. 128K mode is not supported yet".into());
        }
        n => {
            return Err(format!(
                "not a 48K SNA file: it is {} bytes and a 48K SNA is 49179 bytes",
                n
            ));
        }
    }

    let mut regs = Registers::new();
    regs.i = data[0];
    regs.hl_prime = le16(data, 1);
    regs.de_prime = le16(data, 3);
    regs.bc_prime = le16(data, 5);
    regs.af_prime = le16(data, 7);
    regs.hl = le16(data, 9);
    regs.de = le16(data, 11);
    regs.bc = le16(data, 13);
    regs.iy = le16(data, 15);
    regs.ix = le16(data, 17);
    regs.iff2 = data[19] & 0x04 != 0;
    regs.iff1 = regs.iff2; // a SNA file stores one flip-flop
    regs.r = data[20];
    regs.af = le16(data, 21);
    regs.sp = le16(data, 23);
    regs.im = data[25] & 3;
    if regs.im > 2 {
        return Err(format!("invalid interrupt mode {}", regs.im));
    }
    let border = data[26] & 7;

    let ram = data[27..].to_vec();

    // A SNA file has no PC field: the program counter is on top of the stack
    let sp = regs.sp as usize;
    if sp < RAM_START || sp + 1 >= RAM_START + RAM_48K {
        return Err(format!(
            "the stack pointer 0x{:04X} is not in RAM, so the start address cannot be read",
            regs.sp
        ));
    }
    regs.pc = ram[sp - RAM_START] as u16 | ((ram[sp - RAM_START + 1] as u16) << 8);
    regs.sp = regs.sp.wrapping_add(2);

    Ok(Snapshot { regs, border, ram, ay: None })
}

// ------------------------------------------------------------------------- Z80

/// Undo the Z80 run-length coding: `ED ED count value` is `count` copies of `value`.
/// With `end_marker` the data stops at `00 ED ED 00` (version 1 files).
/// Otherwise it must produce exactly `expected` bytes.
fn decompress(data: &[u8], expected: usize, end_marker: bool) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected);
    let mut i = 0;
    while i < data.len() {
        if end_marker && data[i..].starts_with(&[0x00, 0xED, 0xED, 0x00]) {
            break;
        }
        if data[i] == 0xED && i + 1 < data.len() && data[i + 1] == 0xED {
            if i + 3 >= data.len() {
                return Err("the compressed data stops in the middle of a repeat block".into());
            }
            let count = data[i + 2] as usize;
            let value = data[i + 3];
            out.extend(std::iter::repeat(value).take(count));
            i += 4;
        } else {
            out.push(data[i]);
            i += 1;
        }
        if out.len() > expected {
            return Err(format!("the compressed data is longer than {} bytes", expected));
        }
    }
    if out.len() != expected {
        return Err(format!(
            "the compressed data gives {} bytes and {} bytes are needed",
            out.len(),
            expected
        ));
    }
    Ok(out)
}

fn parse_z80(data: &[u8]) -> Result<Snapshot, String> {
    if data.len() < 30 {
        return Err("the file is too short to be a Z80 snapshot".into());
    }

    let mut regs = Registers::new();
    regs.af = ((data[0] as u16) << 8) | data[1] as u16;
    regs.bc = le16(data, 2);
    regs.hl = le16(data, 4);
    let pc_v1 = le16(data, 6);
    regs.sp = le16(data, 8);
    regs.i = data[10];
    let mut flags1 = data[12];
    if flags1 == 255 {
        flags1 = 1; // old files use 255 for "byte 12 is not set"
    }
    regs.r = (data[11] & 0x7F) | ((flags1 & 1) << 7);
    let border = (flags1 >> 1) & 7;
    let compressed = flags1 & 0x20 != 0;
    regs.de = le16(data, 13);
    regs.bc_prime = le16(data, 15);
    regs.de_prime = le16(data, 17);
    regs.hl_prime = le16(data, 19);
    regs.af_prime = ((data[21] as u16) << 8) | data[22] as u16;
    regs.iy = le16(data, 23);
    regs.ix = le16(data, 25);
    regs.iff1 = data[27] != 0;
    regs.iff2 = data[28] != 0;
    regs.im = data[29] & 3;
    if regs.im > 2 {
        return Err(format!("invalid interrupt mode {}", regs.im));
    }

    if pc_v1 != 0 {
        // Version 1: one 48K block follows the 30-byte header
        regs.pc = pc_v1;
        let body = &data[30..];
        let ram = if compressed {
            decompress(body, RAM_48K, true)?
        } else {
            if body.len() < RAM_48K {
                return Err(format!(
                    "the memory block is {} bytes and {} bytes are needed",
                    body.len(),
                    RAM_48K
                ));
            }
            body[..RAM_48K].to_vec()
        };
        return Ok(Snapshot { regs, border, ram, ay: None });
    }

    // Version 2 or 3: an extra header and then several 16K memory pages
    if data.len() < 32 {
        return Err("the file is too short to have the version 2/3 header".into());
    }
    let ext_len = le16(data, 30) as usize;
    let version = match ext_len {
        23 => 2,
        54 | 55 => 3,
        n => return Err(format!("unknown Z80 header length {}", n)),
    };
    let header_end = 32 + ext_len;
    if data.len() < header_end {
        return Err("the file is too short for its own header".into());
    }
    regs.pc = le16(data, 32);
    let hardware = data[34];
    let is_48k = match version {
        2 => hardware == 0 || hardware == 1,
        _ => hardware == 0 || hardware == 1 || hardware == 3,
    };
    if !is_48k {
        let what = if (version == 2 && hardware == 2) || (version == 3 && hardware == 2) {
            "SamRam"
        } else {
            "128K"
        };
        return Err(format!(
            "this snapshot is for a {} machine (hardware type {}). Only 48K snapshots are supported",
            what, hardware
        ));
    }

    // Sound chip registers, when the snapshot says an AY chip was in use
    let ay = if data[37] & 0x04 != 0 {
        let mut r = [0u8; 16];
        r.copy_from_slice(&data[39..55]);
        Some((r, data[38] & 0x0F))
    } else {
        None
    };

    let mut ram = vec![0u8; RAM_48K];
    let mut found = [false; 3]; // 0x4000, 0x8000, 0xC000
    let mut pos = header_end;
    while pos < data.len() {
        if pos + 3 > data.len() {
            return Err("the file stops in the middle of a memory block header".into());
        }
        let block_len = le16(data, pos) as usize;
        let page = data[pos + 2];
        pos += 3;

        let page_data = if block_len == 0xFFFF {
            if pos + PAGE_SIZE > data.len() {
                return Err(format!("memory page {} is cut short", page));
            }
            let d = data[pos..pos + PAGE_SIZE].to_vec();
            pos += PAGE_SIZE;
            d
        } else {
            if pos + block_len > data.len() {
                return Err(format!("memory page {} is cut short", page));
            }
            let d = decompress(&data[pos..pos + block_len], PAGE_SIZE, false)
                .map_err(|e| format!("memory page {}: {}", page, e))?;
            pos += block_len;
            d
        };

        // 48K page numbers: 8 = 0x4000, 4 = 0x8000, 5 = 0xC000. Page 0 is the ROM.
        let slot = match page {
            8 => Some(0),
            4 => Some(1),
            5 => Some(2),
            _ => None,
        };
        if let Some(slot) = slot {
            ram[slot * PAGE_SIZE..(slot + 1) * PAGE_SIZE].copy_from_slice(&page_data);
            found[slot] = true;
        }
    }
    if let Some(missing) = found.iter().position(|f| !f) {
        return Err(format!(
            "the memory page for 0x{:04X} is missing",
            RAM_START + missing * PAGE_SIZE
        ));
    }

    Ok(Snapshot { regs, border, ram, ay })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sna_write_then_read_round_trip() {
        let mut bus = Bus::new();
        bus.memory.ram[0x8000] = 0xAB;
        bus.cpu.regs.pc = 0x8123;
        bus.cpu.regs.sp = 0xFF00;
        bus.cpu.regs.hl = 0x1234;
        bus.cpu.regs.im = 1;
        bus.video.set_border(0, 5);
        let data = to_sna(&bus).unwrap();
        assert_eq!(data.len(), 49179);
        let snap = parse(&data, "x.sna").unwrap();
        assert_eq!(snap.regs.pc, 0x8123);
        assert_eq!(snap.regs.sp, 0xFF00);
        assert_eq!(snap.regs.hl, 0x1234);
        assert_eq!(snap.regs.im, 1);
        assert_eq!(snap.border, 5);
        assert_eq!(snap.ram[0x8000 - 0x4000], 0xAB);
        // The running machine is not changed
        assert_eq!(bus.cpu.regs.sp, 0xFF00);
    }

    // ---- helpers to build files

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i.wrapping_mul(7) ^ (i >> 8)) as u8).collect()
    }

    /// Z80 run-length coding (the encoder side of `decompress`)
    fn compress(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let v = data[i];
            let mut run = 1;
            while i + run < data.len() && data[i + run] == v && run < 255 {
                run += 1;
            }
            // Runs of 5 or more are worth coding. Runs of ED must always be coded.
            if run >= 5 || (v == 0xED && run >= 2) {
                out.extend([0xED, 0xED, run as u8, v]);
                i += run;
            } else {
                out.push(v);
                i += 1;
                // A lone ED must not be followed by a byte that is part of a coded block
                if v == 0xED && i < data.len() {
                    out.push(data[i]);
                    i += 1;
                }
            }
        }
        out
    }

    fn sna_file() -> Vec<u8> {
        let mut f = vec![0u8; 27];
        f[0] = 0x3F; // I
        f[1..3].copy_from_slice(&0x1122u16.to_le_bytes()); // HL'
        f[3..5].copy_from_slice(&0x3344u16.to_le_bytes()); // DE'
        f[5..7].copy_from_slice(&0x5566u16.to_le_bytes()); // BC'
        f[7..9].copy_from_slice(&0x7788u16.to_le_bytes()); // AF'
        f[9..11].copy_from_slice(&0x99AAu16.to_le_bytes()); // HL
        f[11..13].copy_from_slice(&0xBBCCu16.to_le_bytes()); // DE
        f[13..15].copy_from_slice(&0xDDEEu16.to_le_bytes()); // BC
        f[15..17].copy_from_slice(&0x1234u16.to_le_bytes()); // IY
        f[17..19].copy_from_slice(&0x5678u16.to_le_bytes()); // IX
        f[19] = 0x04; // IFF2 set
        f[20] = 0x55; // R
        f[21..23].copy_from_slice(&0xABCDu16.to_le_bytes()); // AF
        f[23..25].copy_from_slice(&0x8000u16.to_le_bytes()); // SP
        f[25] = 2; // IM 2
        f[26] = 5; // border
        let mut ram = pattern(RAM_48K);
        ram[0x8000 - RAM_START] = 0x34; // PC on the stack
        ram[0x8001 - RAM_START] = 0x12;
        f.extend(ram);
        f
    }

    /// Version 1 Z80 file header (30 bytes)
    fn z80_header(pc: u16, flags1: u8) -> Vec<u8> {
        let mut h = vec![0u8; 30];
        h[0] = 0xAB; // A
        h[1] = 0xCD; // F
        h[2..4].copy_from_slice(&0x2233u16.to_le_bytes()); // BC
        h[4..6].copy_from_slice(&0x4455u16.to_le_bytes()); // HL
        h[6..8].copy_from_slice(&pc.to_le_bytes());
        h[8..10].copy_from_slice(&0xFF00u16.to_le_bytes()); // SP
        h[10] = 0x3F; // I
        h[11] = 0x2A; // R (low 7 bits)
        h[12] = flags1;
        h[13..15].copy_from_slice(&0x6677u16.to_le_bytes()); // DE
        h[15..17].copy_from_slice(&0x8899u16.to_le_bytes()); // BC'
        h[17..19].copy_from_slice(&0xAABBu16.to_le_bytes()); // DE'
        h[19..21].copy_from_slice(&0xCCDDu16.to_le_bytes()); // HL'
        h[21] = 0x12; // A'
        h[22] = 0x34; // F'
        h[23..25].copy_from_slice(&0x5C3Au16.to_le_bytes()); // IY
        h[25..27].copy_from_slice(&0xFFFFu16.to_le_bytes()); // IX
        h[27] = 1; // IFF1
        h[28] = 0; // IFF2
        h[29] = 1; // IM 1
        h
    }

    fn z80_v1(compressed: bool) -> (Vec<u8>, Vec<u8>) {
        let mut ram = pattern(RAM_48K);
        // Long runs, including runs of ED, so compression has something to do
        ram[1000..9000].fill(0);
        ram[20000..20300].fill(0xED);
        ram[30000..30001].fill(0xED);
        let flags1 = 0x01 | (3 << 1) | if compressed { 0x20 } else { 0 }; // R bit 7, border 3
        let mut f = z80_header(0x8123, flags1);
        if compressed {
            f.extend(compress(&ram));
            f.extend([0x00, 0xED, 0xED, 0x00]);
        } else {
            f.extend(&ram);
        }
        (f, ram)
    }

    /// Version 2 or 3 file. `pages` is (page number, 16K data, compress?)
    fn z80_v23(version: u8, hardware: u8, ay: Option<([u8; 16], u8)>, pages: &[(u8, Vec<u8>, bool)]) -> Vec<u8> {
        let mut f = z80_header(0, 0x20);
        let ext_len: u16 = if version == 2 { 23 } else { 54 };
        f.extend(ext_len.to_le_bytes());
        let mut ext = vec![0u8; ext_len as usize];
        ext[0..2].copy_from_slice(&0x9000u16.to_le_bytes()); // PC
        ext[2] = hardware;
        if let Some((regs, sel)) = ay {
            ext[5] = 0x04;
            ext[6] = sel;
            ext[7..23].copy_from_slice(&regs);
        }
        f.extend(ext);
        for (page, data, comp) in pages {
            if *comp {
                let c = compress(data);
                f.extend((c.len() as u16).to_le_bytes());
                f.push(*page);
                f.extend(c);
            } else {
                f.extend(0xFFFFu16.to_le_bytes());
                f.push(*page);
                f.extend(data);
            }
        }
        f
    }

    fn pages_48k() -> Vec<(u8, Vec<u8>, bool)> {
        vec![
            (8, pattern(PAGE_SIZE), true),
            (4, vec![0u8; PAGE_SIZE], true), // all zero: one long repeat
            (5, pattern(PAGE_SIZE).iter().map(|b| b ^ 0x5A).collect(), false),
        ]
    }

    // ---- decompress

    #[test]
    fn decompress_expands_repeat_blocks() {
        let data = [1, 2, 0xED, 0xED, 4, 9, 3];
        assert_eq!(decompress(&data, 7, false).unwrap(), vec![1, 2, 9, 9, 9, 9, 3]);
    }

    #[test]
    fn decompress_keeps_a_lone_ed_as_data() {
        // ED followed by a byte that is not ED is plain data
        assert_eq!(decompress(&[0xED, 0x01, 0x02], 3, false).unwrap(), vec![0xED, 0x01, 0x02]);
        // ED at the very end is plain data
        assert_eq!(decompress(&[0x05, 0xED], 2, false).unwrap(), vec![0x05, 0xED]);
    }

    #[test]
    fn decompress_repeats_of_ed() {
        let data = [0xED, 0xED, 3, 0xED];
        assert_eq!(decompress(&data, 3, false).unwrap(), vec![0xED, 0xED, 0xED]);
    }

    #[test]
    fn decompress_stops_at_the_version_1_end_marker() {
        let data = [7, 8, 0x00, 0xED, 0xED, 0x00, 99, 99];
        assert_eq!(decompress(&data, 2, true).unwrap(), vec![7, 8]);
    }

    #[test]
    fn decompress_a_zero_byte_before_a_repeat_is_not_an_end_marker() {
        // 00 followed by "ED ED 02 07" is a literal 00 and then a repeat, not the end marker
        let data = [0x00, 0xED, 0xED, 0x02, 0x07];
        assert_eq!(decompress(&data, 3, true).unwrap(), vec![0, 7, 7]);
    }

    #[test]
    fn decompress_reports_wrong_sizes_and_cut_data() {
        assert!(decompress(&[1, 2, 3], 4, false).is_err()); // too short
        assert!(decompress(&[1, 2, 3], 2, false).is_err()); // too long
        assert!(decompress(&[1, 0xED, 0xED, 5], 10, false).is_err()); // cut repeat block
    }

    #[test]
    fn compress_and_decompress_round_trip() {
        let mut data = pattern(5000);
        data.extend(std::iter::repeat(0xED).take(40));
        data.extend([0xED, 1, 0xED, 0xED, 2]);
        data.extend(std::iter::repeat(0).take(1000));
        data.push(0xED);
        let c = compress(&data);
        assert_eq!(decompress(&c, data.len(), false).unwrap(), data);
    }

    // ---- SNA

    #[test]
    fn sna_registers_and_memory() {
        let s = parse(&sna_file(), "game.SNA").unwrap();
        let r = &s.regs;
        assert_eq!(r.i, 0x3F);
        assert_eq!(r.hl_prime, 0x1122);
        assert_eq!(r.de_prime, 0x3344);
        assert_eq!(r.bc_prime, 0x5566);
        assert_eq!(r.af_prime, 0x7788);
        assert_eq!(r.hl, 0x99AA);
        assert_eq!(r.de, 0xBBCC);
        assert_eq!(r.bc, 0xDDEE);
        assert_eq!(r.iy, 0x1234);
        assert_eq!(r.ix, 0x5678);
        assert!(r.iff1 && r.iff2);
        assert_eq!(r.r, 0x55);
        assert_eq!(r.af, 0xABCD);
        assert_eq!(r.im, 2);
        assert_eq!(s.border, 5);
        // PC is popped from the stack
        assert_eq!(r.pc, 0x1234);
        assert_eq!(r.sp, 0x8002);
        assert_eq!(s.ram.len(), RAM_48K);
        assert_eq!(s.ram[0], pattern(RAM_48K)[0]);
        assert_eq!(s.ram[0x1000], pattern(RAM_48K)[0x1000]);
    }

    #[test]
    fn sna_with_interrupts_off() {
        let mut f = sna_file();
        f[19] = 0;
        let s = parse(&f, "a.sna").unwrap();
        assert!(!s.regs.iff1 && !s.regs.iff2);
    }

    #[test]
    fn sna_errors() {
        assert!(parse(&[0u8; 100], "a.sna").unwrap_err().contains("49179"));
        let e = parse(&vec![0u8; 131103], "a.sna").unwrap_err();
        assert!(e.contains("128K"), "{}", e);
        // The stack pointer must be in RAM to find the start address
        let mut f = sna_file();
        f[23..25].copy_from_slice(&0x1000u16.to_le_bytes());
        assert!(parse(&f, "a.sna").unwrap_err().contains("stack pointer"));
    }

    // ---- Z80 version 1

    #[test]
    fn z80_v1_uncompressed() {
        let (file, ram) = z80_v1(false);
        let s = parse(&file, "x.z80").unwrap();
        let r = &s.regs;
        assert_eq!(r.pc, 0x8123);
        assert_eq!(r.af, 0xABCD);
        assert_eq!(r.bc, 0x2233);
        assert_eq!(r.hl, 0x4455);
        assert_eq!(r.de, 0x6677);
        assert_eq!(r.sp, 0xFF00);
        assert_eq!(r.i, 0x3F);
        assert_eq!(r.r, 0x2A | 0x80); // bit 7 comes from flags byte
        assert_eq!(r.bc_prime, 0x8899);
        assert_eq!(r.de_prime, 0xAABB);
        assert_eq!(r.hl_prime, 0xCCDD);
        assert_eq!(r.af_prime, 0x1234);
        assert_eq!(r.iy, 0x5C3A);
        assert_eq!(r.ix, 0xFFFF);
        assert!(r.iff1 && !r.iff2);
        assert_eq!(r.im, 1);
        assert_eq!(s.border, 3);
        assert_eq!(s.ram, ram);
        assert!(s.ay.is_none());
    }

    #[test]
    fn z80_v1_compressed() {
        let (file, ram) = z80_v1(true);
        assert!(file.len() < RAM_48K); // it really is smaller
        let s = parse(&file, "x.z80").unwrap();
        assert_eq!(s.ram, ram);
        assert_eq!(s.regs.pc, 0x8123);
    }

    #[test]
    fn z80_flags_byte_255_means_one() {
        let (mut file, _) = z80_v1(false);
        file[12] = 255;
        let s = parse(&file, "x.z80").unwrap();
        assert_eq!(s.regs.r, 0x2A | 0x80);
        assert_eq!(s.border, 0);
    }

    #[test]
    fn z80_v1_errors() {
        assert!(parse(&[0u8; 10], "x.z80").is_err());
        let (file, _) = z80_v1(false);
        assert!(parse(&file[..file.len() - 100], "x.z80").unwrap_err().contains("memory block"));
        let (mut file, _) = z80_v1(false);
        file[29] = 3; // interrupt mode 3 does not exist
        assert!(parse(&file, "x.z80").unwrap_err().contains("interrupt mode"));
    }

    // ---- Z80 versions 2 and 3

    #[test]
    fn z80_v2_and_v3_pages() {
        for version in [2u8, 3] {
            let pages = pages_48k();
            let file = z80_v23(version, 0, None, &pages);
            let s = parse(&file, "x.z80").unwrap();
            assert_eq!(s.regs.pc, 0x9000, "version {}", version);
            assert_eq!(&s.ram[0..PAGE_SIZE], &pages[0].1[..], "page 8 -> 0x4000");
            assert_eq!(&s.ram[PAGE_SIZE..2 * PAGE_SIZE], &pages[1].1[..], "page 4 -> 0x8000");
            assert_eq!(&s.ram[2 * PAGE_SIZE..], &pages[2].1[..], "page 5 -> 0xC000");
            assert_eq!(s.regs.af, 0xABCD);
            assert_eq!(s.border, 0);
        }
    }

    #[test]
    fn z80_pages_may_come_in_any_order_and_the_rom_page_is_ignored() {
        let mut pages = pages_48k();
        pages.reverse();
        pages.push((0, vec![0xFF; PAGE_SIZE], false)); // ROM page
        let s = parse(&z80_v23(3, 0, None, &pages), "x.z80").unwrap();
        assert_eq!(&s.ram[0..PAGE_SIZE], &pattern(PAGE_SIZE)[..]);
    }

    #[test]
    fn z80_v3_48k_plus_mgt_is_accepted() {
        assert!(parse(&z80_v23(3, 3, None, &pages_48k()), "x.z80").is_ok());
        assert!(parse(&z80_v23(2, 1, None, &pages_48k()), "x.z80").is_ok()); // 48K + Interface 1
    }

    #[test]
    fn z80_128k_and_samram_are_rejected_with_a_clear_message() {
        let e = parse(&z80_v23(3, 4, None, &pages_48k()), "x.z80").unwrap_err();
        assert!(e.contains("128K"), "{}", e);
        let e = parse(&z80_v23(2, 3, None, &pages_48k()), "x.z80").unwrap_err();
        assert!(e.contains("128K"), "{}", e);
        let e = parse(&z80_v23(2, 2, None, &pages_48k()), "x.z80").unwrap_err();
        assert!(e.contains("SamRam"), "{}", e);
    }

    #[test]
    fn z80_missing_or_cut_pages_are_errors() {
        let mut pages = pages_48k();
        pages.pop();
        assert!(parse(&z80_v23(3, 0, None, &pages), "x.z80").unwrap_err().contains("missing"));
        let file = z80_v23(3, 0, None, &pages_48k());
        assert!(parse(&file[..file.len() - 5], "x.z80").unwrap_err().contains("cut short"));
    }

    #[test]
    fn z80_ay_registers_are_read_when_flagged() {
        let mut regs = [0u8; 16];
        for (i, r) in regs.iter_mut().enumerate() {
            *r = i as u8 * 3;
        }
        let s = parse(&z80_v23(3, 0, Some((regs, 7)), &pages_48k()), "x.z80").unwrap();
        assert_eq!(s.ay, Some((regs, 7)));
        let s = parse(&z80_v23(3, 0, None, &pages_48k()), "x.z80").unwrap();
        assert!(s.ay.is_none());
    }

    #[test]
    fn unknown_extension_is_an_error() {
        assert!(parse(&[0u8; 10], "game.tap").is_err());
        assert!(is_snapshot_path("A.Z80") && is_snapshot_path("b.sna") && !is_snapshot_path("c.rom"));
    }

    // ---- applying a snapshot to the machine

    #[test]
    fn apply_sets_cpu_memory_border_and_leaves_the_rom_alone() {
        let mut bus = Bus::new();
        bus.memory.set_rom(vec![0xC3; 16384]);
        let s = parse(&sna_file(), "a.sna").unwrap();
        s.apply(&mut bus);
        assert_eq!(bus.cpu.regs.pc, 0x1234);
        assert_eq!(bus.cpu.regs.hl, 0x99AA);
        assert_eq!(bus.video.border, 5);
        assert_eq!(bus.memory.read(0x4000), s.ram[0]);
        assert_eq!(bus.memory.read(0xFFFF), s.ram[RAM_48K - 1]);
        assert_eq!(bus.memory.read(0x0000), 0xC3); // ROM unchanged
    }

    #[test]
    fn apply_restores_the_ay_registers() {
        let mut regs = [0u8; 16];
        regs[0] = 0x32;
        regs[8] = 0x0F;
        let s = parse(&z80_v23(3, 0, Some((regs, 8)), &pages_48k()), "x.z80").unwrap();
        let mut bus = Bus::new();
        s.apply(&mut bus);
        // The register selected in the snapshot reads back through the AY port
        assert_eq!(bus.io_read_port(0xFFFD), 0x0F);
        bus.io_write_port(0xFFFD, 0);
        assert_eq!(bus.io_read_port(0xFFFD), 0x32);
    }

    #[test]
    fn a_loaded_snapshot_runs() {
        // Program at 0x8000: LD A,5 / OUT (0xFE),A / JR $   (set the border, then loop)
        let mut f = sna_file();
        let code = [0x3E, 0x05, 0xD3, 0xFE, 0x18, 0xFE];
        let at = 27 + (0x8100 - RAM_START);
        f[at..at + code.len()].copy_from_slice(&code);
        // PC on the stack -> 0x8100
        let sp = 27 + (0x8000 - RAM_START);
        f[sp] = 0x00;
        f[sp + 1] = 0x81;
        f[26] = 0; // border 0

        let mut bus = Bus::new();
        parse(&f, "a.sna").unwrap().apply(&mut bus);
        assert_eq!(bus.video.border, 0);
        bus.frame();
        assert_eq!(bus.video.border, 5);
        assert_eq!(bus.cpu.regs.pc, 0x8104); // looping on the JR
    }

    #[test]
    fn the_real_dizzy_snapshot_loads_and_runs() {
        // A local file (not in git): skip when it is not there
        let Ok(data) = std::fs::read("dizzy5.z80") else {
            eprintln!("dizzy5.z80 not found, skipping");
            return;
        };
        let s = parse(&data, "dizzy5.z80").unwrap();
        assert_eq!(s.regs.pc, 0x0038);
        assert_eq!(s.regs.sp, 0x5E6C);
        assert_eq!(s.regs.iy, 0x5C3A);
        assert_eq!(s.regs.im, 1);
        assert_eq!(s.ram.len(), RAM_48K);
        // The screen of a running game is not empty
        assert!(s.ram[..6144].iter().any(|&b| b != 0));

        let mut bus = Bus::new();
        if let Ok(rom) = std::fs::read("ZXS48.ROM") {
            bus.memory.set_rom(rom);
        }
        s.apply(&mut bus);
        for _ in 0..50 {
            bus.frame();
        }
    }
}
