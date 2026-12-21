//! Screen output for the MCP server: a PNG picture, and the screen read as text.

use crate::emulator::{Memory, Video};

/// The picture with its border as a PNG file
pub fn png(video: &Video) -> Result<Vec<u8>, String> {
    let (w, h) = (Video::FULL_W, Video::FULL_H);
    let mut rgb = vec![0u8; w * h * 3];
    video.compose_rgb(&mut rgb, w * 3);

    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Read the 32 x 24 character cells of the screen as text. Each cell is compared
/// with the characters of the ROM font, also in inverse. A cell that matches no
/// character (graphics, UDGs, a picture) is shown as `#`.
pub fn text(memory: &Memory) -> String {
    // The ROM font: 96 characters from space (32) to the copyright sign (127)
    let font = |code: usize| -> &[u8] { &memory.rom[0x3D00 + code * 8..0x3D00 + code * 8 + 8] };
    let mut out = String::new();
    for row in 0..24usize {
        for col in 0..32usize {
            let mut cell = [0u8; 8];
            for (line, byte) in cell.iter_mut().enumerate() {
                // The Spectrum screen is not stored in row order
                let addr = 0x4000 | ((row & 0x18) << 8) | (line << 8) | ((row & 7) << 5) | col;
                *byte = memory.ram[addr];
            }
            let found = (0..96).find_map(|code| {
                let glyph = font(code);
                let c = char::from_u32(32 + code as u32)?;
                let c = if code == 95 { '\u{a9}' } else { c };
                if glyph == cell {
                    Some(c)
                } else if glyph.iter().zip(&cell).all(|(g, b)| g ^ 0xFF == *b) && code != 0 {
                    Some(c) // inverse video, for example the cursor
                } else {
                    None
                }
            });
            out.push(found.unwrap_or('#'));
        }
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_has_the_right_signature_and_size() {
        let video = Video::new();
        let data = png(&video).unwrap();
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR: width and height follow the chunk type
        assert_eq!(u32::from_be_bytes(data[16..20].try_into().unwrap()), Video::FULL_W as u32);
        assert_eq!(u32::from_be_bytes(data[20..24].try_into().unwrap()), Video::FULL_H as u32);
    }

    #[test]
    fn text_reads_characters_from_the_screen() {
        let mut memory = Memory::new();
        // A fake ROM font where 'A' (65) is a known pattern
        let a = 65 - 32;
        let glyph = [0x18, 0x24, 0x42, 0x7E, 0x42, 0x42, 0x42, 0x00];
        memory.rom[0x3D00 + a * 8..0x3D00 + a * 8 + 8].copy_from_slice(&glyph);
        // Put it in row 1, column 2: line 0 is at 0x4000 + 1*32 + 2
        for (line, b) in glyph.iter().enumerate() {
            memory.ram[0x4000 | (line << 8) | (1 << 5) | 2] = *b;
        }
        let t = text(&memory);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 24);
        assert_eq!(&lines[1][..3], "  A");
        // A blank screen has blank rows, and an unknown pattern is '#'
        assert_eq!(lines[0], "");
        memory.ram[0x4000 | (5 << 5)] = 0xAA;
        assert!(text(&memory).lines().nth(5).unwrap().starts_with('#'));
    }
}
