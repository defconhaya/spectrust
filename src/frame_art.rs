//! The pixel-art CRT frame around the picture.
//!
//! The art is drawn on a coarse grid, where one grid pixel is `GRID` by `GRID`
//! window pixels, then enlarged with hard edges. The picture shows through a
//! transparent, rounded opening. The frame has a scale on the right (the
//! volume meter), two bays for text and a row of keys. The layout follows the
//! h2 mockup, with the opening grown to the full 704x576 picture.
//!
//! This module has no SDL code. All numbers are in grid pixels unless a name
//! says `px`.

use crate::hud::Overlay;

/// Window pixels per grid pixel
pub const GRID: usize = 4;
pub const GRID_W: usize = 218;
pub const GRID_H: usize = 211;
pub const WINDOW_W: usize = GRID_W * GRID;
pub const WINDOW_H: usize = GRID_H * GRID;

/// The picture opening: x0, y0, x1, y1 (end exclusive)
pub const SCREEN: (i32, i32, i32, i32) = (8, 7, 184, 151);
/// The picture opening in window pixels: x, y, width, height
pub const SCREEN_PX: (usize, usize, usize, usize) = (
    SCREEN.0 as usize * GRID,
    SCREEN.1 as usize * GRID,
    (SCREEN.2 - SCREEN.0) as usize * GRID,
    (SCREEN.3 - SCREEN.1) as usize * GRID,
);

pub(crate) const TRAY_Y0: i32 = 156;
pub(crate) const TRAY_Y1: i32 = 207;
/// The two bays for text: x0, y0, x1, y1 (end exclusive), border included
pub const LEFT_BAY: (i32, i32, i32, i32) = (10, 160, 122, 174);
pub const RIGHT_BAY: (i32, i32, i32, i32) = (128, 160, 208, 174);

/// The volume meter: cells in a column, filled from the bottom
pub const METER_X0: i32 = 194;
pub const METER_X1: i32 = 198;
pub const METER_CELLS: usize = 45;
pub(crate) const METER_PITCH: i32 = 3;
pub(crate) const METER_FIRST_TOP: i32 = 145;

/// Top row of meter cell `i`, counted from the bottom (the cell is 2 rows high)
pub fn meter_cell_top(i: usize) -> i32 {
    METER_FIRST_TOP - i as i32 * METER_PITCH
}

pub(crate) type Rgba = [u8; 4];

pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r, g, b, 255]
}

pub(crate) const BASE: Rgba = rgb(14, 15, 17);
pub(crate) const BEZEL: Rgba = rgb(28, 30, 33);
pub(crate) const BEZEL_HI: Rgba = rgb(52, 55, 60);
pub(crate) const BEZEL_LO: Rgba = rgb(8, 9, 10);
pub const RECESS: Rgba = rgb(6, 7, 8);
pub(crate) const GREEN_DIM: Rgba = rgb(26, 70, 44);
pub(crate) const AMBER_DIM: Rgba = rgb(84, 58, 20);
pub(crate) const RED_DIM: Rgba = rgb(64, 26, 26);
pub const GREEN: Rgba = rgb(70, 200, 110);
pub const AMBER: Rgba = rgb(224, 160, 48);
pub const RED: Rgba = rgb(160, 56, 52);
pub(crate) const TICK_MAJOR: Rgba = rgb(70, 74, 80);
pub(crate) const TICK_MINOR: Rgba = rgb(48, 51, 56);

/// Key colours: top face, side wall, highlight
pub(crate) type Palette = (Rgba, Rgba, Rgba);
pub(crate) const KEY_GREY: Palette = (rgb(70, 74, 80), rgb(36, 38, 42), rgb(110, 116, 124));
pub(crate) const KEY_GREEN: Palette = (rgb(52, 146, 86), rgb(24, 70, 42), rgb(110, 200, 140));
pub(crate) const KEY_AMBER: Palette = (rgb(200, 140, 44), rgb(92, 62, 18), rgb(240, 192, 100));
pub(crate) const KEY_RED: Palette = (rgb(158, 58, 52), rgb(72, 26, 24), rgb(206, 110, 100));

// The keys look disabled, except the left one. It is light blue, and lit and
// pressed while a memory address is frozen.
pub(crate) const KEY_OFF: Palette = (rgb(46, 49, 54), rgb(24, 26, 29), rgb(62, 66, 72));
pub(crate) const KEY_BLUE: Palette = (rgb(80, 150, 210), rgb(36, 70, 104), rgb(150, 200, 240));
pub(crate) const KEY_BLUE_LIT: Palette = (rgb(140, 205, 255), rgb(60, 110, 160), rgb(215, 240, 255));
pub(crate) const KEY_HALO: Rgba = rgb(40, 90, 140);
pub const KEY_COUNT: usize = 8;
/// Grid pixels of the left key's area, with room for the halo: x0, y0, x1, y1
pub(crate) const FREEZE_KEY_AREA: (i32, i32, i32, i32) = (8, 177, 34, 207);

