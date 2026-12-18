//! Pixel font for the HUD: Pixeloid Sans, turned into bitmaps ahead of time.
//!
//! The glyph tables are made by `tools/gen_pixel_font.py`. The 18 px table is the
//! default. The `font12` and `font9` features use the 12 px and 9 px tables
//! (`font9` wins if both are on). 9 and 18 px keep every stroke one font pixel
//! wide. 12 px does not.
//! Drawing a glyph needs no font parser: it reads a few `u16` rows.
//! The font has the characters from space to `~`. Any other character shows as `?`.

#[cfg(feature = "font9")]
#[path = "pixel_font_data_9.rs"]
mod data;
#[cfg(all(feature = "font12", not(feature = "font9")))]
#[path = "pixel_font_data_12.rs"]
mod data;
#[cfg(not(any(feature = "font9", feature = "font12")))]
#[path = "pixel_font_data_18.rs"]
mod data;

pub use data::{FONT_SIZE, GLYPH_ROWS, LINE_HEIGHT, ROW_OFFSET};
use data::{ADVANCE, FIRST_CHAR, GLYPHS, GLYPH_COUNT};

fn index(c: char) -> usize {
    let code = c as u32;
    let first = FIRST_CHAR as u32;
    if (first..first + GLYPH_COUNT as u32).contains(&code) {
        (code - first) as usize
    } else {
        (b'?' as u32 - first) as usize
    }
}

/// The rows of a character, top row first. Bit 15 is the leftmost pixel.
pub fn glyph(c: char) -> &'static [u16; GLYPH_ROWS] {
    &GLYPHS[index(c)]
}

/// How far the pen moves after a character, in pixels
pub fn advance(c: char) -> usize {
    ADVANCE[index(c)] as usize
}

/// The width of a text in pixels, including the gap after the last character
pub fn text_width(text: &str) -> usize {
    text.chars().map(advance).sum()
}

/// Cut a text so that it is at most `max_width` pixels wide. A cut text ends in "..".
pub fn fit_width(text: &str, max_width: usize) -> String {
    if text_width(text) <= max_width {
        return text.to_string();
    }
    let dots = text_width("..");
    let mut cut = String::new();
    let mut width = 0;
    for c in text.chars() {
        let next = width + advance(c);
        if next + dots > max_width {
            break;
        }
        cut.push(c);
        width = next;
    }
    if width + dots <= max_width {
        cut.push_str("..");
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_space_has_no_ink_but_has_width() {
        assert!(glyph(' ').iter().all(|&r| r == 0));
        assert!(advance(' ') > 0);
    }

    #[test]
    fn letters_have_ink() {
        for c in "AZaz09/:.".chars() {
            assert!(glyph(c).iter().any(|&r| r != 0), "{:?} is blank", c);
        }
    }

    #[test]
    fn an_unknown_character_shows_as_a_question_mark() {
        assert_eq!(glyph('é'), glyph('?'));
        assert_eq!(glyph('\n'), glyph('?'));
        assert_eq!(advance('é'), advance('?'));
    }

    #[test]
    fn text_width_adds_the_advances() {
        assert_eq!(text_width(""), 0);
        assert_eq!(text_width("AB"), advance('A') + advance('B'));
    }

    #[test]
    fn long_text_is_cut_with_two_dots() {
        let full = text_width("TAPE PLAYING 3/12");
        assert_eq!(fit_width("TAPE PLAYING 3/12", full), "TAPE PLAYING 3/12");
        let cut = fit_width("TAPE PLAYING 3/12", 60);
        assert!(cut.ends_with(".."), "{:?}", cut);
        assert!(text_width(&cut) <= 60);
        assert!(cut.len() < "TAPE PLAYING 3/12".len());
    }

    #[test]
    fn a_tiny_width_gives_a_short_or_empty_text() {
        assert_eq!(fit_width("hello", 0), "");
        assert!(text_width(&fit_width("hello", 3)) <= 3);
    }

    #[test]
    fn a_glyph_is_not_much_wider_than_its_advance() {
        // The ink may touch the gap after the character, but not run far past it
        for code in 32u8..127 {
            let c = code as char;
            let ink_right = glyph(c).iter().map(|&r| 16 - r.trailing_zeros() as usize).max().unwrap_or(0);
            let ink_right = if glyph(c).iter().all(|&r| r == 0) { 0 } else { ink_right };
            assert!(ink_right <= advance(c) + 1, "{:?}: ink {} px, advance {}", c, ink_right, advance(c));
        }
    }
}
