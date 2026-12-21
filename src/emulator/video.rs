//! Video system for Sinclair Spectrum
//!
//! The Spectrum ULA (Universal Logic Array) generates video output:
//! - Resolution: 256×192 pixels (display area)
//! - Colors: 15 colors from 6-bit RGB (4 bits each)
//! - Display mode: 6MHz dot clock
//! - Frame rate: 50Hz (PAL)

/// Screen resolution in pixels
pub const SCREEN_WIDTH: usize = 256;
pub const SCREEN_HEIGHT: usize = 192;

/// Frame buffer (raw pixel data)
#[derive(Clone)]
pub struct FrameBuffer {
    pub pixels: Vec<u8>,  // RGB format (3 bytes per pixel)
    pub colors: [u32; 16], // Palette colors
    pub dirty: bool,       // Whether the buffer needs redrawing
    pub frame_counter: u32, // Counts frames, drives FLASH
}

impl FrameBuffer {
    pub fn new() -> Self {
        Self {
            pixels: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 3],
            colors: Self::default_palette(),
            dirty: false,
            frame_counter: 0,
        }
    }

    fn default_palette() -> [u32; 16] {
        // Spectrum colour index = G R B bits (bit 2 = green, bit 1 = red, bit 0 = blue).
        // Entries 0-7 are normal, entries 8-15 are the BRIGHT variants.
        [
            0x000000, 0x0000CD, 0xCD0000, 0xCD00CD, 0x00CD00, 0x00CDCD, 0xCDCD00, 0xCDCDCD,
            0x000000, 0x0000FF, 0xFF0000, 0xFF00FF, 0x00FF00, 0x00FFFF, 0xFFFF00, 0xFFFFFF,
        ]
    }

    /// Convert Spectrum screen memory to pixels
    /// Screen memory layout:
    /// - 0x4000-0x57FF: Pixel bitmap (6144 bytes = 256×192 bits)
    /// - 0x5800-0x5AFF: Attributes (768 bytes = 32×24)
    /// 
    /// Spectrum bitmap address mapping (ULA):
    /// address = 0x4000 | (char_row & 0x18) << 5 | (char_row & 0x07) << 8 | (char_row & 0x18) | char_col
    /// Simplified: bits 15-13 = 010, bits 12-10 = char_row[5:3], bits 9-8 = char_row[2:0], 
    /// bits 7-5 = char_row[8:6], bits 4-0 = char_col
    pub fn update_from_memory(&mut self, memory: &crate::emulator::Memory) {
        // Clear screen with black
        for p in self.pixels.chunks_exact_mut(3) {
            p[0] = 0;
            p[1] = 0;
            p[2] = 0;
        }

        let bitmap = memory.screen_data();
        let attrs = memory.attribute_data();

        // Correct Spectrum ULA screen layout
        // Address = 0x4000 | (char_row << 8) | (row_in_char << 5) | char_col
        // Bits: 010 RRRRR RR CCCCC
        //       15    8 7   5 4  0
        for char_row in 0..24 {
            for char_col in 0..32 {
                for row_in_char in 0..8 {
                    // Compute the actual bitmap address
                    // y = char_row*8 + row_in_char
                    // addr = 010 y7 y6 y2 y1 y0 y5 y4 y3 x4..x0
                    let addr = (0x4000
                        | ((char_row >> 3) << 11)
                        | (row_in_char << 8)
                        | ((char_row & 7) << 5)
                        | char_col) as usize;
                    
                    if addr >= 0x4000 && addr < 0x5800 {
                        let pixel_byte = bitmap[addr - 0x4000];
                        
                        let attr_index = char_row * 32 + char_col;
                        let attr = attrs[attr_index];
                        
                        let mut ink = (attr & 0x07) as usize;
                        let mut paper = ((attr >> 3) & 0x07) as usize;
                        if (attr & 0x40) != 0 {
                            ink += 8;
                            paper += 8;
                        }
                        let flash = (attr & 0x80) != 0;
                        let (effective_ink, effective_paper) =
                            if flash && (self.frame_counter / 16) % 2 == 1 {
                                (paper, ink)
                            } else {
                                (ink, paper)
                            };

                        // Draw 8 pixels for this byte
                        for bit in 0..8 {
                            let color_idx = if (pixel_byte >> (7 - bit)) & 1 != 0 {
                                effective_ink
                            } else {
                                effective_paper
                            };

                            let x = char_col * 8 + bit;
                            let y = char_row * 8 + row_in_char;
                            if y < 192 && x < 256 {
                                let pixel_idx = (y * 256 + x) * 3;
                                let color = self.colors[color_idx as usize];
                                self.pixels[pixel_idx] = ((color >> 16) & 0xFF) as u8;
                                self.pixels[pixel_idx + 1] = ((color >> 8) & 0xFF) as u8;
                                self.pixels[pixel_idx + 2] = (color & 0xFF) as u8;
                            }
                        }
                    }
                }
            }
        }

        self.frame_counter = self.frame_counter.wrapping_add(1);
        self.dirty = false;
    }
}