/// Draw key `i` of the row at the bottom. Only key 0 can be lit.
fn draw_key(g: &mut Grid, i: usize, lit: bool) {
    let t0 = TRAY_Y0 + 1;
    let t1 = TRAY_Y1 - 1;
    let x0 = 10 + i as i32 * 25;
    let (x1, y0, y1) = (x0 + 21, t0 + 22, t1 - 5);
    if i == 0 {
        if lit {
            g.rrect(x0 - 2, y0 - 1, x1 + 3, y1 + 3, 3, KEY_HALO);
        }
        g.keycap(x0, y0, x1, y1, if lit { KEY_BLUE_LIT } else { KEY_BLUE }, 3, lit);
    } else {
        g.keycap(x0, y0, x1, y1, KEY_OFF, 3, false);
    }
}

/// Draw the left key again, lit and pressed or not. Returns the window pixels
/// it changed: x, y, width, height.
pub fn draw_freeze_key(overlay: &mut Overlay, lit: bool) -> (usize, usize, usize, usize) {
    let mut g = Grid::new(GRID_W, GRID_H);
    let (ax0, ay0, ax1, ay1) = FREEZE_KEY_AREA;
    for y in ay0..ay1 {
        for x in ax0..ax1 {
            g.set(x, y, BASE);
        }
    }
    draw_key(&mut g, 0, lit);
    for y in ay0..ay1 {
        for x in ax0..ax1 {
            let c = g.px[y as usize * GRID_W + x as usize];
            overlay.fill_rect(x as usize * GRID, y as usize * GRID, GRID, GRID, c);
        }
    }
    (
        ax0 as usize * GRID,
        ay0 as usize * GRID,
        (ax1 - ax0) as usize * GRID,
        (ay1 - ay0) as usize * GRID,
    )
}

/// Colour of a lit meter cell: green low, amber in the middle, red at the top
pub fn meter_lit_color(i: usize) -> Rgba {
    match i {
        0..=26 => GREEN,
        27..=36 => AMBER,
        _ => RED,
    }
}

/// Colour of an unlit meter cell
pub fn meter_dim_color(i: usize) -> Rgba {
    match i {
        0..=26 => GREEN_DIM,
        27..=36 => AMBER_DIM,
        _ => RED_DIM,
    }
}

pub(crate) struct Grid {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) px: Vec<Rgba>,
}

impl Grid {
    pub(crate) fn new(w: usize, h: usize) -> Grid {
        Grid { w: w as i32, h: h as i32, px: vec![[0, 0, 0, 0]; w * h] }
    }

    pub(crate) fn set(&mut self, x: i32, y: i32, c: Rgba) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    /// Rounded rectangle with staircase corners. The end (x1, y1) is exclusive.
    pub(crate) fn rrect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, c: Rgba) {
        for y in y0..y1 {
            for x in x0..x1 {
                if in_rrect(x, y, x0, y0, x1, y1, r) {
                    self.set(x, y, c);
                }
            }
        }
    }

    /// A sunken box: shadow on top and left, light on bottom and right
    pub(crate) fn recess(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32) {
        self.rrect(x0, y0, x1, y1, r, BEZEL_HI);
        self.rrect(x0, y0, x1 - 1, y1 - 1, r, BEZEL_LO);
        self.rrect(x0 + 1, y0 + 1, x1 - 1, y1 - 1, (r - 1).max(0), RECESS);
    }

    /// A raised key with a lit top, a side wall and a drop shadow. A pressed key
    /// is lower and has no wall.
    pub(crate) fn keycap(&mut self, x0: i32, mut y0: i32, x1: i32, y1: i32, pal: Palette, mut depth: i32, pressed: bool) {
        let (top, side, hi) = pal;
        if pressed {
            depth = 0;
            y0 += 2;
        }
        self.rrect(x0, y0, x1 + 1, y1 + 1, 2, BEZEL_LO);
        if depth > 0 {
            self.rrect(x0, y0 + depth, x1, y1, 2, side);
        }
        self.rrect(x0, y0, x1, y1 - depth, 2, top);
        for x in x0 + 2..x1 - 2 {
            self.set(x, y0, hi);
        }
        for y in y0 + 2..y1 - depth - 1 {
            self.set(x0, y, hi);
        }
        let darker = |v: u8| (v as u16 * 3 / 4) as u8;
        self.set(x1 - 2, y1 - depth - 2, [darker(top[0]), darker(top[1]), darker(top[2]), 255]);
    }
}

