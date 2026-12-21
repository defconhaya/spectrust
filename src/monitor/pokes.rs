//! The poke list of the memory monitor: addresses with a value, a note and a
//! freeze switch. A frozen address is written back once per emulated frame.
//!
//! The list is saved as plain text, one poke per line:
//!
//! ```text
//! # Spectrust pokes
//! 23404 9 F LIVES
//! 23611 255 - ENERGY
//! ```
//!
//! The columns are address, value, `F` (frozen) or `-`, and the note. Numbers
//! are decimal, or hex after a `$`.

use super::search::parse_number;
use crate::emulator::Memory;

/// The first address that is RAM. The ROM below it is read-only.
pub const RAM_START: u16 = 0x4000;
const HEADER: &str = "# Spectrust pokes: address value F(rozen) or - note";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Poke {
    pub addr: u16,
    pub value: u8,
    pub note: String,
    pub frozen: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PokeError {
    /// The address is in the ROM
    Rom,
}

impl PokeError {
    pub fn message(&self) -> &'static str {
        match self {
            PokeError::Rom => "ROM IS READ ONLY",
        }
    }
}

#[derive(Default)]
pub struct PokeList {
    pub entries: Vec<Poke>,
}

impl PokeList {
    pub fn new() -> PokeList {
        PokeList::default()
    }

    /// Write a byte into memory once. A poke into the ROM is refused.
    pub fn poke_now(mem: &mut Memory, addr: u16, value: u8) -> Result<(), PokeError> {
        if addr < RAM_START {
            return Err(PokeError::Rom);
        }
        mem.write(addr, value);
        Ok(())
    }

