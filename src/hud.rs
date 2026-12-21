//! The HUD: a pixel-art CRT frame around the picture.
//!
//! This module has no SDL code. The frame, the volume meter and the two text
//! bays are drawn into a plain RGBA pixel buffer (`Overlay`) that is as big as
//! the window. The front end uploads the whole buffer once, then only the
//! regions that `Hud::update` reports as changed. It blends the buffer over the
//! picture, which shows through a transparent opening, so the HUD never appears
//! in captures.
//!
//! The left bay shows FPS and tape state. The right bay shows messages. The
//! meter on the right shows the volume. See `frame_art` for the layout and
//! `pixel_font` for the text.

use crate::bus::BusEvent;
use crate::frame_art::{self, GRID};
use crate::pixel_font;
use crate::tape::Tape;
use std::collections::VecDeque;
use std::path::Path;

pub use crate::frame_art::{WINDOW_H, WINDOW_W};

/// Frames a message stays in the bay (2 seconds at 50 Hz)
const TOAST_FRAMES: u32 = 100;
/// Frames at the end of a message in which it fades out
const FADE_FRAMES: u32 = 25;
/// How much the level meter falls each frame
const LEVEL_DECAY: f32 = 0.9;
/// Space between the bay border and the text, in window pixels
const BAY_PAD_X: i32 = 6;
const BAY_PAD_Y: i32 = 2;
/// Lines of text that fit in a bay
const BAY_LINES: usize = ((frame_art::LEFT_BAY.3 - frame_art::LEFT_BAY.1 - 2) as usize * GRID - BAY_PAD_Y as usize)
    / pixel_font::LINE_HEIGHT;
/// Most messages shown at one time. Older messages are dropped first.
const MAX_TOASTS: usize = BAY_LINES;

/// A rectangle in window pixels
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// The picture opening in the window
pub fn screen_region() -> Region {
    let (x, y, w, h) = frame_art::SCREEN_PX;
    Region { x, y, w, h }
}

/// The text area inside a bay (the bay border left out)
fn bay_inner(bay: (i32, i32, i32, i32)) -> Region {
    Region {
        x: (bay.0 + 1) as usize * GRID,
        y: (bay.1 + 1) as usize * GRID,
        w: (bay.2 - bay.0 - 2) as usize * GRID,
        h: (bay.3 - bay.1 - 2) as usize * GRID,
    }
}

fn meter_region() -> Region {
    let top = frame_art::meter_cell_top(frame_art::METER_CELLS - 1);
    let bottom = frame_art::meter_cell_top(0) + 2;
    Region {
        x: frame_art::METER_X0 as usize * GRID,
        y: top as usize * GRID,
        w: (frame_art::METER_X1 - frame_art::METER_X0) as usize * GRID,
        h: (bottom - top) as usize * GRID,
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

    /// Copy the rows of a region into one contiguous buffer, for a texture update
    pub fn region_bytes(&self, r: Region) -> Vec<u8> {
        let x_end = (r.x + r.w).min(self.width);
        let y_end = (r.y + r.h).min(self.height);
        let mut out = Vec::with_capacity(r.w * r.h * 4);
        for y in r.y.min(y_end)..y_end {
            let start = (y * self.width + r.x.min(x_end)) * 4;
            out.extend_from_slice(&self.pixels[start..start + (x_end - r.x.min(x_end)) * 4]);
        }
        out
    }

    /// Draw text with the top of its line at y. Only the ink is drawn, so what is
    /// behind the text shows. Parts outside the buffer are cut off.
    /// Returns the width of the text in pixels.
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, color: [u8; 4]) -> usize {
        let mut pen = x;
        for c in text.chars() {
            for (row, bits) in pixel_font::glyph(c).iter().enumerate() {
                let py = y + pixel_font::ROW_OFFSET + row as i32;
                if py < 0 || py as usize >= self.height {
                    continue;
                }
                for col in 0..16 {
                    if bits & (0x8000 >> col) == 0 {
                        continue;
                    }
                    let px = pen + col;
                    if px >= 0 && (px as usize) < self.width {
                        let i = (py as usize * self.width + px as usize) * 4;
                        self.pixels[i..i + 4].copy_from_slice(&color);
                    }
                }
            }
            pen += pixel_font::advance(c) as i32;
        }
        (pen - x).max(0) as usize
    }
}

