//! The value search of the memory monitor.
//!
//! The search keeps a list of addresses (hits). Each hit remembers the value
//! it had at the last search step. A step keeps only the hits that pass a test,
//! then stores the new value. "Changed", "up" and "down" compare with that
//! stored value, so every step compares with the step before it.
//!
//! The search covers 0x5B00 to 0xFFFF. The screen area (0x4000 to 0x5AFF)
//! changes all the time and would flood the results.

use crate::emulator::Memory;

pub const FIRST_ADDR: u32 = 0x5B00;
pub const LAST_ADDR: u32 = 0xFFFF;
/// The longest run of digits for a one-digit-per-byte search
const MAX_DIGITS: usize = 8;

/// How the bytes in memory make a number
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One byte
    U8,
    /// Two bytes, low byte first
    U16,
    /// Packed BCD: two digits per byte. Two bytes (low byte first) hold four digits.
    Bcd,
    /// One decimal digit (0 to 9) per byte, most significant digit first
    BcdDigits,
}

/// What a search step keeps
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Test {
    Equal(u32),
    NotEqual(u32),
    Greater(u32),
    Less(u32),
    /// Different from the value at the last step
    Changed,
    Same,
    Up,
    Down,
    /// Went up or down by exactly this much since the last step
    DiffBy(u32),
}

/// One address of the result list, with its value at the last step
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub addr: u16,
    pub prev: u32,
}

/// Read a number from text: decimal, or hex after a `$`
pub fn parse_number(text: &str) -> Option<u32> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('$') {
        if hex.is_empty() || hex.len() > 8 {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    } else {
        if text.is_empty() || text.len() > 10 {
            return None;
        }
        text.parse::<u32>().ok()
    }
}

fn bcd_to_number(byte: u8) -> Option<u32> {
    let (hi, lo) = (byte >> 4, byte & 15);
    if hi > 9 || lo > 9 {
        None
    } else {
        Some(hi as u32 * 10 + lo as u32)
    }
}

fn number_to_bcd(n: u32) -> u8 {
    (((n / 10) % 10) as u8) << 4 | (n % 10) as u8
}

/// Read a value of a kind and width at an address. None when the bytes are not
/// a valid BCD number.
pub fn read_value(mem: &Memory, addr: u16, kind: Kind, width: usize) -> Option<u32> {
    let byte = |i: usize| mem.read(addr.wrapping_add(i as u16));
    match kind {
        Kind::U8 => Some(byte(0) as u32),
        Kind::U16 => Some(byte(0) as u32 | (byte(1) as u32) << 8),
        Kind::Bcd => {
            let lo = bcd_to_number(byte(0))?;
            if width >= 2 {
                Some(bcd_to_number(byte(1))? * 100 + lo)
            } else {
                Some(lo)
            }
        }
        Kind::BcdDigits => {
            let mut n = 0u32;
            for i in 0..width {
                let d = byte(i);
                if d > 9 {
                    return None;
                }
                n = n * 10 + d as u32;
            }
            Some(n)
        }
    }
}

/// The bytes that hold a value, to write into memory
pub fn encode_value(value: u32, kind: Kind, width: usize) -> Vec<u8> {
    match kind {
        Kind::U8 => vec![value as u8],
        Kind::U16 => vec![value as u8, (value >> 8) as u8],
        Kind::Bcd => {
            if width >= 2 {
                vec![number_to_bcd(value % 100), number_to_bcd(value / 100 % 100)]
            } else {
                vec![number_to_bcd(value % 100)]
            }
        }
        Kind::BcdDigits => {
            let mut digits = Vec::with_capacity(width);
            let mut v = value;
            for _ in 0..width {
                digits.push((v % 10) as u8);
                v /= 10;
            }
            digits.reverse();
            digits
        }
    }
}