impl Default for FrameBuffer {
    fn default() -> Self {
        Self::new()
    }
}

/// Border size in the window: 48 pixels on each side, as on the real machine
pub const BORDER_SIZE: usize = 48;
/// Visible rows of the picture with its border
pub const VISIBLE_ROWS: usize = 192 + 2 * BORDER_SIZE;
/// T-states in one scanline
const T_PER_LINE: u32 = 224;
/// The first visible border row is scanline 16 of the 312 of a frame
const FIRST_VISIBLE_LINE: u32 = 16;
/// T-states in one frame
const T_PER_FRAME: u32 = 69888;

/// Video system for the Spectrum
pub struct Video {
    pub framebuffer: FrameBuffer,
    /// Border colour now (0-7)
    pub border: u8,
    pub enabled: bool,
    /// Border colour of each visible row of the last frame
    pub border_rows: [u8; VISIBLE_ROWS],
    /// Border changes not yet drawn: (T-state, colour)
    border_log: Vec<(u32, u8)>,
    /// Border colour at the start of the frame being run
    frame_start_border: u8,
}

impl Video {
    pub fn new() -> Self {
        Self {
            framebuffer: FrameBuffer::new(),
            border: 0,
            enabled: true,
            border_rows: [0; VISIBLE_ROWS],
            border_log: Vec::new(),
            frame_start_border: 0,
        }
    }

    pub fn reset(&mut self) {
        self.framebuffer = FrameBuffer::new();
        self.border = 0;
        self.border_rows = [0; VISIBLE_ROWS];
        self.border_log.clear();
        self.frame_start_border = 0;
    }

    /// The border colour changes at T-state `t`
    pub fn set_border(&mut self, t: u32, colour: u8) {
        let colour = colour & 7;
        if colour != self.border {
            self.border = colour;
            self.border_log.push((t, colour));
        }
    }

    /// Work out the border colour of each row of the frame that started at `t_start`.
    /// Changes that come after the frame stay for the next frame.
    pub fn end_frame_border(&mut self, t_start: u32) {
        let mut colour = self.frame_start_border;
        let mut used = 0;
        for row in 0..VISIBLE_ROWS {
            let t_row = (FIRST_VISIBLE_LINE + row as u32) * T_PER_LINE;
            while used < self.border_log.len() {
                let (t, c) = self.border_log[used];
                if t.wrapping_sub(t_start) > t_row {
                    break;
                }
                colour = c;
                used += 1;
            }
            self.border_rows[row] = colour;
        }
        // Changes in the rest of the frame set the colour for the next frame
        while used < self.border_log.len() {
            let (t, c) = self.border_log[used];
            if t.wrapping_sub(t_start) >= T_PER_FRAME {
                break;
            }
            colour = c;
            used += 1;
        }
        self.border_log.drain(..used);
        self.frame_start_border = colour;
    }

    /// Update video from ULA state
    /// This will be called during CPU execution at specific timings
    pub fn update(&mut self, memory: &crate::emulator::Memory) {
        self.framebuffer.update_from_memory(memory);
    }