pub(crate) fn in_rrect(x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32, r: i32) -> bool {
    // Not `clamp`: a box that is only twice the radius wide has min above max
    let cx = x.max(x0 + r).min(x1 - 1 - r);
    let cy = y.max(y0 + r).min(y1 - 1 - r);
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r + 1
}

/// Draw the whole static frame into an overlay of `WINDOW_W` by `WINDOW_H`.
/// The meter cells are drawn unlit and the bays empty. The overlay is cleared first.
pub fn draw_frame(overlay: &mut Overlay) {
    let mut g = Grid::new(GRID_W, GRID_H);
    let (w, h) = (GRID_W as i32, GRID_H as i32);

    // Body and bezel
    g.rrect(0, 0, w, h, 6, BEZEL_LO);
    g.rrect(0, 0, w - 1, h - 1, 6, BEZEL_HI);
    g.rrect(1, 1, w - 1, h - 1, 5, BEZEL);
    let (sx0, sy0, sx1, sy1) = SCREEN;
    g.rrect(sx0 - 3, sy0 - 3, sx1 + 3, sy1 + 3, 12, BEZEL_LO);
    g.rrect(sx0 - 2, sy0 - 2, sx1 + 2, sy1 + 2, 11, BASE);

    // The opening: transparent, with a light dithered glow on its edge and a glint
    for y in sy0..sy1 {
        for x in sx0..sx1 {
            if !in_rrect(x, y, sx0, sy0, sx1, sy1, 9) {
                continue;
            }
            let d = (x - sx0).min(sx1 - 1 - x).min(y - sy0).min(sy1 - 1 - y);
            let px = if d < 2 && (x + y) % 2 == 0 {
                [70, 200, 110, 70]
            } else if d < 4 && (x + y) % 3 == 0 {
                [70, 200, 110, 36]
            } else {
                [0, 0, 0, 0]
            };
            g.set(x, y, px);
        }
    }
    let glint = [200, 230, 210, 110];
    for i in 0..6 {
        g.set(sx0 + 5 + i, sy0 + 2, glint);
    }
    for i in 0..3 {
        g.set(sx0 + 2, sy0 + 5 + i, glint);
    }

    // Bottom tray
    g.rrect(4, TRAY_Y0 - 1, w - 4, TRAY_Y1 + 1, 4, BEZEL_LO);
    g.rrect(4, TRAY_Y0 - 1, w - 5, TRAY_Y1, 4, BEZEL_HI);
    g.rrect(5, TRAY_Y0, w - 5, TRAY_Y1, 3, BASE);
    g.recess(LEFT_BAY.0, LEFT_BAY.1, LEFT_BAY.2, LEFT_BAY.3, 2);
    g.recess(RIGHT_BAY.0, RIGHT_BAY.1, RIGHT_BAY.2, RIGHT_BAY.3, 2);
    for i in 0..KEY_COUNT {
        draw_key(&mut g, i, false);
    }

    draw_scale(&mut g, sy0, sy1);

    // Enlarge with hard edges
    overlay.clear();
    for y in 0..GRID_H {
        for x in 0..GRID_W {
            let c = g.px[y * GRID_W + x];
            if c[3] != 0 {
                overlay.fill_rect(x * GRID, y * GRID, GRID, GRID, c);
            }
        }
    }
}

/// The scale on the right: frame, ticks that get denser toward the top, three
/// markers, and the unlit meter cells.
fn draw_scale(g: &mut Grid, sy0: i32, sy1: i32) {
    g.recess(192, sy0 - 2, 213, sy1 + 2, 3);
    // The art was drawn for a scale on the left, then mirrored: x -> 218 - x
    let mx = |x: i32| 218 - x;
    let mut y = sy1 - 4;
    let mut step = 9;
    let mut i = 0;
    while y > sy0 + 3 {
        let (len, color) = if i % 3 == 0 { (8, TICK_MAJOR) } else { (4, TICK_MINOR) };
        for x in 12..12 + len {
            g.set(mx(x), y, color);
        }
        y -= step;
        step = (step - 1).max(3);
        i += 1;
    }
    // Markers: red at the top (loud), amber in the middle, green at the bottom
    let mid = (sy0 + sy1) / 2;
    for (yy, color) in [(sy0 + 12, RED_DIM), (mid, AMBER_DIM), (sy1 - 14, GREEN_DIM)] {
        for d in 0..3 {
            for x in 8..11 - d {
                g.set(mx(x), yy + d, color);
                g.set(mx(x), yy - d, color);
            }
        }
    }
    for cell in 0..METER_CELLS {
        let top = meter_cell_top(cell);
        for x in METER_X0..METER_X1 {
            g.set(x, top, meter_dim_color(cell));
            g.set(x, top + 1, meter_dim_color(cell));
        }
    }
}