/// Turn typed text into a value and the number of bytes it takes.
/// BCD takes one byte for one or two digits and two bytes for three or four.
pub fn parse_value(text: &str, kind: Kind) -> Result<(u32, usize), &'static str> {
    match kind {
        Kind::U8 => match parse_number(text) {
            Some(v) if v <= 255 => Ok((v, 1)),
            Some(_) => Err("MAX 255 FOR 8 BIT"),
            None => Err("TYPE A NUMBER"),
        },
        Kind::U16 => match parse_number(text) {
            Some(v) if v <= 65535 => Ok((v, 2)),
            Some(_) => Err("MAX 65535 FOR 16 BIT"),
            None => Err("TYPE A NUMBER"),
        },
        Kind::Bcd | Kind::BcdDigits => {
            let digits = text.trim();
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err("BCD NEEDS DECIMAL DIGITS");
            }
            let value: u32 = digits.parse().map_err(|_| "TOO MANY DIGITS")?;
            // Leading zeros count as digits for the one-digit-per-byte kind
            let count = digits.len();
            if kind == Kind::BcdDigits {
                if count > MAX_DIGITS {
                    return Err("MAX 8 DIGITS");
                }
                Ok((value, count))
            } else if count <= 2 {
                Ok((value, 1))
            } else if count <= 4 {
                Ok((value, 2))
            } else {
                Err("MAX 4 DIGITS FOR BCD")
            }
        }
    }
}

fn passes(test: Test, now: u32, prev: u32) -> bool {
    match test {
        Test::Equal(v) => now == v,
        Test::NotEqual(v) => now != v,
        Test::Greater(v) => now > v,
        Test::Less(v) => now < v,
        Test::Changed => now != prev,
        Test::Same => now == prev,
        Test::Up => now > prev,
        Test::Down => now < prev,
        Test::DiffBy(n) => now.abs_diff(prev) == n,
    }
}

/// The result list of a search
#[derive(Default)]
pub struct Search {
    hits: Option<Vec<Hit>>,
    kind: Option<Kind>,
    width: usize,
}

impl Search {
    pub fn new() -> Search {
        Search::default()
    }

    /// True after `start` and before `clear`
    pub fn is_active(&self) -> bool {
        self.hits.is_some()
    }

    pub fn clear(&mut self) {
        self.hits = None;
        self.kind = None;
    }

    pub fn kind(&self) -> Option<Kind> {
        self.kind
    }

    /// Bytes of one value
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn hits(&self) -> &[Hit] {
        self.hits.as_deref().unwrap_or(&[])
    }

    pub fn count(&self) -> usize {
        self.hits().len()
    }

    /// Start a search: every address in range that holds a valid value is a hit.
    /// Its value now is the value to compare with at the next step.
    pub fn start(&mut self, mem: &Memory, kind: Kind, width: usize) {
        let width = match kind {
            Kind::U8 => 1,
            Kind::U16 => 2,
            Kind::Bcd => width.clamp(1, 2),
            Kind::BcdDigits => width.clamp(1, MAX_DIGITS),
        };
        let last = LAST_ADDR + 1 - width as u32;
        let mut hits = Vec::new();
        for addr in FIRST_ADDR..=last {
            if let Some(prev) = read_value(mem, addr as u16, kind, width) {
                hits.push(Hit { addr: addr as u16, prev });
            }
        }
        self.hits = Some(hits);
        self.kind = Some(kind);
        self.width = width;
    }