    /// Get the raw pixel buffer for rendering
    pub fn pixels(&self) -> &[u8] {
        &self.framebuffer.pixels
    }

    /// Width and height of the picture with its border, in pixels
    pub const FULL_W: usize = SCREEN_WIDTH + 2 * BORDER_SIZE;
    pub const FULL_H: usize = SCREEN_HEIGHT + 2 * BORDER_SIZE;

    /// Draw the picture and its border as RGB24 into `out`, `pitch` bytes per row.
    /// The border colour is per row, so tape loading stripes show.
    pub fn compose_rgb(&self, out: &mut [u8], pitch: usize) {
        let fb = &self.framebuffer;
        for y in 0..Self::FULL_H {
            let bc = fb.colors[(self.border_rows[y] & 7) as usize];
            let border = [(bc >> 16) as u8, (bc >> 8) as u8, bc as u8];
            let row = &mut out[y * pitch..y * pitch + Self::FULL_W * 3];
            let inside_y = (BORDER_SIZE..BORDER_SIZE + SCREEN_HEIGHT).contains(&y);
            for (x, px) in row.chunks_exact_mut(3).enumerate() {
                if inside_y && (BORDER_SIZE..BORDER_SIZE + SCREEN_WIDTH).contains(&x) {
                    let i = ((y - BORDER_SIZE) * SCREEN_WIDTH + (x - BORDER_SIZE)) * 3;
                    match fb.pixels.get(i..i + 3) {
                        Some(p) => px.copy_from_slice(p),
                        None => px.fill(0),
                    }
                } else {
                    px.copy_from_slice(&border);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// T-state of the start of visible row `row`
    fn row_t(row: u32) -> u32 {
        (FIRST_VISIBLE_LINE + row) * T_PER_LINE
    }

    #[test]
    fn a_border_change_starts_at_its_row() {
        let mut v = Video::new();
        v.set_border(1000 + row_t(10), 2);
        v.end_frame_border(1000);
        assert_eq!(v.border_rows[9], 0);
        assert_eq!(v.border_rows[10], 2);
        assert_eq!(v.border_rows[VISIBLE_ROWS - 1], 2);
    }

    #[test]
    fn several_changes_in_a_frame_make_stripes() {
        let mut v = Video::new();
        for k in 0..VISIBLE_ROWS as u32 {
            v.set_border(row_t(k), (k as u8 / 4) % 2 * 6 + 1); // 1,1,1,1,7,7,7,7,...
        }
        v.end_frame_border(0);
        assert_eq!(&v.border_rows[..9], &[1, 1, 1, 1, 7, 7, 7, 7, 1]);
    }

    #[test]
    fn the_colour_carries_into_the_next_frame() {
        let mut v = Video::new();
        v.set_border(100, 5);
        v.end_frame_border(0);
        assert_eq!(v.border_rows[0], 5);
        v.end_frame_border(T_PER_FRAME); // no change in this frame
        assert!(v.border_rows.iter().all(|&c| c == 5));
    }

    #[test]
    fn a_change_after_the_end_of_the_frame_belongs_to_the_next_frame() {
        let mut v = Video::new();
        v.set_border(T_PER_FRAME + 50, 3); // the last instruction ran over the frame end
        v.end_frame_border(0);
        assert!(v.border_rows.iter().all(|&c| c == 0));
        v.end_frame_border(T_PER_FRAME);
        assert_eq!(v.border_rows[0], 3);
    }

    #[test]
    fn the_clock_can_wrap_around() {
        let mut v = Video::new();
        let start = u32::MAX - 1000;
        v.set_border(start.wrapping_add(row_t(20)), 4);
        v.end_frame_border(start);
        assert_eq!(v.border_rows[19], 0);
        assert_eq!(v.border_rows[20], 4);
    }

    #[test]
    fn the_same_colour_is_not_logged_twice() {
        let mut v = Video::new();
        v.set_border(10, 0);
        v.set_border(20, 6);
        v.set_border(30, 6);
        assert_eq!(v.border_log.len(), 1);
    }
}
