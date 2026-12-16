//! On-screen display (HUD) drawn over the emulator window.
//!
//! This module has no SDL code. The HUD draws into a plain RGBA pixel buffer
//! (`Overlay`). The front end uploads that buffer as a texture and blends it
//! over the picture, so the HUD never appears in captures.
//!
//! The text uses the glyphs of the Spectrum ROM: characters 32 to 127 are
//! stored as 8x8 bitmaps at 0x3D00.

use crate::bus::BusEvent;
use crate::tape::Tape;
use std::collections::VecDeque;
use std::path::Path;

/// Address of the character set in the 48K ROM (character 32 is first)
const ROM_FONT_ADDR: usize = 0x3D00;
const FIRST_CHAR: u8 = 32;
const GLYPH_COUNT: usize = 96;
/// Height of the HUD text before scaling
const GLYPH_SIZE: usize = 8;

/// Frames a toast stays on screen (2 seconds at 50 Hz)
const TOAST_FRAMES: u32 = 100;
/// Frames at the end of a toast in which it fades out
const FADE_FRAMES: u32 = 25;
/// Most toasts shown at one time. Older toasts are dropped first.
const MAX_TOASTS: usize = 4;
/// Distance of the text from the window edge, in glyph pixels
const MARGIN: usize = 2;
/// How much the level meter falls each frame
const LEVEL_DECAY: f32 = 0.9;

const TEXT_COLOR: [u8; 3] = [255, 255, 255];
const BACK_COLOR: [u8; 3] = [0, 0, 0];
const BACK_ALPHA: u8 = 160;
const METER_COLOR: [u8; 3] = [0, 220, 0];

/// The 8x8 bitmaps of the printable characters
#[derive(Clone)]
pub struct Font {
    glyphs: [[u8; GLYPH_SIZE]; GLYPH_COUNT],
}

impl Font {
    /// Copy the character set out of a 48K ROM image. A ROM that is too short
    /// gives blank glyphs for the characters it does not hold.
    pub fn from_rom(rom: &[u8]) -> Font {
        let mut glyphs = [[0u8; GLYPH_SIZE]; GLYPH_COUNT];
        for (i, glyph) in glyphs.iter_mut().enumerate() {
            let start = ROM_FONT_ADDR + i * GLYPH_SIZE;
            if let Some(bytes) = rom.get(start..start + GLYPH_SIZE) {
                glyph.copy_from_slice(bytes);
            }
        }
        Font { glyphs }
    }

    /// The bitmap of a character. A character the ROM has no glyph for shows as `?`.
    pub fn glyph(&self, c: char) -> &[u8; GLYPH_SIZE] {
        let code = if c.is_ascii() && (c as u8) >= FIRST_CHAR && (c as u8) < FIRST_CHAR + GLYPH_COUNT as u8 {
            c as u8
        } else {
            b'?'
        };
        &self.glyphs[(code - FIRST_CHAR) as usize]
    }
}

/// An RGBA pixel buffer (bytes in the order R, G, B, A)
pub struct Overlay {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Overlay {
    pub fn new(width: usize, height: usize) -> Overlay {
        Overlay { width, height, pixels: vec![0; width * height * 4] }
    }

    /// Make every pixel transparent
    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// The RGBA value of a pixel, or None outside the buffer
    pub fn pixel(&self, x: usize, y: usize) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y * self.width + x) * 4;
        Some([self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]])
    }

    /// Set a rectangle to one colour. The part outside the buffer is cut off.
    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, rgba: [u8; 4]) {
        let x_end = (x + w).min(self.width);
        let y_end = (y + h).min(self.height);
        for py in y..y_end {
            for px in x..x_end {
                let i = (py * self.width + px) * 4;
                self.pixels[i..i + 4].copy_from_slice(&rgba);
            }
        }
    }

    /// Draw text with its top-left corner at (x, y), on a dark box. Each glyph pixel
    /// is `scale` by `scale` pixels. Returns the width of the text in pixels.
    pub fn draw_text(&mut self, font: &Font, x: usize, y: usize, scale: usize, text: &str, alpha: u8) -> usize {
        let chars = text.chars().count();
        let cell = GLYPH_SIZE * scale;
        let width = chars * cell;
        // One glyph pixel of padding around the text
        let pad = scale;
        self.fill_rect(
            x.saturating_sub(pad),
            y.saturating_sub(pad),
            width + 2 * pad,
            cell + 2 * pad,
            [BACK_COLOR[0], BACK_COLOR[1], BACK_COLOR[2], scale_alpha(BACK_ALPHA, alpha)],
        );
        let color = [TEXT_COLOR[0], TEXT_COLOR[1], TEXT_COLOR[2], alpha];
        for (n, c) in text.chars().enumerate() {
            let glyph = font.glyph(c);
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..GLYPH_SIZE {
                    if bits & (0x80 >> col) != 0 {
                        self.fill_rect(x + n * cell + col * scale, y + row * scale, scale, scale, color);
                    }
                }
            }
        }
        width
    }
}