/// Blend a colour toward a background. `alpha` 255 keeps the colour.
fn mix(color: [u8; 4], back: [u8; 4], alpha: u8) -> [u8; 4] {
    let a = alpha as u32;
    let blend = |f: u8, b: u8| ((f as u32 * a + b as u32 * (255 - a)) / 255) as u8;
    [blend(color[0], back[0]), blend(color[1], back[1]), blend(color[2], back[2]), 255]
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

/// What each changing part showed the last time it was drawn
#[derive(Default)]
struct Drawn {
    /// The frame starts with the left key not lit
    frozen: bool,
    cells: Option<usize>,
    left: Option<Vec<String>>,
    right: Option<Vec<(String, u8)>>,
}

/// The state of the on-screen display
pub struct Hud {
    overlay: Overlay,
    drawn: Drawn,
    fps: u32,
    tape: Option<TapeStatus>,
    /// True while the memory monitor holds an address frozen
    frozen: bool,
    /// Audio peak level, 0.0 to 1.0, with a slow fall
    level: f32,
    toasts: VecDeque<Toast>,
}

impl Hud {
    /// A HUD with its frame drawn. The overlay is `WINDOW_W` by `WINDOW_H`.
    pub fn new() -> Hud {
        let mut overlay = Overlay::new(WINDOW_W, WINDOW_H);
        frame_art::draw_frame(&mut overlay);
        Hud {
            overlay,
            drawn: Drawn::default(),
            fps: 0,
            tape: None,
            frozen: false,
            level: 0.0,
            toasts: VecDeque::new(),
        }
    }

    /// Tell the HUD whether any memory address is frozen. The left key of the
    /// frame is then lit and pressed.
    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// The pixels to show. Upload all of them once, then the regions from `update`.
    pub fn overlay(&self) -> &Overlay {
        &self.overlay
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

    /// Show a message for about 2 seconds
    pub fn push_toast(&mut self, text: &str) {
        self.toasts.push_back(Toast { text: text.to_string(), frames_left: TOAST_FRAMES });
        while self.toasts.len() > MAX_TOASTS {
            self.toasts.pop_front();
        }
    }

    /// Turn a bus event into a message
    pub fn on_event(&mut self, event: BusEvent) {
        match event {
            BusEvent::TapeStarted => self.push_toast("Tape started"),
            BusEvent::TapeFinished => self.push_toast("Tape finished"),
            BusEvent::BlockLoaded(n) => self.push_toast(&format!("Block {} loaded", n)),
        }
    }

    /// Call once per emulated frame (at 50 Hz): messages get older
    pub fn tick(&mut self) {
        for toast in &mut self.toasts {
            toast.frames_left = toast.frames_left.saturating_sub(1);
        }
        self.toasts.retain(|t| t.frames_left > 0);
    }

    /// Number of messages in the bay
    pub fn toast_count(&self) -> usize {
        self.toasts.len()
    }

    /// Number of lit cells in the meter, 0 to `METER_CELLS`
    fn lit_cells(&self) -> usize {
        (self.level * frame_art::METER_CELLS as f32).round() as usize
    }

    fn left_lines(&self) -> Vec<String> {
        let mut lines = vec![format!("FPS {}", self.fps)];
        if let Some(tape) = &self.tape {
            lines.push(tape.text());
        }
        lines
    }

    fn right_lines(&self) -> Vec<(String, u8)> {
        self.toasts
            .iter()
            .map(|t| {
                let alpha = if t.frames_left >= FADE_FRAMES { 255 } else { (255 * t.frames_left / FADE_FRAMES) as u8 };
                (t.text.clone(), alpha)
            })
            .collect()
    }

    /// Redraw the parts that changed since the last call. Returns their regions,
    /// so the caller can upload just those. The first call returns all three.
    pub fn update(&mut self) -> Vec<Region> {
        let mut dirty = Vec::new();

        if self.drawn.frozen != self.frozen {
            let (x, y, w, h) = frame_art::draw_freeze_key(&mut self.overlay, self.frozen);
            self.drawn.frozen = self.frozen;
            dirty.push(Region { x, y, w, h });
        }

        let cells = self.lit_cells();
        if self.drawn.cells != Some(cells) {
            self.draw_meter(cells);
            self.drawn.cells = Some(cells);
            dirty.push(meter_region());
        }

        let left = self.left_lines();
        if self.drawn.left.as_ref() != Some(&left) {
            let region = bay_inner(frame_art::LEFT_BAY);
            self.overlay.fill_rect(region.x, region.y, region.w, region.h, frame_art::RECESS);
            for (i, line) in left.iter().enumerate().take(BAY_LINES) {
                self.draw_bay_line(region, i, line, frame_art::GREEN, 255);
            }
            self.drawn.left = Some(left);
            dirty.push(region);
        }

        let right = self.right_lines();
        if self.drawn.right.as_ref() != Some(&right) {
            let region = bay_inner(frame_art::RIGHT_BAY);
            self.overlay.fill_rect(region.x, region.y, region.w, region.h, frame_art::RECESS);
            for (i, (text, alpha)) in right.iter().enumerate().take(BAY_LINES) {
                self.draw_bay_line(region, i, text, frame_art::AMBER, *alpha);
            }
            self.drawn.right = Some(right);
            dirty.push(region);
        }
        dirty
    }

    fn draw_meter(&mut self, lit: usize) {
        for cell in 0..frame_art::METER_CELLS {
            let color = if cell < lit { frame_art::meter_lit_color(cell) } else { frame_art::meter_dim_color(cell) };
            let top = frame_art::meter_cell_top(cell) as usize;
            let x = frame_art::METER_X0 as usize * GRID;
            let w = (frame_art::METER_X1 - frame_art::METER_X0) as usize * GRID;
            self.overlay.fill_rect(x, top * GRID, w, 2 * GRID, color);
        }
    }

    /// One line of text in a bay, cut to fit the width of the bay
    fn draw_bay_line(&mut self, region: Region, line: usize, text: &str, color: [u8; 4], alpha: u8) {
        let max_width = region.w.saturating_sub(2 * BAY_PAD_X as usize);
        let text = pixel_font::fit_width(text, max_width);
        let x = region.x as i32 + BAY_PAD_X;
        let y = region.y as i32 + BAY_PAD_Y + (-pixel_font::ROW_OFFSET).max(0) + (line * pixel_font::LINE_HEIGHT) as i32;
        self.overlay.draw_text(x, y, &text, mix(color, frame_art::RECESS, alpha));
    }
}

impl Default for Hud {
    fn default() -> Hud {
        Hud::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any_ink(overlay: &Overlay, r: Region, color: [u8; 4]) -> bool {
        (r.y..r.y + r.h).any(|y| (r.x..r.x + r.w).any(|x| overlay.pixel(x, y) == Some(color)))
    }

    fn count_color(overlay: &Overlay, r: Region, color: [u8; 4]) -> usize {
        (r.y..r.y + r.h).map(|y| (r.x..r.x + r.w).filter(|&x| overlay.pixel(x, y) == Some(color)).count()).sum()
    }

    #[test]
    fn the_window_fits_the_whole_picture_one_to_one() {
        assert_eq!((WINDOW_W, WINDOW_H), (872, 844));
        let s = screen_region();
        assert_eq!((s.w, s.h), (704, 576));
        assert!(s.x + s.w < WINDOW_W && s.y + s.h < WINDOW_H);
    }

    #[test]
    fn the_picture_shows_through_the_opening_but_not_through_the_corners() {
        let hud = Hud::new();
        let o = hud.overlay();
        let s = screen_region();
        // The middle of the opening is transparent
        assert_eq!(o.pixel(s.x + s.w / 2, s.y + s.h / 2).unwrap()[3], 0);
        assert_eq!(o.pixel(s.x + 100, s.y + 100).unwrap()[3], 0);
        // The rounded corner is covered by the frame
        assert_eq!(o.pixel(s.x, s.y).unwrap()[3], 255);
        assert_eq!(o.pixel(s.x + s.w - 1, s.y + s.h - 1).unwrap()[3], 255);
        // Outside the opening the frame is solid
        assert_eq!(o.pixel(20, 20).unwrap()[3], 255);
        // The outer corner of the window is rounded, so it is see-through
        assert_eq!(o.pixel(0, 0).unwrap()[3], 0);
        assert_eq!(o.pixel(s.x + s.w + 4, s.y + s.h / 2).unwrap()[3], 255);
        assert_eq!(o.pixel(WINDOW_W / 2, WINDOW_H - 20).unwrap()[3], 255);
    }

    #[test]
    fn the_first_update_draws_everything_and_the_next_draws_nothing() {
        let mut hud = Hud::new();
        assert_eq!(hud.update().len(), 3);
        assert!(hud.update().is_empty());
    }

    #[test]
    fn the_left_key_is_lit_and_pressed_while_something_is_frozen() {
        let mut hud = Hud::new();
        hud.update();
        // The key is at the left of the bottom row. Sample its top face and the
        // top face of the second key.
        let (kx, ky) = (10 * GRID + 20, 181 * GRID + 8);
        let (ox, oy) = (35 * GRID + 20, 181 * GRID + 8);
        let idle = hud.overlay().pixel(kx, ky).unwrap();
        let other = hud.overlay().pixel(ox, oy).unwrap();
        assert!(idle[2] > idle[0], "the left key is blue: {:?}", idle);
        assert!(other[2] <= other[0] + 12 && other[0] < 80, "the other keys are grey: {:?}", other);

        hud.set_frozen(true);
        let dirty = hud.update();
        assert_eq!(dirty.len(), 1);
        assert!(dirty[0].x <= kx && kx < dirty[0].x + dirty[0].w);
        let lit = hud.overlay().pixel(kx, ky + 2 * GRID).unwrap();
        assert!(lit[2] > idle[2] || lit[1] > idle[1], "lit is brighter: {:?} then {:?}", idle, lit);
        assert_eq!(hud.overlay().pixel(ox, oy), Some(other), "other keys do not change");
        assert!(hud.update().is_empty());

        hud.set_frozen(false);
        assert_eq!(hud.update().len(), 1);
        assert_eq!(hud.overlay().pixel(kx, ky), Some(idle), "the key is back to idle");
    }

    #[test]
    fn the_meter_follows_the_level_and_reports_only_itself() {
        let mut hud = Hud::new();
        hud.update();
        let meter = meter_region();
        let lit = |hud: &Hud| (0..frame_art::METER_CELLS).filter(|&i| {
            let top = frame_art::meter_cell_top(i) as usize * GRID;
            hud.overlay().pixel(meter.x, top) == Some(frame_art::meter_lit_color(i))
        }).count();
        assert_eq!(lit(&hud), 0);

        hud.set_peak(32767);
        assert_eq!(hud.update(), vec![meter]);
        assert_eq!(lit(&hud), frame_art::METER_CELLS);

        // The meter falls slowly: 0.9 per frame
        hud.set_peak(0);
        hud.update();
        let after_one = lit(&hud);
        assert!(after_one < frame_art::METER_CELLS && after_one > frame_art::METER_CELLS * 8 / 10, "{}", after_one);

        let mut quiet = Hud::new();
        quiet.set_peak(8192);
        quiet.update();
        let quarter = lit(&quiet);
        assert!((10..=12).contains(&quarter), "a quarter of 45 cells, got {}", quarter);
    }

    #[test]
    fn the_meter_rises_at_once_and_falls_slowly() {
        let mut hud = Hud::new();
        hud.set_peak(16384);
        assert!((hud.level() - 0.5).abs() < 1e-6);
        hud.set_peak(0);
        assert!((hud.level() - 0.45).abs() < 1e-6);
        hud.set_peak(65535);
        assert_eq!(hud.level(), 1.0);
    }

    #[test]
    fn the_left_bay_shows_fps_and_tape_state() {
        let mut hud = Hud::new();
        hud.update();
        hud.set_fps(50);
        let regions = hud.update();
        let bay = bay_inner(frame_art::LEFT_BAY);
        assert_eq!(regions, vec![bay]);
        assert!(any_ink(hud.overlay(), bay, frame_art::GREEN));

        let one_line = count_color(hud.overlay(), bay, frame_art::GREEN);
        hud.set_tape(Some(TapeStatus { playing: true, finished: false, started: 1, total: 2, fast_load: false }));
        hud.update();
        assert!(count_color(hud.overlay(), bay, frame_art::GREEN) > one_line * 2, "the tape line adds ink");
    }

    #[test]
    fn messages_last_two_seconds_and_the_bay_holds_a_few() {
        let mut hud = Hud::new();
        hud.push_toast("one");
        for _ in 0..TOAST_FRAMES - 1 {
            hud.tick();
        }
        assert_eq!(hud.toast_count(), 1);
        hud.tick();
        assert_eq!(hud.toast_count(), 0);
        for i in 0..8 {
            hud.push_toast(&format!("t{}", i));
        }
        assert_eq!(hud.toast_count(), MAX_TOASTS);
        assert!(MAX_TOASTS >= 2);
    }

    #[test]
    fn events_become_messages() {
        let mut hud = Hud::new();
        hud.on_event(BusEvent::TapeStarted);
        hud.on_event(BusEvent::BlockLoaded(3));
        assert_eq!(hud.toast_count(), 2);
        assert_eq!(hud.toasts[1].text, "Block 3 loaded");
    }

    #[test]
    fn a_message_is_drawn_in_the_right_bay_fades_and_goes_away() {
        let mut hud = Hud::new();
        hud.update();
        let bay = bay_inner(frame_art::RIGHT_BAY);
        hud.push_toast("Tape started");
        assert_eq!(hud.update(), vec![bay]);
        assert!(any_ink(hud.overlay(), bay, frame_art::AMBER));

        for _ in 0..TOAST_FRAMES - 10 {
            hud.tick();
        }
        hud.update();
        assert!(!any_ink(hud.overlay(), bay, frame_art::AMBER), "a fading message is dimmer than full colour");

        for _ in 0..10 {
            hud.tick();
        }
        assert_eq!(hud.update(), vec![bay]);
        assert_eq!(count_color(hud.overlay(), bay, frame_art::RECESS), bay.w * bay.h, "the bay is empty again");
    }

    #[test]
    fn long_text_stays_inside_its_bay() {
        let mut plain = Hud::new();
        plain.update();
        let mut hud = Hud::new();
        hud.set_tape(Some(TapeStatus { playing: false, finished: false, started: 12, total: 12, fast_load: true }));
        for _ in 0..8 {
            hud.push_toast("Snapshot: a really very long file name that cannot fit in the bay.z80");
        }
        let dirty = hud.update();
        assert_eq!(dirty.len(), 3);
        // Every pixel outside the three regions is as the frame was drawn
        let (a, b) = (plain.overlay(), hud.overlay());
        for y in 0..WINDOW_H {
            for x in 0..WINDOW_W {
                if dirty.iter().any(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) {
                    continue;
                }
                assert_eq!(a.pixel(x, y), b.pixel(x, y), "pixel {},{} changed outside the regions", x, y);
            }
        }
    }

    #[test]
    fn region_bytes_copies_rows() {
        let mut o = Overlay::new(4, 3);
        o.fill_rect(1, 1, 2, 1, [9, 8, 7, 6]);
        let bytes = o.region_bytes(Region { x: 1, y: 1, w: 2, h: 1 });
        assert_eq!(bytes, vec![9, 8, 7, 6, 9, 8, 7, 6]);
        // A region that sticks out of the buffer is cut
        assert_eq!(o.region_bytes(Region { x: 3, y: 2, w: 5, h: 5 }).len(), 4);
    }

    #[test]
    fn drawing_text_near_the_edge_does_not_panic() {
        let mut o = Overlay::new(20, 20);
        o.draw_text(15, 15, "AAAA", [1, 2, 3, 255]);
        o.draw_text(-5, -3, "AAAA", [1, 2, 3, 255]);
        o.fill_rect(100, 100, 5, 5, [1, 2, 3, 4]);
        assert_eq!(o.pixel(20, 0), None);
    }

    #[test]
    fn draw_text_returns_the_width_and_draws_only_ink() {
        let mut o = Overlay::new(40, 30);
        let w = o.draw_text(4, 4, "I", [10, 20, 30, 255]);
        assert_eq!(w, pixel_font::advance('I'));
        assert!(any_ink(&o, Region { x: 0, y: 0, w: 40, h: 30 }, [10, 20, 30, 255]));
        assert_eq!(o.pixel(30, 20), Some([0, 0, 0, 0]));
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

    /// Set HUD_PREVIEW to a file name to write the HUD over a blue picture as a PPM image
    #[test]
    fn write_a_preview_when_asked() {
        let Ok(path) = std::env::var("HUD_PREVIEW") else { return };
        let mut hud = Hud::new();
        hud.set_fps(50);
        hud.set_tape(Some(TapeStatus { playing: true, finished: false, started: 3, total: 12, fast_load: false }));
        hud.set_peak(20000);
        hud.on_event(BusEvent::TapeStarted);
        hud.on_event(BusEvent::BlockLoaded(2));
        hud.on_event(BusEvent::BlockLoaded(3));
        hud.push_toast("Snapshot: dizzy5.z80");
        hud.update();
        let o = hud.overlay();
        let mut ppm = format!("P6\n{} {}\n255\n", o.width, o.height).into_bytes();
        for p in o.pixels.chunks(4) {
            let back = [30u32, 30, 160];
            let a = p[3] as u32;
            for i in 0..3 {
                ppm.push(((p[i] as u32 * a + back[i] * (255 - a)) / 255) as u8);
            }
        }
        std::fs::write(path, ppm).unwrap();
    }
}