    /// Keep the hits that pass a test, and store their value for the next step.
    /// Returns the number of hits left.
    pub fn filter(&mut self, mem: &Memory, test: Test) -> Result<usize, &'static str> {
        let (Some(hits), Some(kind)) = (self.hits.as_mut(), self.kind) else {
            return Err("PRESS NEW FIRST");
        };
        let width = self.width;
        hits.retain_mut(|hit| match read_value(mem, hit.addr, kind, width) {
            Some(now) if passes(test, now, hit.prev) => {
                hit.prev = now;
                true
            }
            _ => false,
        });
        Ok(hits.len())
    }

    /// The value of a hit now, read live from memory
    pub fn live_value(&self, mem: &Memory, addr: u16) -> Option<u32> {
        read_value(mem, addr, self.kind?, self.width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Memory {
        Memory::new()
    }

    fn addrs(s: &Search) -> Vec<u16> {
        s.hits().iter().map(|h| h.addr).collect()
    }

    #[test]
    fn numbers_are_decimal_or_dollar_hex() {
        assert_eq!(parse_number("42"), Some(42));
        assert_eq!(parse_number(" 42 "), Some(42));
        assert_eq!(parse_number("$2A"), Some(42));
        assert_eq!(parse_number("$"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("4x"), None);
        assert_eq!(parse_number("-1"), None);
    }

    #[test]
    fn typed_values_have_a_width() {
        assert_eq!(parse_value("200", Kind::U8), Ok((200, 1)));
        assert!(parse_value("256", Kind::U8).is_err());
        assert_eq!(parse_value("$FFFF", Kind::U16), Ok((65535, 2)));
        assert!(parse_value("65536", Kind::U16).is_err());
        assert_eq!(parse_value("25", Kind::Bcd), Ok((25, 1)));
        assert_eq!(parse_value("125", Kind::Bcd), Ok((125, 2)));
        assert_eq!(parse_value("9999", Kind::Bcd), Ok((9999, 2)));
        assert!(parse_value("12345", Kind::Bcd).is_err());
        assert!(parse_value("$25", Kind::Bcd).is_err());
        assert_eq!(parse_value("007", Kind::BcdDigits), Ok((7, 3)));
        assert!(parse_value("123456789", Kind::BcdDigits).is_err());
    }

    #[test]
    fn values_round_trip_through_bytes() {
        let mut m = mem();
        for (kind, width, value) in [
            (Kind::U8, 1, 200),
            (Kind::U16, 2, 51234),
            (Kind::Bcd, 1, 59),
            (Kind::Bcd, 2, 4321),
            (Kind::BcdDigits, 3, 105),
            (Kind::BcdDigits, 4, 7),
        ] {
            for (i, b) in encode_value(value, kind, width).iter().enumerate() {
                m.write(0x8000 + i as u16, *b);
            }
            assert_eq!(read_value(&m, 0x8000, kind, width), Some(value), "{:?}", kind);
        }
        // Packed BCD stores 59 as the byte 0x59, 4321 low byte first as 0x21 0x43
        assert_eq!(encode_value(59, Kind::Bcd, 1), vec![0x59]);
        assert_eq!(encode_value(4321, Kind::Bcd, 2), vec![0x21, 0x43]);
        // 16-bit is low byte first
        assert_eq!(encode_value(0x1234, Kind::U16, 2), vec![0x34, 0x12]);
        // Digits, most significant first
        assert_eq!(encode_value(105, Kind::BcdDigits, 3), vec![1, 0, 5]);
    }

    #[test]
    fn bytes_that_are_not_bcd_do_not_read() {
        let mut m = mem();
        m.write(0x8000, 0x1A);
        m.write(0x8001, 12);
        assert_eq!(read_value(&m, 0x8000, Kind::Bcd, 1), None);
        assert_eq!(read_value(&m, 0x8001, Kind::BcdDigits, 1), None);
    }

    #[test]
    fn exact_search_keeps_matching_addresses_in_range() {
        let mut m = mem();
        m.write(0x6000, 3);
        m.write(0x7000, 3);
        m.write(0x5000, 3); // the screen area is not searched
        m.write(0x2000, 3); // ROM
        let mut s = Search::new();
        assert_eq!(s.filter(&m, Test::Equal(3)), Err("PRESS NEW FIRST"));
        s.start(&m, Kind::U8, 1);
        assert_eq!(s.filter(&m, Test::Equal(3)), Ok(2));
        assert_eq!(addrs(&s), vec![0x6000, 0x7000]);
        // The value changes in the game, the search narrows down
        m.write(0x7000, 2);
        assert_eq!(s.filter(&m, Test::Equal(2)), Ok(1));
        assert_eq!(addrs(&s), vec![0x7000]);
    }

    #[test]
    fn the_search_covers_5b00_to_ffff() {
        let mut m = mem();
        m.write(0x5AFF, 9);
        m.write(0x5B00, 9);
        m.write(0xFFFF, 9);
        let mut s = Search::new();
        s.start(&m, Kind::U8, 1);
        assert_eq!(s.count(), 0x10000 - 0x5B00);
        assert_eq!(s.filter(&m, Test::Equal(9)), Ok(2));
        assert_eq!(addrs(&s), vec![0x5B00, 0xFFFF]);
    }

    #[test]
    fn unknown_value_steps_compare_with_the_last_step() {
        let mut m = mem();
        m.write(0x6000, 5);
        m.write(0x6001, 5);
        m.write(0x6002, 5);
        let mut s = Search::new();
        s.start(&m, Kind::U8, 1);
        m.write(0x6000, 4); // down
        m.write(0x6001, 6); // up
        assert_eq!(s.filter(&m, Test::Changed).unwrap(), 2);
        assert_eq!(addrs(&s), vec![0x6000, 0x6001]);
        m.write(0x6001, 7);
        // Compared with the last step: 0x6000 stayed at 4, 0x6001 went 6 to 7
        assert_eq!(s.filter(&m, Test::Up), Ok(1));
        assert_eq!(addrs(&s), vec![0x6001]);
        assert_eq!(s.hits()[0].prev, 7);
        assert_eq!(s.filter(&m, Test::Same), Ok(1));
        assert_eq!(s.filter(&m, Test::Down), Ok(0));
    }

    #[test]
    fn diff_by_n_goes_either_way() {
        let mut m = mem();
        m.write(0x6000, 5);
        m.write(0x6001, 5);
        m.write(0x6002, 5);
        m.write(0x6003, 5);
        let mut s = Search::new();
        s.start(&m, Kind::U8, 1);
        m.write(0x6000, 4); // down by 1
        m.write(0x6001, 6); // up by 1
        m.write(0x6002, 8); // up by 3
        // 0x6003 stays
        assert_eq!(s.filter(&m, Test::DiffBy(1)), Ok(2));
        assert_eq!(addrs(&s), vec![0x6000, 0x6001]);
    }

    #[test]
    fn compare_tests() {
        let mut m = mem();
        for (i, v) in [1u8, 5, 9].iter().enumerate() {
            m.write(0x6000 + i as u16, *v);
        }
        let run = |test| {
            let mut s = Search::new();
            s.start(&m, Kind::U8, 1);
            s.filter(&m, Test::Equal(1)).ok();
            s.start(&m, Kind::U8, 1);
            let mut s2 = Search::new();
            s2.start(&m, Kind::U8, 1);
            s2.filter(&m, test).unwrap();
            s2.hits().iter().filter(|h| (0x6000..0x6003).contains(&h.addr)).count()
        };
        assert_eq!(run(Test::Greater(4)), 2);
        assert_eq!(run(Test::Less(5)), 1);
        assert_eq!(run(Test::NotEqual(5)), 2);
        assert_eq!(run(Test::Equal(5)), 1);
    }

    #[test]
    fn sixteen_bit_search_reads_low_byte_first() {
        let mut m = mem();
        m.write(0x7000, 0x34);
        m.write(0x7001, 0x12);
        let mut s = Search::new();
        s.start(&m, Kind::U16, 2);
        assert_eq!(s.width(), 2);
        assert_eq!(s.filter(&m, Test::Equal(0x1234)), Ok(1));
        assert_eq!(addrs(&s), vec![0x7000]);
        assert_eq!(s.live_value(&m, 0x7000), Some(0x1234));
        // The last address cannot start a 16-bit value
        let mut m2 = mem();
        m2.write(0xFFFF, 1);
        let mut s2 = Search::new();
        s2.start(&m2, Kind::U16, 2);
        assert_eq!(s2.hits().last().unwrap().addr, 0xFFFE);
    }

    #[test]
    fn bcd_search_finds_packed_digits() {
        let mut m = mem();
        m.write(0x7000, 0x25);
        m.write(0x7100, 0x21);
        m.write(0x7101, 0x43);
        let mut one = Search::new();
        one.start(&m, Kind::Bcd, 1);
        assert_eq!(one.filter(&m, Test::Equal(25)), Ok(1));
        assert_eq!(addrs(&one), vec![0x7000]);
        let mut two = Search::new();
        two.start(&m, Kind::Bcd, 2);
        assert_eq!(two.filter(&m, Test::Equal(4321)), Ok(1));
        assert_eq!(addrs(&two), vec![0x7100]);
    }

    #[test]
    fn digit_search_finds_a_run_of_digits() {
        let mut m = mem();
        for (i, d) in [1u8, 2, 5].iter().enumerate() {
            m.write(0x7000 + i as u16, *d);
        }
        let mut s = Search::new();
        s.start(&m, Kind::BcdDigits, 3);
        assert_eq!(s.filter(&m, Test::Equal(125)), Ok(1));
        assert_eq!(addrs(&s), vec![0x7000]);
        // The score goes up by 5 in the game
        m.write(0x7002, 0);
        m.write(0x7001, 3);
        assert_eq!(s.filter(&m, Test::Up), Ok(1));
    }

    #[test]
    fn clear_forgets_the_search() {
        let m = mem();
        let mut s = Search::new();
        s.start(&m, Kind::U8, 1);
        assert!(s.is_active());
        s.clear();
        assert!(!s.is_active());
        assert_eq!(s.count(), 0);
        assert_eq!(s.live_value(&m, 0x6000), None);
    }
}