fn scale_alpha(alpha: u8, factor: u8) -> u8 {
    (alpha as u32 * factor as u32 / 255) as u8
}

/// Text size for a window: a whole number of glyph pixels, at least 1
pub fn scale_for_height(window_height: usize) -> usize {
    (window_height / 288).max(1)
}

/// Cut a text to at most `max_chars` characters. A cut text ends in "..".
pub fn fit_text(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars <= 2 {
        return text.chars().take(max_chars).collect();
    }
    let mut cut: String = text.chars().take(max_chars - 2).collect();
    cut.push_str("..");
    cut
}

/// The file name of a path, for messages
pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

struct Toast {
    text: String,
    frames_left: u32,
}

/// What the HUD knows about the tape
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapeStatus {
    pub playing: bool,
    pub finished: bool,
    pub started: usize,
    pub total: usize,
    pub fast_load: bool,
}

impl TapeStatus {
    pub fn of(tape: &Tape, fast_load: bool) -> TapeStatus {
        TapeStatus {
            playing: tape.is_playing(),
            finished: tape.is_finished(),
            started: tape.blocks_started(),
            total: tape.block_count(),
            fast_load,
        }
    }

    /// The text for the status line
    pub fn text(&self) -> String {
        let state = if self.finished {
            "DONE"
        } else if self.playing {
            "PLAYING"
        } else {
            "STOPPED"
        };
        let fast = if self.fast_load { " FAST" } else { "" };
        format!("TAPE {} {}/{}{}", state, self.started, self.total, fast)
    }
}

/// The state of the on-screen display
pub struct Hud {
    font: Font,
    visible: bool,
    fps: u32,
    tape: Option<TapeStatus>,
    /// Audio peak level, 0.0 to 1.0, with a slow fall
    level: f32,
    toasts: VecDeque<Toast>,
}