    /// Add a poke. An address that is already in the list gets the new value
    /// (and the new note, if it is not empty). Returns the index of the entry.
    pub fn add(&mut self, addr: u16, value: u8, note: &str) -> Result<usize, PokeError> {
        if addr < RAM_START {
            return Err(PokeError::Rom);
        }
        if let Some(i) = self.entries.iter().position(|p| p.addr == addr) {
            self.entries[i].value = value;
            if !note.is_empty() {
                self.entries[i].note = note.to_string();
            }
            return Ok(i);
        }
        self.entries.push(Poke { addr, value, note: note.to_string(), frozen: false });
        Ok(self.entries.len() - 1)
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            self.entries.remove(index);
        }
    }

    pub fn set_frozen(&mut self, index: usize, frozen: bool) {
        if let Some(p) = self.entries.get_mut(index) {
            p.frozen = frozen;
        }
    }

    pub fn toggle_frozen(&mut self, index: usize) {
        if let Some(p) = self.entries.get_mut(index) {
            p.frozen = !p.frozen;
        }
    }

    pub fn frozen_count(&self) -> usize {
        self.entries.iter().filter(|p| p.frozen).count()
    }

    /// Write every frozen value into memory. Call once at the end of each frame.
    pub fn apply_frozen(&self, mem: &mut Memory) {
        for p in self.entries.iter().filter(|p| p.frozen) {
            mem.write(p.addr, p.value);
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from(HEADER);
        out.push('\n');
        for p in &self.entries {
            out.push_str(&format!("{} {} {}", p.addr, p.value, if p.frozen { "F" } else { "-" }));
            if !p.note.is_empty() {
                out.push(' ');
                out.push_str(&p.note);
            }
            out.push('\n');
        }
        out
    }

    /// Read a list from text. A bad line stops the read with a message that
    /// names the line.
    pub fn from_text(text: &str) -> Result<PokeList, String> {
        let mut list = PokeList::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = |what: &str| format!("LINE {}: {}", n + 1, what);
            let mut words = line.split_whitespace();
            let addr = words.next().and_then(parse_number).ok_or_else(|| bad("BAD ADDRESS"))?;
            let value = words.next().and_then(parse_number).ok_or_else(|| bad("BAD VALUE"))?;
            let flag = words.next().ok_or_else(|| bad("MISSING F OR -"))?;
            let frozen = match flag {
                "F" | "f" => true,
                "-" => false,
                _ => return Err(bad("EXPECTED F OR -")),
            };
            if addr > 0xFFFF {
                return Err(bad("ADDRESS OVER 65535"));
            }
            if value > 255 {
                return Err(bad("VALUE OVER 255"));
            }
            let note = words.collect::<Vec<_>>().join(" ");
            if (addr as u16) < RAM_START {
                return Err(bad("ADDRESS IN THE ROM"));
            }
            list.entries.push(Poke { addr: addr as u16, value: value as u8, note, frozen });
        }
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poke_into_the_rom_is_refused() {
        let mut m = Memory::new();
        assert_eq!(PokeList::poke_now(&mut m, 0x3FFF, 1), Err(PokeError::Rom));
        assert_eq!(PokeList::poke_now(&mut m, 0x4000, 7), Ok(()));
        assert_eq!(m.read(0x4000), 7);
        let mut list = PokeList::new();
        assert_eq!(list.add(0x100, 1, ""), Err(PokeError::Rom));
        assert!(list.entries.is_empty());
    }

    #[test]
    fn adding_an_address_twice_updates_it() {
        let mut list = PokeList::new();
        assert_eq!(list.add(0x8000, 3, "LIVES"), Ok(0));
        assert_eq!(list.add(0x8001, 4, ""), Ok(1));
        assert_eq!(list.add(0x8000, 9, ""), Ok(0));
        assert_eq!(list.entries.len(), 2);
        assert_eq!(list.entries[0].value, 9);
        assert_eq!(list.entries[0].note, "LIVES", "an empty note keeps the old one");
    }

    #[test]
    fn frozen_values_are_written_back() {
        let mut m = Memory::new();
        let mut list = PokeList::new();
        list.add(0x8000, 9, "LIVES").unwrap();
        list.add(0x8001, 5, "").unwrap();
        list.set_frozen(0, true);
        assert_eq!(list.frozen_count(), 1);
        m.write(0x8000, 2);
        m.write(0x8001, 2);
        list.apply_frozen(&mut m);
        assert_eq!(m.read(0x8000), 9);
        assert_eq!(m.read(0x8001), 2, "an address that is not frozen is left alone");
        list.toggle_frozen(0);
        assert_eq!(list.frozen_count(), 0);
        m.write(0x8000, 1);
        list.apply_frozen(&mut m);
        assert_eq!(m.read(0x8000), 1);
    }

    #[test]
    fn remove_and_bad_indexes() {
        let mut list = PokeList::new();
        list.add(0x8000, 1, "").unwrap();
        list.remove(5);
        list.set_frozen(5, true);
        list.toggle_frozen(5);
        assert_eq!(list.entries.len(), 1);
        list.remove(0);
        assert!(list.entries.is_empty());
    }

    #[test]
    fn the_list_round_trips_through_text() {
        let mut list = PokeList::new();
        list.add(23404, 9, "LIVES").unwrap();
        list.add(23611, 255, "").unwrap();
        list.add(40000, 0, "TWO WORDS").unwrap();
        list.set_frozen(0, true);
        list.set_frozen(2, true);
        let text = list.to_text();
        assert!(text.contains("23404 9 F LIVES\n"));
        assert!(text.contains("23611 255 -\n"));
        let back = PokeList::from_text(&text).unwrap();
        assert_eq!(back.entries, list.entries);
    }

    #[test]
    fn text_may_use_hex_comments_and_blank_lines() {
        let text = "# my pokes\n\n$5B6C $09 F LIVES\n  24000   10   -  \n";
        let list = PokeList::from_text(text).unwrap();
        assert_eq!(list.entries.len(), 2);
        assert_eq!(list.entries[0], Poke { addr: 0x5B6C, value: 9, note: "LIVES".into(), frozen: true });
        assert_eq!(list.entries[1].addr, 24000);
        assert_eq!(list.entries[1].note, "");
    }

    #[test]
    fn bad_lines_name_the_line() {
        for (text, expect) in [
            ("x 1 F", "LINE 1: BAD ADDRESS"),
            ("# c\n24000", "LINE 2: BAD VALUE"),
            ("24000 1", "LINE 1: MISSING F OR -"),
            ("24000 1 X", "LINE 1: EXPECTED F OR -"),
            ("70000 1 F", "LINE 1: ADDRESS OVER 65535"),
            ("24000 300 F", "LINE 1: VALUE OVER 255"),
            ("100 1 F", "LINE 1: ADDRESS IN THE ROM"),
        ] {
            assert_eq!(PokeList::from_text(text).err().as_deref(), Some(expect), "{:?}", text);
        }
    }
}