impl Hud {
    /// A HUD that is visible. `rom` is the ROM image that holds the glyphs.
    pub fn new(rom: &[u8]) -> Hud {
        Hud {
            font: Font::from_rom(rom),
            visible: true,
            fps: 0,
            tape: None,
            level: 0.0,
            toasts: VecDeque::new(),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Show or hide the HUD. The change itself shows a toast, even when the HUD is hidden.
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        let text = if self.visible { "HUD ON" } else { "HUD OFF" };
        self.add_toast(text.to_string());
    }

    pub fn set_fps(&mut self, fps: u32) {
        self.fps = fps;
    }

    pub fn set_tape(&mut self, tape: Option<TapeStatus>) {
        self.tape = tape;
    }

    /// Give the loudest sample of the last frame. The meter rises at once and falls slowly.
    pub fn set_peak(&mut self, peak: u16) {
        let now = peak as f32 / 32768.0;
        self.level = now.max(self.level * LEVEL_DECAY).min(1.0);
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Show a message for about 2 seconds. While the HUD is hidden, it is dropped.
    pub fn push_toast(&mut self, text: &str) {
        if self.visible {
            self.add_toast(text.to_string());
        }
    }

    fn add_toast(&mut self, text: String) {
        self.toasts.push_back(Toast { text, frames_left: TOAST_FRAMES });
        while self.toasts.len() > MAX_TOASTS {
            self.toasts.pop_front();
        }
    }

    /// Turn a bus event into a toast
    pub fn on_event(&mut self, event: BusEvent) {
        match event {
            BusEvent::TapeStarted => self.push_toast("Tape started"),
            BusEvent::TapeFinished => self.push_toast("Tape finished"),
            BusEvent::BlockLoaded(n) => self.push_toast(&format!("Block {} loaded", n)),
        }
    }

    /// Call once per emulated frame (at 50 Hz): toasts get older
    pub fn tick(&mut self) {
        for toast in &mut self.toasts {
            toast.frames_left = toast.frames_left.saturating_sub(1);
        }
        self.toasts.retain(|t| t.frames_left > 0);
    }

    /// True when `render` draws something: the HUD is visible or a toast is on screen
    pub fn is_active(&self) -> bool {
        self.visible || !self.toasts.is_empty()
    }

    /// Number of toasts on screen
    pub fn toast_count(&self) -> usize {
        self.toasts.len()
    }

    /// Draw the HUD into a cleared overlay. A hidden HUD draws only the toast
    /// that reports the change.
    pub fn render(&self, overlay: &mut Overlay) {
        overlay.clear();
        let scale = scale_for_height(overlay.height);
        let cell = GLYPH_SIZE * scale;
        let margin = MARGIN * scale;
        let max_chars = (overlay.width.saturating_sub(2 * margin) / cell).max(1);

        if self.visible {
            let mut y = margin;
            let line = cell + 2 * scale;
            overlay.draw_text(&self.font, margin, y, scale, &fit_text(&format!("FPS {}", self.fps), max_chars), 255);
            y += line;
            if let Some(tape) = &self.tape {
                overlay.draw_text(&self.font, margin, y, scale, &fit_text(&tape.text(), max_chars), 255);
                y += line;
            }
            self.draw_meter(overlay, margin, y, scale, max_chars);
        }

        // Toasts: newest at the bottom, centred
        let mut y = overlay.height.saturating_sub(margin + cell + scale);
        for toast in self.toasts.iter().rev() {
            let text = fit_text(&toast.text, max_chars);
            let width = text.chars().count() * cell;
            let x = overlay.width.saturating_sub(width) / 2;
            let alpha = if toast.frames_left >= FADE_FRAMES {
                255
            } else {
                (255 * toast.frames_left / FADE_FRAMES) as u8
            };
            overlay.draw_text(&self.font, x, y, scale, &text, alpha);
            y = y.saturating_sub(cell + 3 * scale);
        }
    }

    /// "VOL" and a bar as long as the audio level
    fn draw_meter(&self, overlay: &mut Overlay, x: usize, y: usize, scale: usize, max_chars: usize) {
        const LABEL: &str = "VOL ";
        const BAR_CHARS: usize = 10;
        if max_chars < LABEL.len() + BAR_CHARS {
            return;
        }
        let cell = GLYPH_SIZE * scale;
        let label_w = overlay.draw_text(&self.font, x, y, scale, LABEL, 255);
        // The bar sits on its own dark box, so the empty part of the bar is visible
        let bar_x = x + label_w;
        let bar_w = BAR_CHARS * cell;
        overlay.fill_rect(bar_x, y.saturating_sub(scale), bar_w + scale, cell + 2 * scale, [BACK_COLOR[0], BACK_COLOR[1], BACK_COLOR[2], BACK_ALPHA]);
        let filled = (bar_w as f32 * self.level).round() as usize;
        overlay.fill_rect(bar_x, y, filled, cell, [METER_COLOR[0], METER_COLOR[1], METER_COLOR[2], 255]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake ROM whose font has a solid block for `A` (code 65) and nothing else
    fn fake_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x4000];
        let a = ROM_FONT_ADDR + (b'A' - FIRST_CHAR) as usize * GLYPH_SIZE;
        rom[a..a + GLYPH_SIZE].fill(0xFF);
        // `?` is a single pixel at the top-left
        let q = ROM_FONT_ADDR + (b'?' - FIRST_CHAR) as usize * GLYPH_SIZE;
        rom[q] = 0x80;
        rom
    }

    fn any_pixel(overlay: &Overlay) -> bool {
        overlay.pixels.iter().any(|&b| b != 0)
    }

    #[test]
    fn the_font_is_read_from_the_rom_at_3d00() {
        let font = Font::from_rom(&fake_rom());
        assert_eq!(font.glyph('A'), &[0xFF; 8]);
        assert_eq!(font.glyph('B'), &[0; 8]);
    }

    #[test]
    fn a_short_rom_gives_blank_glyphs() {
        let font = Font::from_rom(&[0u8; 100]);
        assert_eq!(font.glyph('A'), &[0; 8]);
    }

    #[test]
    fn a_character_without_a_glyph_shows_as_a_question_mark() {
        let font = Font::from_rom(&fake_rom());
        assert_eq!(font.glyph('é'), font.glyph('?'));
        assert_eq!(font.glyph('\n'), font.glyph('?'));
    }

    #[test]
    fn draw_text_scales_glyph_pixels_and_returns_the_width() {
        let font = Font::from_rom(&fake_rom());
        let mut o = Overlay::new(64, 64);
        let w = o.draw_text(&font, 8, 8, 2, "A", 255);
        assert_eq!(w, 16);
        // The whole 16x16 cell is text colour
        assert_eq!(o.pixel(8, 8), Some([255, 255, 255, 255]));
        assert_eq!(o.pixel(23, 23), Some([255, 255, 255, 255]));
        // The padding is the dark box
        assert_eq!(o.pixel(7, 8), Some([0, 0, 0, BACK_ALPHA]));
        // Outside the box nothing is drawn
        assert_eq!(o.pixel(5, 8), Some([0, 0, 0, 0]));
    }

    #[test]
    fn drawing_near_the_edge_does_not_panic() {
        let font = Font::from_rom(&fake_rom());
        let mut o = Overlay::new(20, 20);
        o.draw_text(&font, 15, 15, 3, "AAAA", 255);
        o.fill_rect(100, 100, 5, 5, [1, 2, 3, 4]);
        assert_eq!(o.pixel(20, 0), None);
    }

    #[test]
    fn text_size_follows_the_window_height() {
        assert_eq!(scale_for_height(100), 1);
        assert_eq!(scale_for_height(576), 2);
        assert_eq!(scale_for_height(1152), 4);
        assert_eq!(scale_for_height(0), 1);
    }

    #[test]
    fn long_text_is_cut_with_two_dots() {
        assert_eq!(fit_text("hello", 5), "hello");
        assert_eq!(fit_text("hello world", 8), "hello ..");
        assert_eq!(fit_text("hello", 2), "he");
        assert_eq!(fit_text("hello", 0), "");
    }

    #[test]
    fn file_name_drops_the_folders() {
        assert_eq!(file_name("games/R-TYPE3.TAP"), "R-TYPE3.TAP");
        assert_eq!(file_name("dizzy5.z80"), "dizzy5.z80");
    }

    #[test]
    fn tape_status_text() {
        let mut s = TapeStatus { playing: true, finished: false, started: 3, total: 12, fast_load: false };
        assert_eq!(s.text(), "TAPE PLAYING 3/12");
        s.playing = false;
        s.fast_load = true;
        assert_eq!(s.text(), "TAPE STOPPED 3/12 FAST");
        s.finished = true;
        assert_eq!(s.text(), "TAPE DONE 3/12 FAST");
    }

    #[test]
    fn the_meter_rises_at_once_and_falls_slowly() {
        let mut hud = Hud::new(&fake_rom());
        hud.set_peak(16384);
        assert!((hud.level() - 0.5).abs() < 1e-6);
        hud.set_peak(0);
        assert!((hud.level() - 0.45).abs() < 1e-6);
        hud.set_peak(65535);
        assert_eq!(hud.level(), 1.0);
    }

    #[test]
    fn toasts_last_two_seconds_and_at_most_four_show() {
        let mut hud = Hud::new(&fake_rom());
        hud.push_toast("one");
        for _ in 0..TOAST_FRAMES - 1 {
            hud.tick();
        }
        assert_eq!(hud.toast_count(), 1);
        hud.tick();
        assert_eq!(hud.toast_count(), 0);
        for i in 0..6 {
            hud.push_toast(&format!("t{}", i));
        }
        assert_eq!(hud.toast_count(), MAX_TOASTS);
    }

    #[test]
    fn events_become_toasts() {
        let mut hud = Hud::new(&fake_rom());
        hud.on_event(BusEvent::TapeStarted);
        hud.on_event(BusEvent::BlockLoaded(3));
        assert_eq!(hud.toast_count(), 2);
        assert_eq!(hud.toasts[1].text, "Block 3 loaded");
    }

    #[test]
    fn a_hidden_hud_drops_toasts_but_shows_the_toggle_message() {
        let mut hud = Hud::new(&fake_rom());
        hud.toggle();
        assert!(!hud.is_visible());
        assert_eq!(hud.toast_count(), 1); // "HUD OFF"
        hud.push_toast("ignored");
        hud.on_event(BusEvent::TapeFinished);
        assert_eq!(hud.toast_count(), 1);

        let mut o = Overlay::new(704, 576);
        hud.render(&mut o);
        assert!(any_pixel(&o), "the HUD OFF toast is drawn");
        // The status area at the top-left stays empty
        assert_eq!(o.pixel(5, 5), Some([0, 0, 0, 0]));

        for _ in 0..TOAST_FRAMES {
            hud.tick();
        }
        hud.render(&mut o);
        assert!(!any_pixel(&o), "nothing is drawn once the toast is gone");

        hud.toggle();
        assert!(hud.is_visible());
        assert_eq!(hud.toast_count(), 1); // "HUD ON"
    }

    #[test]
    fn a_visible_hud_draws_status_in_the_top_left_corner() {
        let mut hud = Hud::new(&fake_rom());
        hud.set_fps(50);
        let mut o = Overlay::new(704, 576);
        hud.render(&mut o);
        // Dark box of the first line
        assert_eq!(o.pixel(4, 4), Some([0, 0, 0, BACK_ALPHA]));
        // Nothing in the middle of the window
        assert_eq!(o.pixel(352, 288), Some([0, 0, 0, 0]));
    }

    #[test]
    fn toasts_are_drawn_at_the_bottom_centre_and_fade_out() {
        let mut hud = Hud::new(&fake_rom());
        hud.push_toast("A");
        let mut o = Overlay::new(704, 576);
        hud.render(&mut o);
        // 2x scale: the glyph cell is 16 px wide. Centre x = 352, so the cell starts at 344.
        let bottom_y = 576 - (MARGIN * 2 + 16 + 2) + 1;
        assert_eq!(o.pixel(344, bottom_y), Some([255, 255, 255, 255]));
        assert_eq!(o.pixel(10, bottom_y), Some([0, 0, 0, 0]));

        // Near the end of its life the toast is see-through
        for _ in 0..TOAST_FRAMES - 10 {
            hud.tick();
        }
        hud.render(&mut o);
        let alpha = o.pixel(344, bottom_y).unwrap()[3];
        assert!(alpha > 0 && alpha < 255, "alpha was {}", alpha);
    }

    #[test]
    fn the_meter_bar_follows_the_level() {
        let mut hud = Hud::new(&fake_rom());
        hud.set_peak(32767);
        let mut o = Overlay::new(704, 576);
        hud.render(&mut o);
        let green = |o: &Overlay| {
            (0..704).filter(|&x| (0..100).any(|y| o.pixel(x, y) == Some([0, 220, 0, 255]))).count()
        };
        let full = green(&o);
        assert!(full > 100, "bar was {} px wide", full);

        let mut quiet = Hud::new(&fake_rom());
        quiet.set_peak(8192);
        quiet.render(&mut o);
        let quarter = green(&o);
        assert!(quarter * 3 < full * 2 && quarter > 0, "quarter {} full {}", quarter, full);
    }

    #[test]
    fn a_tiny_window_does_not_panic() {
        let mut hud = Hud::new(&fake_rom());
        hud.set_tape(Some(TapeStatus { playing: false, finished: false, started: 0, total: 1, fast_load: true }));
        hud.push_toast("A very long message that cannot fit in the window");
        for size in [(1, 1), (8, 8), (30, 20), (704, 576)] {
            let mut o = Overlay::new(size.0, size.1);
            hud.render(&mut o);
        }
    }
}
