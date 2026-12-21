//! The window of the memory monitor: layout, drawing and input.
//!
//! The window is 480x844 pixels. It is drawn on a grid of 4x4-pixel cells, in
//! the style of the CRT frame, and the text goes on top at full resolution.
//! The front end turns SDL events into `Input` values and shows the pixels of
//! the overlay. This file has no SDL code.
//!
//! The window has a search form, the result list, the poke list, the Z80
//! registers with a hex dump, and a status line. See `search` and `pokes` for
//! the logic.

use super::pokes::{PokeList, RAM_START};
use super::search::{encode_value, parse_value, Kind, Search, Test};
use crate::emulator::{Memory, Registers};
use crate::frame_art::{Grid, Palette, Rgba, BEZEL, BEZEL_HI, BEZEL_LO, GRID, KEY_AMBER, KEY_GREEN, KEY_GREY, KEY_RED, RECESS};
use crate::hud::Overlay;
use crate::pixel_font;
use std::path::{Path, PathBuf};

pub const WIN_W: usize = 480;
pub const WIN_H: usize = 844;
const GW: i32 = (WIN_W / GRID) as i32;
const GH: i32 = (WIN_H / GRID) as i32;

// Sections, in cells (one cell is GRID pixels)
const X0: i32 = 3;
const X1: i32 = GW - 3;
const HEADER_Y: i32 = 3;
const SEARCH_Y: i32 = 14;
const RESULTS_Y: i32 = 53;
const POKES_Y: i32 = 118;
const REGS_Y: i32 = 161;
const STATUS_Y: i32 = 198;
const HEADER_H: i32 = 8;
const SEARCH_H: i32 = 36;
const RESULTS_H: i32 = 62;
const POKES_H: i32 = 40;
const REGS_H: i32 = 34;
const STATUS_H: i32 = 8;

/// Rows of the result list and of the poke list that show at one time
const RESULT_ROWS: usize = 7;
const POKE_ROWS: usize = 4;
/// Height of the result rows in cells
const ROW_H: i32 = 6;
/// Frames a status message stays (4 seconds at 50 Hz)
const STATUS_FRAMES: u32 = 200;
const HEX_ROWS: usize = 5;
const HEX_PER_ROW: usize = 6;

const TXT: Rgba = [200, 205, 210, 255];
const LBL: Rgba = [224, 160, 48, 255];
const VAL: Rgba = [70, 200, 110, 255];
const DIM: Rgba = [110, 116, 124, 255];
const DARK: Rgba = [10, 12, 14, 255];
const LIGHT: Rgba = [240, 230, 228, 255];
const ROW_ALT: Rgba = [12, 13, 15, 255];
const ROW_SELECTED: Rgba = [60, 44, 16, 255];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Exact,
    Unknown,
    DiffN,
    Compare,
}

/// One search step with its own button
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Changed,
    Same,
    Up,
    Down,
    DiffBy,
    Greater,
    Less,
    NotEqual,
    Equal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Value,
    PokeValue,
    FileName,
    ListValue(usize),
    ListNote(usize),
}

/// What a click on a widget does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    SetMode(Mode),
    SetKind(Kind),
    Focus(Focus),
    New,
    Search,
    Step(Step),
    PokeSelected,
    FreezeSelected,
    AddSelected,
    SelectRow(u16),
    RowAdd(u16),
    RowPoke(u16),
    RowFreeze(u16),
    ScrollTrack,
    ScrollThumb,
    ListFreeze(usize),
    ListRemove(usize),
    Save,
    Load,
}

/// A rectangle in cells, end exclusive
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
    Rect { x0, y0, x1, y1 }
}

impl Rect {
    fn contains_px(&self, x: i32, y: i32) -> bool {
        let g = GRID as i32;
        x >= self.x0 * g && x < self.x1 * g && y >= self.y0 * g && y < self.y1 * g
    }
}

enum Look {
    Key { label: &'static str, pal: Palette, active: bool },
    Small { label: &'static str, pal: Palette },
    Toggle { on: bool },
    Field { focused: bool },
    Cell { focused: bool },
    Row { selected: bool, alt: bool },
    Track,
    Thumb,
}

struct Widget {
    rect: Rect,
    act: Act,
    look: Look,
}

/// A mouse or key event for the monitor window
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// Left mouse button pressed, in window pixels
    Click { x: i32, y: i32 },
    /// Left mouse button released
    Release,
    /// The mouse moved with the left button held
    Drag { x: i32, y: i32 },
    /// Mouse wheel: positive `dy` scrolls up
    Wheel { x: i32, y: i32, dy: i32 },
    /// Typed characters
    Text(String),
    Key(Key),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Enter,
    Escape,
}

/// The state of the monitor: the search, the poke list and the form
pub struct Monitor {
    pub search: Search,
    pub pokes: PokeList,
    mode: Mode,
    kind: Kind,
    value: String,
    poke_value: String,
    file_name: String,
    game_dir: Option<PathBuf>,
    focus: Option<Focus>,
    /// Text of a list value while it is edited
    edit: String,
    selected: Vec<u16>,
    last_selected: Option<u16>,
    scroll: usize,
    poke_scroll: usize,
    /// While the scroll thumb is dragged: how far the mouse is from the thumb top
    drag_grab: Option<i32>,
    status: Option<(String, u32)>,
}

impl Default for Monitor {
    fn default() -> Monitor {
        Monitor::new()
    }
}

fn is_number_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == '$'
}

fn is_text_char(c: char) -> bool {
    c.is_ascii_graphic() || c == ' '
}

impl Monitor {
    pub fn new() -> Monitor {
        Monitor {
            search: Search::new(),
            pokes: PokeList::new(),
            mode: Mode::Unknown,
            kind: Kind::U8,
            value: String::new(),
            poke_value: String::new(),
            file_name: String::new(),
            game_dir: None,
            focus: None,
            edit: String::new(),
            selected: Vec::new(),
            last_selected: None,
            scroll: 0,
            poke_scroll: 0,
            drag_grab: None,
            status: None,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn frozen_count(&self) -> usize {
        self.pokes.frozen_count()
    }

    /// Write the frozen values into memory. Call once at the end of every frame.
    pub fn apply_frozen(&self, mem: &mut Memory) {
        self.pokes.apply_frozen(mem);
    }

    /// Age the status message. Call once per frame.
    pub fn tick(&mut self) {
        if let Some((_, frames)) = &mut self.status {
            *frames = frames.saturating_sub(1);
            if *frames == 0 {
                self.status = None;
            }
        }
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_ref().map(|(s, _)| s.as_str())
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), STATUS_FRAMES));
    }

    // ---------------- the poke file ----------------

    /// Tell the monitor which game file was given: the poke file name is made
    /// from it, and the poke file sits in the same folder.
    pub fn set_game_file(&mut self, game: Option<&str>) {
        if let Some(game) = game {
            let path = Path::new(game);
            self.game_dir = path.parent().map(|p| p.to_path_buf()).filter(|p| !p.as_os_str().is_empty());
            if let Some(stem) = path.file_stem() {
                self.file_name = format!("{}.pokes", stem.to_string_lossy());
            }
        }
    }

    fn poke_path(&self) -> Result<PathBuf, &'static str> {
        let name = self.file_name.trim();
        if name.is_empty() {
            return Err("TYPE A FILE NAME");
        }
        let path = Path::new(name);
        Ok(match (&self.game_dir, path.is_absolute()) {
            (Some(dir), false) => dir.join(path),
            _ => path.to_path_buf(),
        })
    }

    /// Save the poke list to the file named in the window
    pub fn save(&mut self) {
        match self.poke_path() {
            Err(e) => self.say(e),
            Ok(path) => match std::fs::write(&path, self.pokes.to_text()) {
                Ok(()) => self.say(format!("SAVED {} POKES", self.pokes.entries.len())),
                Err(_) => self.say("CANNOT WRITE THE FILE"),
            },
        }
    }

    /// Load the poke list from the file named in the window. The list in the
    /// window is replaced.
    pub fn load(&mut self) {
        match self.poke_path() {
            Err(e) => self.say(e),
            Ok(path) => match std::fs::read_to_string(&path) {
                Err(_) => self.say("FILE NOT FOUND"),
                Ok(text) => match PokeList::from_text(&text) {
                    Err(e) => self.say(e),
                    Ok(list) => {
                        let n = list.entries.len();
                        self.pokes = list;
                        self.poke_scroll = 0;
                        self.say(format!("LOADED {} POKES", n));
                    }
                },
            },
        }
    }

    /// Load the poke file of the game, if it exists. Used at start-up.
    pub fn load_if_exists(&mut self) {
        if self.poke_path().map(|p| p.is_file()).unwrap_or(false) {
            self.load();
        }
    }

    // ---------------- layout ----------------

    fn widgets(&self) -> Vec<Widget> {
        let mut w = Vec::new();
        let (gx0, gx1) = (X0 + 2, X1 - 2);
        let sy = SEARCH_Y;

        // Search type and value size
        let slot = (gx1 - gx0 - 3) / 4;
        let modes = [("EXACT", Mode::Exact), ("UNKNOWN", Mode::Unknown), ("DIFF N", Mode::DiffN), ("COMPARE", Mode::Compare)];
        for (i, (label, mode)) in modes.iter().enumerate() {
            let x = gx0 + i as i32 * (slot + 1);
            w.push(Widget {
                rect: rect(x, sy + 1, x + slot, sy + 8),
                act: Act::SetMode(*mode),
                look: Look::Key { label, pal: KEY_GREY, active: self.mode == *mode },
            });
        }
        let kinds = [("8 BIT", Kind::U8), ("16 BIT", Kind::U16), ("BCD", Kind::Bcd), ("BCD DIG", Kind::BcdDigits)];
        for (i, (label, kind)) in kinds.iter().enumerate() {
            let x = gx0 + i as i32 * (slot + 1);
            w.push(Widget {
                rect: rect(x, sy + 9, x + slot, sy + 16),
                act: Act::SetKind(*kind),
                look: Look::Key { label, pal: KEY_GREY, active: self.kind == *kind },
            });
        }
        // Value, NEW and SEARCH
        w.push(Widget {
            rect: rect(gx0 + 11, sy + 17, gx0 + 40, sy + 24),
            act: Act::Focus(Focus::Value),
            look: Look::Field { focused: self.focus == Some(Focus::Value) },
        });
        w.push(Widget {
            rect: rect(gx0 + 42, sy + 17, gx0 + 66, sy + 24),
            act: Act::New,
            look: Look::Key { label: "NEW", pal: KEY_RED, active: false },
        });
        w.push(Widget {
            rect: rect(gx0 + 68, sy + 17, gx1, sy + 24),
            act: Act::Search,
            look: Look::Key { label: "SEARCH", pal: KEY_GREEN, active: false },
        });
        // The buttons of the last row depend on the search type
        let steps: &[(&'static str, Step, i32)] = match self.mode {
            Mode::Exact => &[],
            Mode::Unknown => &[("CHANGED", Step::Changed, 27), ("SAME", Step::Same, 20), ("UP", Step::Up, 16), ("DOWN", Step::Down, 20)],
            Mode::DiffN => &[("UP OR DOWN BY N", Step::DiffBy, 64)],
            Mode::Compare => &[("GREATER", Step::Greater, 27), ("LESS", Step::Less, 20), ("NOT EQ", Step::NotEqual, 24), ("EQUAL", Step::Equal, 22)],
        };
        let mut x = gx0;
        for (label, step, width) in steps {
            w.push(Widget {
                rect: rect(x, sy + 25, x + width, sy + 32),
                act: Act::Step(*step),
                look: Look::Key { label, pal: KEY_AMBER, active: false },
            });
            x += width + 1;
        }

        // Result list
        let x = X0 + 1;
        let first = RESULTS_Y + 8;
        let hits = self.search.hits();
        for r in 0..RESULT_ROWS {
            let Some(hit) = hits.get(self.scroll + r) else { break };
            let ry = first + r as i32 * ROW_H;
            let addr = hit.addr;
            w.push(Widget {
                rect: rect(x, ry, X1 - 7, ry + ROW_H),
                act: Act::SelectRow(addr),
                look: Look::Row { selected: self.selected.contains(&addr), alt: r % 2 == 1 },
            });
            for (k, (label, pal, act)) in [
                ("+", KEY_GREY, Act::RowAdd(addr)),
                ("P", KEY_AMBER, Act::RowPoke(addr)),
                ("F", KEY_GREEN, Act::RowFreeze(addr)),
            ]
            .into_iter()
            .enumerate()
            {
                let bx = x + 76 + k as i32 * 9;
                w.push(Widget { rect: rect(bx, ry, bx + 7, ry + 5), act, look: Look::Small { label, pal } });
            }
        }
        let track = rect(X1 - 6, first, X1 - 2, first + RESULT_ROWS as i32 * ROW_H);
        w.push(Widget { rect: track, act: Act::ScrollTrack, look: Look::Track });
        if let Some(thumb) = self.thumb_rect() {
            w.push(Widget { rect: thumb, act: Act::ScrollThumb, look: Look::Thumb });
        }
        let fy = RESULTS_Y + 52;
        w.push(Widget {
            rect: rect(x + 14, fy, x + 38, fy + 8),
            act: Act::Focus(Focus::PokeValue),
            look: Look::Field { focused: self.focus == Some(Focus::PokeValue) },
        });
        w.push(Widget { rect: rect(x + 40, fy, x + 62, fy + 8), act: Act::PokeSelected, look: Look::Key { label: "POKE", pal: KEY_AMBER, active: false } });
        w.push(Widget { rect: rect(x + 63, fy, x + 87, fy + 8), act: Act::FreezeSelected, look: Look::Key { label: "FREEZE", pal: KEY_GREEN, active: false } });
        w.push(Widget { rect: rect(x + 88, fy, X1 - 3, fy + 8), act: Act::AddSelected, look: Look::Key { label: "ADD", pal: KEY_GREY, active: false } });

        // Poke list
        let first = POKES_Y + 8;
        for r in 0..POKE_ROWS {
            let idx = self.poke_scroll + r;
            let Some(poke) = self.pokes.entries.get(idx) else { break };
            let ry = first + r as i32 * ROW_H;
            w.push(Widget {
                rect: rect(x + 20, ry, x + 31, ry + ROW_H),
                act: Act::Focus(Focus::ListValue(idx)),
                look: Look::Cell { focused: self.focus == Some(Focus::ListValue(idx)) },
            });
            w.push(Widget {
                rect: rect(x + 32, ry, x + 80, ry + ROW_H),
                act: Act::Focus(Focus::ListNote(idx)),
                look: Look::Cell { focused: self.focus == Some(Focus::ListNote(idx)) },
            });
            w.push(Widget { rect: rect(x + 81, ry, x + 90, ry + 5), act: Act::ListFreeze(idx), look: Look::Toggle { on: poke.frozen } });
            w.push(Widget { rect: rect(x + 97, ry, x + 104, ry + 5), act: Act::ListRemove(idx), look: Look::Small { label: "X", pal: KEY_RED } });
        }
        let fy = POKES_Y + 32;
        w.push(Widget { rect: rect(x + 1, fy, x + 22, fy + 7), act: Act::Save, look: Look::Key { label: "SAVE", pal: KEY_GREEN, active: false } });
        w.push(Widget { rect: rect(x + 23, fy, x + 44, fy + 7), act: Act::Load, look: Look::Key { label: "LOAD", pal: KEY_GREY, active: false } });
        w.push(Widget {
            rect: rect(x + 46, fy, X1 - 3, fy + 7),
            act: Act::Focus(Focus::FileName),
            look: Look::Field { focused: self.focus == Some(Focus::FileName) },
        });
        w
    }

    /// The scroll thumb, when the list is longer than the window
    fn thumb_rect(&self) -> Option<Rect> {
        let total = self.search.count();
        if total <= RESULT_ROWS {
            return None;
        }
        let first = RESULTS_Y + 8;
        let track = RESULT_ROWS as i32 * ROW_H;
        let height = ((track as usize * RESULT_ROWS / total) as i32).max(3);
        let room = (track - height) as usize;
        let max_scroll = total - RESULT_ROWS;
        let top = first + (room * self.scroll.min(max_scroll) / max_scroll) as i32;
        Some(rect(X1 - 6, top, X1 - 2, top + height))
    }

    fn max_scroll(&self) -> usize {
        self.search.count().saturating_sub(RESULT_ROWS)
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.min(self.max_scroll());
        self.poke_scroll = self.poke_scroll.min(self.pokes.entries.len().saturating_sub(POKE_ROWS));
    }

    // ---------------- input ----------------

    /// Handle a mouse or key event. Pokes and the search read and write `mem`.
    pub fn input(&mut self, input: Input, mem: &mut Memory) {
        match input {
            Input::Click { x, y } => self.click(x, y, mem),
            Input::Release => self.drag_grab = None,
            Input::Drag { y, .. } => self.drag(y),
            Input::Wheel { x, y, dy } => self.wheel(x, y, dy),
            Input::Text(text) => self.type_text(&text),
            Input::Key(key) => self.key(key, mem),
        }
        self.clamp_scroll();
    }

    fn click(&mut self, x: i32, y: i32, mem: &mut Memory) {
        let widgets = self.widgets();
        // Later widgets are drawn on top, so they get the click first
        let hit = widgets.iter().rev().find(|w| w.rect.contains_px(x, y));
        let act = hit.map(|w| (w.act, w.rect));
        let keep_focus = matches!(act, Some((Act::Focus(_), _)));
        if !keep_focus {
            self.set_focus(None);
        }
        let Some((act, rect)) = act else { return };
        match act {
            Act::SetMode(mode) => self.mode = mode,
            Act::SetKind(kind) => {
                if kind != self.kind {
                    self.kind = kind;
                    if self.search.is_active() {
                        self.search.clear();
                        self.selected.clear();
                        self.scroll = 0;
                        self.say("SEARCH CLEARED");
                    }
                }
            }
            Act::Focus(f) => self.set_focus(Some(f)),
            Act::New => self.new_search(mem),
            Act::Search => self.search_button(mem),
            Act::Step(step) => self.step(step, mem),
            Act::PokeSelected => {
                let addrs = self.selected.clone();
                self.poke_rows(&addrs, mem, Mode2::Poke);
            }
            Act::FreezeSelected => {
                let addrs = self.selected.clone();
                self.poke_rows(&addrs, mem, Mode2::Freeze);
            }
            Act::AddSelected => {
                let addrs = self.selected.clone();
                self.poke_rows(&addrs, mem, Mode2::Add);
            }
            Act::SelectRow(addr) => {
                if let Some(i) = self.selected.iter().position(|&a| a == addr) {
                    self.selected.remove(i);
                } else {
                    self.selected.push(addr);
                }
                self.last_selected = Some(addr);
            }
            Act::RowAdd(addr) => self.poke_rows(&[addr], mem, Mode2::Add),
            Act::RowPoke(addr) => self.poke_rows(&[addr], mem, Mode2::Poke),
            Act::RowFreeze(addr) => self.poke_rows(&[addr], mem, Mode2::Freeze),
            Act::ScrollThumb => self.drag_grab = Some(y - rect.y0 * GRID as i32),
            Act::ScrollTrack => {
                // A click above or below the thumb moves one page
                let page = RESULT_ROWS;
                let above = self.thumb_rect().map(|t| y < t.y0 * GRID as i32).unwrap_or(true);
                self.scroll = if above { self.scroll.saturating_sub(page) } else { self.scroll + page };
            }
            Act::ListFreeze(i) => self.pokes.toggle_frozen(i),
            Act::ListRemove(i) => self.pokes.remove(i),
            Act::Save => self.save(),
            Act::Load => self.load(),
        }
    }

    fn drag(&mut self, y: i32) {
        let (Some(grab), Some(thumb)) = (self.drag_grab, self.thumb_rect()) else { return };
        let first = (RESULTS_Y + 8) * GRID as i32;
        let height = (thumb.y1 - thumb.y0) * GRID as i32;
        let room = RESULT_ROWS as i32 * ROW_H * GRID as i32 - height;
        if room <= 0 {
            return;
        }
        let top = (y - grab - first).clamp(0, room);
        self.scroll = self.max_scroll() * top as usize / room as usize;
    }

    fn wheel(&mut self, x: i32, y: i32, dy: i32) {
        let g = GRID as i32;
        let (cx, cy) = (x / g, y / g);
        let over = |top: i32, h: i32| cx >= X0 && cx < X1 && cy >= top && cy < top + h;
        let step = 3usize;
        if over(RESULTS_Y, RESULTS_H) {
            self.scroll = if dy > 0 { self.scroll.saturating_sub(step) } else { self.scroll + step };
        } else if over(POKES_Y, POKES_H) {
            self.poke_scroll = if dy > 0 { self.poke_scroll.saturating_sub(1) } else { self.poke_scroll + 1 };
        }
    }

    /// Move the keyboard focus. A list value that was being edited is stored.
    fn set_focus(&mut self, focus: Option<Focus>) {
        self.commit_edit();
        self.focus = focus;
        if let Some(Focus::ListValue(i)) = focus {
            self.edit = self.pokes.entries.get(i).map(|p| p.value.to_string()).unwrap_or_default();
        }
    }

    fn commit_edit(&mut self) {
        if let Some(Focus::ListValue(i)) = self.focus {
            match super::search::parse_number(&self.edit) {
                Some(v) if v <= 255 => {
                    if let Some(p) = self.pokes.entries.get_mut(i) {
                        p.value = v as u8;
                    }
                }
                _ => self.say("VALUE MUST BE 0 TO 255"),
            }
        }
    }

    fn type_text(&mut self, text: &str) {
        let Some(focus) = self.focus else { return };
        let (limit, allow): (usize, fn(char) -> bool) = match focus {
            Focus::Value | Focus::PokeValue | Focus::ListValue(_) => (10, is_number_char),
            Focus::FileName => (40, is_text_char),
            Focus::ListNote(_) => (24, is_text_char),
        };
        let field: &mut String = match focus {
            Focus::Value => &mut self.value,
            Focus::PokeValue => &mut self.poke_value,
            Focus::FileName => &mut self.file_name,
            Focus::ListValue(_) => &mut self.edit,
            Focus::ListNote(i) => match self.pokes.entries.get_mut(i) {
                Some(p) => &mut p.note,
                None => return,
            },
        };
        for c in text.chars().filter(|&c| allow(c)) {
            if field.chars().count() < limit {
                field.push(c);
            }
        }
    }

    fn key(&mut self, key: Key, mem: &mut Memory) {
        let Some(focus) = self.focus else { return };
        match key {
            Key::Backspace => {
                let field: Option<&mut String> = match focus {
                    Focus::Value => Some(&mut self.value),
                    Focus::PokeValue => Some(&mut self.poke_value),
                    Focus::FileName => Some(&mut self.file_name),
                    Focus::ListValue(_) => Some(&mut self.edit),
                    Focus::ListNote(i) => self.pokes.entries.get_mut(i).map(|p| &mut p.note),
                };
                if let Some(f) = field {
                    f.pop();
                }
            }
            Key::Escape => {
                if let Focus::ListValue(_) = focus {
                    // Escape drops the edit
                    self.edit.clear();
                    self.focus = None;
                } else {
                    self.focus = None;
                }
            }
            Key::Enter => {
                self.set_focus(None);
                if focus == Focus::Value {
                    self.search_button(mem);
                } else if focus == Focus::FileName {
                    self.save();
                }
            }
        }
    }

    // ---------------- search and pokes ----------------

    fn start_width(&self) -> Result<usize, &'static str> {
        match self.kind {
            Kind::U8 => Ok(1),
            Kind::U16 => Ok(2),
            Kind::Bcd => Ok(parse_value(&self.value, Kind::Bcd).map(|(_, w)| w).unwrap_or(1)),
            Kind::BcdDigits => parse_value(&self.value, Kind::BcdDigits).map(|(_, w)| w).map_err(|_| "TYPE THE DIGITS FIRST"),
        }
    }

    fn new_search(&mut self, mem: &Memory) {
        match self.start_width() {
            Err(e) => self.say(e),
            Ok(width) => {
                self.search.start(mem, self.kind, width);
                self.selected.clear();
                self.last_selected = None;
                self.scroll = 0;
                self.say(format!("NEW SEARCH, {} ADDRESSES", self.search.count()));
            }
        }
    }

    fn search_button(&mut self, mem: &Memory) {
        match self.mode {
            Mode::Exact => self.step(Step::Equal, mem),
            Mode::DiffN => self.step(Step::DiffBy, mem),
            Mode::Unknown => self.say("USE CHANGED, SAME, UP OR DOWN"),
            Mode::Compare => self.say("PICK GREATER, LESS, NOT EQ OR EQUAL"),
        }
    }

    /// The typed value as a number for the search that is running
    fn operand(&self) -> Result<u32, &'static str> {
        let kind = self.search.kind().unwrap_or(self.kind);
        let (value, width) = parse_value(&self.value, kind)?;
        match kind {
            Kind::BcdDigits if width != self.search.width() => Err("DIGIT COUNT MUST MATCH THE SEARCH"),
            Kind::Bcd if width > self.search.width() => Err("VALUE TOO WIDE FOR THE SEARCH"),
            _ => Ok(value),
        }
    }

    fn step(&mut self, step: Step, mem: &Memory) {
        let needs_value = matches!(step, Step::DiffBy | Step::Greater | Step::Less | Step::NotEqual | Step::Equal);
        // An exact search can begin without NEW
        if !self.search.is_active() {
            if step == Step::Equal && self.mode == Mode::Exact {
                match self.start_width() {
                    Ok(width) => self.search.start(mem, self.kind, width),
                    Err(e) => return self.say(e),
                }
            } else {
                return self.say("PRESS NEW FIRST");
            }
        }
        let test = if needs_value {
            let v = match self.operand() {
                Ok(v) => v,
                Err(e) => return self.say(e),
            };
            match step {
                Step::DiffBy => Test::DiffBy(v),
                Step::Greater => Test::Greater(v),
                Step::Less => Test::Less(v),
                Step::NotEqual => Test::NotEqual(v),
                _ => Test::Equal(v),
            }
        } else {
            match step {
                Step::Changed => Test::Changed,
                Step::Same => Test::Same,
                Step::Up => Test::Up,
                _ => Test::Down,
            }
        };
        match self.search.filter(mem, test) {
            Ok(n) => {
                self.selected.retain(|a| self.search.hits().iter().any(|h| h.addr == *a));
                self.scroll = 0;
                self.say(format!("{} ADDRESSES LEFT", n));
            }
            Err(e) => self.say(e),
        }
    }

    /// The kind and width a typed poke value uses
    fn poke_kind(&self) -> (Kind, usize) {
        match self.search.kind() {
            Some(k) => (k, self.search.width()),
            None => (Kind::U8, 1),
        }
    }

    /// Poke, freeze or add the given addresses. A typed value is used when there
    /// is one, else the value in memory now.
    fn poke_rows(&mut self, addrs: &[u16], mem: &mut Memory, what: Mode2) {
        if addrs.is_empty() {
            return self.say("SELECT ROWS FIRST");
        }
        let (kind, width) = self.poke_kind();
        let typed = if self.poke_value.trim().is_empty() || what == Mode2::Add {
            None
        } else {
            match parse_value(&self.poke_value, kind) {
                Ok((v, w)) => Some(encode_value(v, kind, width.max(w))),
                Err(e) => return self.say(e),
            }
        };
        let mut count = 0;
        for &addr in addrs {
            let bytes = typed.clone().unwrap_or_else(|| (0..width).map(|i| mem.read(addr.wrapping_add(i as u16))).collect());
            for (i, b) in bytes.iter().enumerate() {
                let a = addr.wrapping_add(i as u16);
                if a < RAM_START {
                    return self.say("ROM IS READ ONLY");
                }
                match what {
                    Mode2::Poke => mem.write(a, *b),
                    Mode2::Add | Mode2::Freeze => {
                        if let Ok(idx) = self.pokes.add(a, *b, "") {
                            if what == Mode2::Freeze {
                                self.pokes.set_frozen(idx, true);
                                mem.write(a, *b);
                            }
                        }
                    }
                }
            }
            count += 1;
        }
        let word = match what {
            Mode2::Poke => "POKED",
            Mode2::Freeze => "FROZE",
            Mode2::Add => "ADDED",
        };
        self.say(format!("{} {}", word, count));
    }

    // ---------------- drawing ----------------

    /// Draw the whole window into an overlay of `WIN_W` by `WIN_H`
    pub fn draw(&self, overlay: &mut Overlay, mem: &Memory, regs: &Registers) {
        let mut g = Grid::new(GW as usize, GH as usize);
        let mut texts: Vec<(i32, i32, String, Rgba)> = Vec::new();
        self.draw_body(&mut g);
        self.draw_header(&mut texts);
        self.draw_search_labels(&mut texts);
        self.draw_results(&mut texts, mem);
        self.draw_pokes_text(&mut texts);
        draw_regs_and_hex(&mut texts, mem, regs, self.last_selected);
        self.draw_status(&mut texts);
        self.draw_lamp(&mut g);

        for w in self.widgets() {
            self.draw_widget(&mut g, &mut texts, &w);
        }

        overlay.clear();
        for y in 0..GH as usize {
            for x in 0..GW as usize {
                let c = g.px[y * GW as usize + x];
                if c[3] != 0 {
                    overlay.fill_rect(x * GRID, y * GRID, GRID, GRID, c);
                }
            }
        }
        for (x, y, s, c) in &texts {
            overlay.draw_text(*x, *y, s, *c);
        }
    }

    fn draw_body(&self, g: &mut Grid) {
        let (w, h) = (GW, GH);
        g.rrect(0, 0, w, h, 6, BEZEL_LO);
        g.rrect(0, 0, w - 1, h - 1, 6, BEZEL_HI);
        g.rrect(1, 1, w - 1, h - 1, 5, BEZEL);
        for (y, height) in [(HEADER_Y, HEADER_H), (SEARCH_Y, SEARCH_H), (RESULTS_Y, RESULTS_H), (POKES_Y, POKES_H), (STATUS_Y, STATUS_H)] {
            g.recess(X0, y, X1, y + height, 3);
        }
        g.recess(X0, REGS_Y, X0 + 46, REGS_Y + REGS_H, 3);
        g.recess(X0 + 47, REGS_Y, X1, REGS_Y + REGS_H, 3);
        // Poke list rows
        let x = X0 + 1;
        for r in 0..POKE_ROWS {
            let ry = POKES_Y + 8 + r as i32 * ROW_H;
            g.rrect(x, ry, X1 - 1, ry + ROW_H, 1, if r % 2 == 0 { RECESS } else { ROW_ALT });
        }
    }

    fn draw_header(&self, t: &mut Vec<(i32, i32, String, Rgba)>) {
        left_text(t, X0 + 1, HEADER_Y, HEADER_Y + HEADER_H, "MEMORY MONITOR", LBL);
        let s = format!("FROZEN {}", self.frozen_count());
        let w = pixel_font::text_width(&s) as i32;
        right_text(t, X1 - 2, HEADER_Y, HEADER_Y + HEADER_H, &s, if self.frozen_count() > 0 { VAL } else { DIM }, w);
    }

    fn draw_lamp(&self, g: &mut Grid) {
        let lit = self.frozen_count() > 0;
        let col: Rgba = if lit { [70, 200, 110, 255] } else { [18, 50, 31, 255] };
        let (x, y) = (X1 - 45, HEADER_Y + 3);
        for dx in 0..3 {
            for dy in 0..3 {
                g.set(x + dx, y + dy, col);
            }
        }
        if lit {
            g.set(x, y, [255, 255, 255, 255]);
        }
    }

    fn draw_search_labels(&self, t: &mut Vec<(i32, i32, String, Rgba)>) {
        let (gx0, y) = (X0 + 2, SEARCH_Y);
        left_text(t, gx0 - 1, y + 17, y + 24, "VAL", LBL);
        // The last row has buttons for every type except an exact search
        if self.mode == Mode::Exact {
            left_text(t, gx0, y + 25, y + 32, "TYPE A VALUE, PRESS SEARCH", DIM);
        }
    }

    fn draw_results(&self, t: &mut Vec<(i32, i32, String, Rgba)>, mem: &Memory) {
        let x = X0 + 1;
        let y = RESULTS_Y;
        left_text(t, x + 8, y, y + 7, "DEC", LBL);
        left_text(t, x + 25, y, y + 7, "HEX", LBL);
        left_text(t, x + 43, y, y + 7, "NOW", LBL);
        left_text(t, x + 60, y, y + 7, "PREV", LBL);
        let found = format!("{} FOUND", self.search.count());
        let w = pixel_font::text_width(&found) as i32;
        right_text(t, X1 - 2, y, y + 7, &found, VAL, w);
        let first = y + 8;
        for r in 0..RESULT_ROWS {
            let Some(hit) = self.search.hits().get(self.scroll + r) else { break };
            let ry = first + r as i32 * ROW_H;
            let now = self.search.live_value(mem, hit.addr);
            let changed = now.map(|n| n != hit.prev).unwrap_or(false);
            let ty0 = ry;
            let ty1 = ry + ROW_H;
            left_text(t, x + 8, ty0, ty1, &format!("{:5}", hit.addr), TXT);
            left_text(t, x + 25, ty0, ty1, &format!("${:04X}", hit.addr), TXT);
            let now_text = now.map(|n| n.to_string()).unwrap_or_else(|| "?".into());
            left_text(t, x + 43, ty0, ty1, &now_text, if changed { VAL } else { TXT });
            left_text(t, x + 60, ty0, ty1, &hit.prev.to_string(), DIM);
        }
        // Footer label
        left_text(t, x, RESULTS_Y + 52, RESULTS_Y + 60, "POKE", LBL);
    }

    fn draw_pokes_text(&self, t: &mut Vec<(i32, i32, String, Rgba)>) {
        let x = X0 + 1;
        for (label, off) in [("ADDR", 3), ("VAL", 22), ("NOTE", 34), ("FRZ", 82), ("DEL", 98)] {
            left_text(t, x + off, POKES_Y, POKES_Y + 7, label, LBL);
        }
        for r in 0..POKE_ROWS {
            let idx = self.poke_scroll + r;
            let Some(p) = self.pokes.entries.get(idx) else { break };
            let ry = POKES_Y + 8 + r as i32 * ROW_H;
            left_text(t, x + 2, ry, ry + ROW_H, &format!("{:5}", p.addr), TXT);
            let value = if self.focus == Some(Focus::ListValue(idx)) { format!("{}_", self.edit) } else { p.value.to_string() };
            left_text(t, x + 21, ry, ry + ROW_H, &value, VAL);
            let note = if self.focus == Some(Focus::ListNote(idx)) { format!("{}_", p.note) } else { p.note.clone() };
            left_text(t, x + 33, ry, ry + ROW_H, &pixel_font::fit_width(&note, 44 * GRID - 8), TXT);
        }
    }

    fn draw_status(&self, t: &mut Vec<(i32, i32, String, Rgba)>) {
        let text = match self.status() {
            Some(s) => pixel_font::fit_width(s, 340),
            None => "RUNNING".to_string(),
        };
        let color = if self.status().is_some() { LBL } else { VAL };
        left_text(t, X0 + 1, STATUS_Y, STATUS_Y + STATUS_H, &text, color);
        let close = "F9 CLOSE";
        let w = pixel_font::text_width(close) as i32;
        right_text(t, X1 - 2, STATUS_Y, STATUS_Y + STATUS_H, close, DIM, w);
    }

    fn draw_widget(&self, g: &mut Grid, t: &mut Vec<(i32, i32, String, Rgba)>, w: &Widget) {
        let Rect { x0, y0, x1, y1 } = w.rect;
        match &w.look {
            Look::Key { label, pal, active } => {
                let (pal, color) = key_look(*pal, *active);
                g.keycap(x0, y0, x1, y1, pal, 2, false);
                center_text(t, x0, y0, x1, y1 - 2, label, color);
            }
            Look::Small { label, pal } => {
                let (pal, color) = key_look(*pal, false);
                g.keycap(x0, y0, x1, y1, pal, 1, false);
                center_text(t, x0, y0, x1, y1 - 1, label, color);
            }
            Look::Toggle { on } => {
                g.keycap(x0, y0, x1, y1, if *on { KEY_GREEN } else { KEY_GREY }, 1, *on);
            }
            Look::Field { focused } => {
                if *focused {
                    g.rrect(x0, y0, x1, y1, 1, LBL);
                    g.rrect(x0 + 1, y0 + 1, x1 - 1, y1 - 1, 1, RECESS);
                } else {
                    g.recess(x0, y0, x1, y1, 1);
                }
                let (text, color) = match w.act {
                    Act::Focus(Focus::Value) => (self.value.clone(), VAL),
                    Act::Focus(Focus::PokeValue) => (self.poke_value.clone(), VAL),
                    _ => (self.file_name.clone(), DIM),
                };
                let shown = if *focused { format!("{}_", text) } else { text };
                let width = ((x1 - x0) * GRID as i32 - 12) as usize;
                left_text(t, x0, y0, y1, &pixel_font::fit_width(&shown, width), color);
            }
            Look::Cell { focused } => {
                if *focused {
                    g.rrect(x0, y0, x1, y1, 1, LBL);
                    g.rrect(x0 + 1, y0 + 1, x1 - 1, y1 - 1, 1, RECESS);
                }
            }
            Look::Row { selected, alt } => {
                g.rrect(x0, y0, x1, y1, 1, if *selected { ROW_SELECTED } else if *alt { ROW_ALT } else { RECESS });
                g.recess(x0 + 1, y0 + 1, x0 + 5, y0 + 5, 0);
                if *selected {
                    g.set(x0 + 2, y0 + 2, LBL);
                    g.set(x0 + 3, y0 + 2, LBL);
                    g.set(x0 + 2, y0 + 3, LBL);
                    g.set(x0 + 3, y0 + 3, LBL);
                }
            }
            Look::Track => g.recess(x0, y0, x1, y1, 1),
            Look::Thumb => bevel(g, x0, y0, x1, y1, [70, 74, 80, 255], [110, 116, 124, 255], [36, 38, 42, 255]),
        }
    }
}

/// Poke, freeze or add: what a row button does with the addresses
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode2 {
    Poke,
    Freeze,
    Add,
}

/// Palette and text colour of a key. An active key is green.
fn key_look(pal: Palette, active: bool) -> (Palette, Rgba) {
    if active {
        (KEY_GREEN, DARK)
    } else if pal == KEY_GREY {
        (pal, TXT)
    } else if pal == KEY_RED {
        (pal, LIGHT)
    } else {
        (pal, DARK)
    }
}

fn bevel(g: &mut Grid, x0: i32, y0: i32, x1: i32, y1: i32, face: Rgba, hi: Rgba, lo: Rgba) {
    g.rrect(x0, y0, x1, y1, 1, lo);
    g.rrect(x0, y0, x1 - 1, y1 - 1, 1, hi);
    g.rrect(x0 + 1, y0 + 1, x1 - 1, y1 - 1, 0, face);
}

fn line_top(y0: i32, y1: i32) -> i32 {
    (y0 + y1) * GRID as i32 / 2 - pixel_font::LINE_HEIGHT as i32 / 2
}

/// Text at the left of a cell box, centred up and down
fn left_text(t: &mut Vec<(i32, i32, String, Rgba)>, x0: i32, y0: i32, y1: i32, s: &str, color: Rgba) {
    t.push((x0 * GRID as i32 + 6, line_top(y0, y1), s.to_string(), color));
}

fn right_text(t: &mut Vec<(i32, i32, String, Rgba)>, x1: i32, y0: i32, y1: i32, s: &str, color: Rgba, width: i32) {
    t.push((x1 * GRID as i32 - width - 6, line_top(y0, y1), s.to_string(), color));
}

fn center_text(t: &mut Vec<(i32, i32, String, Rgba)>, x0: i32, y0: i32, x1: i32, y1: i32, s: &str, color: Rgba) {
    let w = pixel_font::text_width(s) as i32;
    let box_w = (x1 - x0) * GRID as i32;
    t.push((x0 * GRID as i32 + (box_w - w) / 2, line_top(y0, y1), s.to_string(), color));
}

/// Draw tokens one after the other with one space between them
fn tokens(t: &mut Vec<(i32, i32, String, Rgba)>, mut x: i32, y: i32, items: &[(String, Rgba)]) {
    let space = pixel_font::advance(' ') as i32;
    for (s, c) in items {
        t.push((x, y, s.clone(), *c));
        x += pixel_font::text_width(s) as i32 + space;
    }
}

fn draw_regs_and_hex(t: &mut Vec<(i32, i32, String, Rgba)>, mem: &Memory, r: &Registers, selected: Option<u16>) {
    let g = GRID as i32;
    let rows = [("PC", r.pc, "SP", r.sp), ("AF", r.af, "BC", r.bc), ("DE", r.de, "HL", r.hl), ("IX", r.ix, "IY", r.iy)];
    let lh = pixel_font::LINE_HEIGHT as i32;
    let top = REGS_Y * g + 6;
    for (i, (a, av, b, bv)) in rows.iter().enumerate() {
        let y = top + i as i32 * (lh + 2);
        t.push(((X0 + 2) * g, y, format!("{} {:04X}", a, av), TXT));
        t.push(((X0 + 24) * g, y, format!("{} {:04X}", b, bv), TXT));
    }
    let y = top + 4 * (lh + 2);
    for (i, (ch, mask)) in [("S", 0x80u16), ("Z", 0x40), ("H", 0x10), ("P", 0x04), ("N", 0x02), ("C", 0x01)].iter().enumerate() {
        t.push(((X0 + 2) * g + i as i32 * 24, y, ch.to_string(), if r.af & mask != 0 { VAL } else { DIM }));
    }
    // Hex dump: the selected address is on the second row
    let start = match selected {
        Some(a) => ((a as usize / HEX_PER_ROW) * HEX_PER_ROW).saturating_sub(HEX_PER_ROW),
        None => 0x5B00,
    }
    .min(0x10000 - HEX_ROWS * HEX_PER_ROW);
    for row in 0..HEX_ROWS {
        let base = start + row * HEX_PER_ROW;
        let mut items = vec![(format!("{:04X}", base), DIM)];
        for i in 0..HEX_PER_ROW {
            let addr = (base + i) as u16;
            let color = if Some(addr) == selected { VAL } else { TXT };
            items.push((format!("{:02X}", mem.read(addr)), color));
        }
        tokens(t, (X0 + 49) * g, top + row as i32 * (lh + 2), &items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click_act(m: &mut Monitor, mem: &mut Memory, act: Act) {
        let w = m.widgets().into_iter().find(|w| w.act == act).unwrap_or_else(|| panic!("no widget for {:?}", act));
        let g = GRID as i32;
        m.input(Input::Click { x: (w.rect.x0 + w.rect.x1) * g / 2, y: (w.rect.y0 + w.rect.y1) * g / 2 }, mem);
    }

    fn type_into(m: &mut Monitor, mem: &mut Memory, focus: Focus, text: &str) {
        click_act(m, mem, Act::Focus(focus));
        m.input(Input::Text(text.to_string()), mem);
    }

    fn setup() -> (Monitor, Memory) {
        (Monitor::new(), Memory::new())
    }

    fn addrs(m: &Monitor) -> Vec<u16> {
        m.search.hits().iter().map(|h| h.addr).collect()
    }

    #[test]
    fn every_widget_is_inside_the_window() {
        let (mut m, _) = setup();
        for mode in [Mode::Exact, Mode::Unknown, Mode::DiffN, Mode::Compare] {
            m.mode = mode;
            let mem = Memory::new();
            m.search.start(&mem, Kind::U8, 1);
            for p in 0..6 {
                m.pokes.add(0x8000 + p, 1, "").unwrap();
            }
            for w in m.widgets() {
                let r = w.rect;
                assert!(r.x0 >= 0 && r.y0 >= 0 && r.x1 <= GW && r.y1 <= GH && r.x0 < r.x1 && r.y0 < r.y1, "{:?} {:?}", w.act, r);
            }
        }
    }

    #[test]
    fn the_last_search_row_follows_the_search_type() {
        let (mut m, _) = setup();
        let steps = |m: &Monitor| m.widgets().iter().filter(|w| matches!(w.act, Act::Step(_))).count();
        m.mode = Mode::Exact;
        assert_eq!(steps(&m), 0);
        m.mode = Mode::Unknown;
        assert_eq!(steps(&m), 4);
        m.mode = Mode::DiffN;
        assert_eq!(steps(&m), 1);
        m.mode = Mode::Compare;
        assert_eq!(steps(&m), 4);
    }

    #[test]
    fn unknown_value_search_poke_and_freeze() {
        let (mut m, mut mem) = setup();
        mem.write(0x6000, 5);
        mem.write(0x6001, 5);
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Unknown));
        click_act(&mut m, &mut mem, Act::Step(Step::Changed));
        assert_eq!(m.status(), Some("PRESS NEW FIRST"));
        click_act(&mut m, &mut mem, Act::New);
        assert_eq!(m.search.count(), 0x10000 - 0x5B00);
        mem.write(0x6000, 4); // a life is lost
        click_act(&mut m, &mut mem, Act::Step(Step::Changed));
        assert_eq!(addrs(&m), vec![0x6000]);
        assert_eq!(m.status(), Some("1 ADDRESSES LEFT"));

        click_act(&mut m, &mut mem, Act::SelectRow(0x6000));
        type_into(&mut m, &mut mem, Focus::PokeValue, "9");
        click_act(&mut m, &mut mem, Act::PokeSelected);
        assert_eq!(mem.read(0x6000), 9);
        assert_eq!(m.status(), Some("POKED 1"));
        assert!(m.pokes.entries.is_empty(), "a plain poke is not saved in the list");

        click_act(&mut m, &mut mem, Act::FreezeSelected);
        assert_eq!(m.frozen_count(), 1);
        assert_eq!(m.pokes.entries[0].addr, 0x6000);
        mem.write(0x6000, 1);
        m.apply_frozen(&mut mem);
        assert_eq!(mem.read(0x6000), 9, "the frozen value comes back at the end of the frame");
    }

    #[test]
    fn exact_search_starts_without_new_and_narrows_down() {
        let (mut m, mut mem) = setup();
        mem.write(0x6000, 3);
        mem.write(0x7000, 3);
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Exact));
        type_into(&mut m, &mut mem, Focus::Value, "3");
        click_act(&mut m, &mut mem, Act::Search);
        assert_eq!(addrs(&m), vec![0x6000, 0x7000]);
        mem.write(0x7000, 2);
        m.input(Input::Text("".into()), &mut mem);
        // Typing into the value field and pressing Enter also searches
        click_act(&mut m, &mut mem, Act::Focus(Focus::Value));
        m.input(Input::Key(Key::Backspace), &mut mem);
        m.input(Input::Text("2".into()), &mut mem);
        m.input(Input::Key(Key::Enter), &mut mem);
        assert_eq!(addrs(&m), vec![0x7000]);
    }

    #[test]
    fn compare_and_diff_steps_need_a_value_and_a_search() {
        let (mut m, mut mem) = setup();
        mem.write(0x6000, 5);
        mem.write(0x6001, 5);
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Compare));
        click_act(&mut m, &mut mem, Act::Step(Step::Greater));
        assert_eq!(m.status(), Some("PRESS NEW FIRST"));
        click_act(&mut m, &mut mem, Act::New);
        click_act(&mut m, &mut mem, Act::Step(Step::Greater));
        assert_eq!(m.status(), Some("TYPE A NUMBER"));
        type_into(&mut m, &mut mem, Focus::Value, "4");
        click_act(&mut m, &mut mem, Act::Step(Step::Greater));
        assert_eq!(addrs(&m), vec![0x6000, 0x6001]);

        click_act(&mut m, &mut mem, Act::SetMode(Mode::DiffN));
        click_act(&mut m, &mut mem, Act::Focus(Focus::Value));
        m.input(Input::Key(Key::Backspace), &mut mem);
        m.input(Input::Text("1".into()), &mut mem);
        mem.write(0x6000, 4);
        mem.write(0x6001, 7);
        click_act(&mut m, &mut mem, Act::Step(Step::DiffBy));
        assert_eq!(addrs(&m), vec![0x6000]);
    }

    #[test]
    fn a_16_bit_hit_adds_two_bytes_to_the_list() {
        let (mut m, mut mem) = setup();
        mem.write(0x7000, 0x34);
        mem.write(0x7001, 0x12);
        click_act(&mut m, &mut mem, Act::SetKind(Kind::U16));
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Exact));
        type_into(&mut m, &mut mem, Focus::Value, "$1234");
        click_act(&mut m, &mut mem, Act::Search);
        assert_eq!(addrs(&m), vec![0x7000]);
        click_act(&mut m, &mut mem, Act::RowAdd(0x7000));
        assert_eq!(m.pokes.entries.iter().map(|p| (p.addr, p.value)).collect::<Vec<_>>(), vec![(0x7000, 0x34), (0x7001, 0x12)]);
        // A typed 16-bit value is poked low byte first
        type_into(&mut m, &mut mem, Focus::PokeValue, "$0102");
        click_act(&mut m, &mut mem, Act::RowPoke(0x7000));
        assert_eq!((mem.read(0x7000), mem.read(0x7001)), (0x02, 0x01));
    }

    #[test]
    fn bcd_digits_need_a_typed_value_to_start() {
        let (mut m, mut mem) = setup();
        click_act(&mut m, &mut mem, Act::SetKind(Kind::BcdDigits));
        click_act(&mut m, &mut mem, Act::New);
        assert_eq!(m.status(), Some("TYPE THE DIGITS FIRST"));
        assert!(!m.search.is_active());
        for (i, d) in [1u8, 2, 5].iter().enumerate() {
            mem.write(0x7000 + i as u16, *d);
        }
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Exact));
        type_into(&mut m, &mut mem, Focus::Value, "125");
        click_act(&mut m, &mut mem, Act::Search);
        assert_eq!(addrs(&m), vec![0x7000]);
        assert_eq!(m.search.width(), 3);
    }

    #[test]
    fn changing_the_value_size_clears_the_search() {
        let (mut m, mut mem) = setup();
        click_act(&mut m, &mut mem, Act::New);
        assert!(m.search.is_active());
        click_act(&mut m, &mut mem, Act::SetKind(Kind::U8));
        assert!(m.search.is_active(), "the same size keeps the search");
        click_act(&mut m, &mut mem, Act::SetKind(Kind::U16));
        assert!(!m.search.is_active());
        assert_eq!(m.status(), Some("SEARCH CLEARED"));
    }

    #[test]
    fn rows_select_and_unselect_and_several_can_be_added() {
        let (mut m, mut mem) = setup();
        mem.write(0x6000, 7);
        mem.write(0x6001, 7);
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Exact));
        type_into(&mut m, &mut mem, Focus::Value, "7");
        click_act(&mut m, &mut mem, Act::Search);
        click_act(&mut m, &mut mem, Act::AddSelected);
        assert_eq!(m.status(), Some("SELECT ROWS FIRST"));
        click_act(&mut m, &mut mem, Act::SelectRow(0x6000));
        click_act(&mut m, &mut mem, Act::SelectRow(0x6001));
        click_act(&mut m, &mut mem, Act::SelectRow(0x6000));
        assert_eq!(m.selected, vec![0x6001]);
        click_act(&mut m, &mut mem, Act::SelectRow(0x6000));
        click_act(&mut m, &mut mem, Act::AddSelected);
        assert_eq!(m.pokes.entries.len(), 2);
        assert_eq!(m.frozen_count(), 0, "ADD does not freeze");
        // A row that leaves the results is no longer selected
        mem.write(0x6001, 1);
        click_act(&mut m, &mut mem, Act::Focus(Focus::Value));
        m.input(Input::Key(Key::Enter), &mut mem);
        assert_eq!(m.selected, vec![0x6000]);
    }

    #[test]
    fn poke_list_rows_can_be_frozen_edited_and_removed() {
        let (mut m, mut mem) = setup();
        m.pokes.add(0x8000, 9, "LIVES").unwrap();
        m.pokes.add(0x8001, 5, "").unwrap();
        click_act(&mut m, &mut mem, Act::ListFreeze(0));
        assert_eq!(m.frozen_count(), 1);
        click_act(&mut m, &mut mem, Act::ListFreeze(0));
        assert_eq!(m.frozen_count(), 0);

        // Edit the value of row 1: the cell starts with the old value
        click_act(&mut m, &mut mem, Act::Focus(Focus::ListValue(1)));
        assert_eq!(m.edit, "5");
        m.input(Input::Key(Key::Backspace), &mut mem);
        m.input(Input::Text("77".into()), &mut mem);
        m.input(Input::Key(Key::Enter), &mut mem);
        assert_eq!(m.pokes.entries[1].value, 77);
        // A value over 255 is refused
        click_act(&mut m, &mut mem, Act::Focus(Focus::ListValue(1)));
        m.input(Input::Text("9".into()), &mut mem);
        m.input(Input::Key(Key::Enter), &mut mem);
        assert_eq!(m.pokes.entries[1].value, 77);
        assert_eq!(m.status(), Some("VALUE MUST BE 0 TO 255"));
        // Escape drops an edit
        click_act(&mut m, &mut mem, Act::Focus(Focus::ListValue(1)));
        m.input(Input::Text("1".into()), &mut mem);
        m.input(Input::Key(Key::Escape), &mut mem);
        assert_eq!(m.pokes.entries[1].value, 77);

        // The note is edited in place
        click_act(&mut m, &mut mem, Act::Focus(Focus::ListNote(1)));
        m.input(Input::Text("ENERGY".into()), &mut mem);
        assert_eq!(m.pokes.entries[1].note, "ENERGY");
        m.input(Input::Key(Key::Backspace), &mut mem);
        assert_eq!(m.pokes.entries[1].note, "ENERG");

        click_act(&mut m, &mut mem, Act::ListRemove(0));
        assert_eq!(m.pokes.entries.len(), 1);
        assert_eq!(m.pokes.entries[0].addr, 0x8001);
    }

    #[test]
    fn typing_is_filtered_by_field() {
        let (mut m, mut mem) = setup();
        type_into(&mut m, &mut mem, Focus::Value, "12z$Fg 9");
        assert_eq!(m.value, "12$F9");
        type_into(&mut m, &mut mem, Focus::FileName, "my pokes.txt\n");
        assert_eq!(m.file_name, "my pokes.txt");
        // The value field holds at most 10 characters
        click_act(&mut m, &mut mem, Act::Focus(Focus::PokeValue));
        m.input(Input::Text("1234567890123".into()), &mut mem);
        assert_eq!(m.poke_value.len(), 10);
        // With nothing focused, typing does nothing
        m.input(Input::Click { x: 2, y: 2 }, &mut mem);
        m.input(Input::Text("5".into()), &mut mem);
        assert_eq!(m.poke_value.len(), 10);
        assert!(m.focus.is_none());
    }

    #[test]
    fn the_wheel_and_the_scroll_thumb_move_the_list() {
        let (mut m, mut mem) = setup();
        click_act(&mut m, &mut mem, Act::New);
        let max = m.max_scroll();
        let g = GRID as i32;
        let over_list = (60 * g, (RESULTS_Y + 20) * g);
        m.input(Input::Wheel { x: over_list.0, y: over_list.1, dy: -1 }, &mut mem);
        assert_eq!(m.scroll, 3);
        m.input(Input::Wheel { x: over_list.0, y: over_list.1, dy: 1 }, &mut mem);
        assert_eq!(m.scroll, 0);
        m.input(Input::Wheel { x: over_list.0, y: over_list.1, dy: 1 }, &mut mem);
        assert_eq!(m.scroll, 0, "the list cannot scroll above the first row");
        // The wheel outside the list does nothing
        m.input(Input::Wheel { x: 60 * g, y: 5 * g, dy: -1 }, &mut mem);
        assert_eq!(m.scroll, 0);

        // Drag the thumb to the bottom of the track
        click_act(&mut m, &mut mem, Act::ScrollThumb);
        let thumb = m.thumb_rect().unwrap();
        assert_eq!(m.drag_grab.is_some(), true);
        m.input(Input::Drag { x: 0, y: (thumb.y0 + 500) * g }, &mut mem);
        assert_eq!(m.scroll, max);
        m.input(Input::Release, &mut mem);
        assert!(m.drag_grab.is_none());
        // A click on the track above the thumb is a page up
        let track = m.widgets().into_iter().find(|w| w.act == Act::ScrollTrack).unwrap().rect;
        m.input(Input::Click { x: (track.x0 + 1) * g, y: (track.y0 + 1) * g }, &mut mem);
        assert_eq!(m.scroll, max - RESULT_ROWS);
    }

    #[test]
    fn the_poke_list_scrolls_with_the_wheel() {
        let (mut m, mut mem) = setup();
        for i in 0..9 {
            m.pokes.add(0x8000 + i, 1, "").unwrap();
        }
        let g = GRID as i32;
        m.input(Input::Wheel { x: 60 * g, y: (POKES_Y + 10) * g, dy: -1 }, &mut mem);
        assert_eq!(m.poke_scroll, 1);
        for _ in 0..20 {
            m.input(Input::Wheel { x: 60 * g, y: (POKES_Y + 10) * g, dy: -1 }, &mut mem);
        }
        assert_eq!(m.poke_scroll, 9 - POKE_ROWS);
    }

    #[test]
    fn the_poke_file_sits_next_to_the_game() {
        let dir = std::env::temp_dir().join(format!("spectrust_monitor_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let game = dir.join("dizzy5.z80");
        let (mut m, mut mem) = setup();
        m.set_game_file(Some(game.to_str().unwrap()));
        assert_eq!(m.file_name, "dizzy5.pokes");
        m.pokes.add(23404, 9, "LIVES").unwrap();
        m.pokes.set_frozen(0, true);
        click_act(&mut m, &mut mem, Act::Save);
        assert_eq!(m.status(), Some("SAVED 1 POKES"));
        assert!(dir.join("dizzy5.pokes").is_file());

        // A new session loads it by itself, and keeps the freeze flag
        let mut again = Monitor::new();
        again.set_game_file(Some(game.to_str().unwrap()));
        again.load_if_exists();
        assert_eq!(again.pokes.entries, m.pokes.entries);
        assert_eq!(again.frozen_count(), 1);
        assert_eq!(again.status(), Some("LOADED 1 POKES"));

        // A broken file gives a message and keeps the list
        std::fs::write(dir.join("dizzy5.pokes"), "oops").unwrap();
        click_act(&mut again, &mut mem, Act::Load);
        assert_eq!(again.status(), Some("LINE 1: BAD ADDRESS"));
        assert_eq!(again.pokes.entries.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn without_a_game_file_the_window_asks_for_a_name() {
        let (mut m, mut mem) = setup();
        m.set_game_file(None);
        assert_eq!(m.file_name, "");
        click_act(&mut m, &mut mem, Act::Save);
        assert_eq!(m.status(), Some("TYPE A FILE NAME"));
        click_act(&mut m, &mut mem, Act::Load);
        assert_eq!(m.status(), Some("TYPE A FILE NAME"));
        m.load_if_exists();
        click_act(&mut m, &mut mem, Act::Load);
        type_into(&mut m, &mut mem, Focus::FileName, "no_such_file_for_the_monitor_test.pokes");
        click_act(&mut m, &mut mem, Act::Load);
        assert_eq!(m.status(), Some("FILE NOT FOUND"));
    }

    #[test]
    fn a_status_message_fades_after_four_seconds() {
        let (mut m, _) = setup();
        m.say("HELLO");
        for _ in 0..STATUS_FRAMES - 1 {
            m.tick();
        }
        assert_eq!(m.status(), Some("HELLO"));
        m.tick();
        assert_eq!(m.status(), None);
    }

    fn any_color(o: &Overlay, x0: usize, y0: usize, x1: usize, y1: usize, c: Rgba) -> bool {
        (y0..y1).any(|y| (x0..x1).any(|x| o.pixel(x, y) == Some(c)))
    }

    #[test]
    fn the_window_draws_its_parts() {
        let (mut m, mut mem) = setup();
        mem.write(0x6000, 5);
        let mut regs = Registers::new();
        regs.pc = 0x5B00;
        regs.af = 0x0044;
        click_act(&mut m, &mut mem, Act::SetMode(Mode::Exact));
        type_into(&mut m, &mut mem, Focus::Value, "5");
        click_act(&mut m, &mut mem, Act::Search);
        click_act(&mut m, &mut mem, Act::SelectRow(0x6000));
        m.pokes.add(0x6000, 5, "LIVES").unwrap();
        m.pokes.set_frozen(0, true);
        let mut o = Overlay::new(WIN_W, WIN_H);
        m.draw(&mut o, &mem, &regs);
        let g = GRID;
        // Header title in amber, the frozen count in green
        assert!(any_color(&o, 0, 0, WIN_W, 12 * g, LBL));
        assert!(any_color(&o, 0, 0, WIN_W, 12 * g, VAL));
        // The selected row has its dark amber background
        assert!(any_color(&o, 0, (RESULTS_Y as usize + 8) * g, WIN_W, (RESULTS_Y as usize + 14) * g, ROW_SELECTED));
        // The poke list shows the note in light text
        assert!(any_color(&o, 0, (POKES_Y as usize + 8) * g, WIN_W, (POKES_Y as usize + 14) * g, TXT));
        // The flags row shows the lit Z flag in green
        assert!(any_color(&o, 0, REGS_Y as usize * g, 46 * g, (REGS_Y + REGS_H) as usize * g, VAL));
        // The hex dump shows the selected byte in green
        assert!(any_color(&o, 50 * g, REGS_Y as usize * g, WIN_W, (REGS_Y + REGS_H) as usize * g, VAL));
        // The corner of the window is rounded
        assert_eq!(o.pixel(0, 0).unwrap()[3], 0);
        assert_eq!(o.pixel(WIN_W / 2, WIN_H / 2).unwrap()[3], 255);
    }

    #[test]
    fn long_texts_stay_in_their_boxes() {
        let (mut m, mut mem) = setup();
        m.file_name = "a_very_long_file_name_that_does_not_fit_in_the_box.pokes".into();
        m.pokes.add(0x8000, 1, "A NOTE THAT IS TOO LONG TO SHOW").unwrap();
        m.say("A STATUS MESSAGE THAT IS MUCH TOO LONG TO FIT IN THE LINE");
        let mut o = Overlay::new(WIN_W, WIN_H);
        m.draw(&mut o, &mem, &Registers::new());
        // Nothing is drawn past the right edge of the inner panel at the status line
        let g = GRID;
        let y = (STATUS_Y as usize + 3) * g;
        assert!(any_color(&o, 0, y, 340, y + 8, LBL));
        // The freeze indicator reaches zero when the list is empty
        m.pokes.remove(0);
        m.input(Input::Click { x: 1, y: 1 }, &mut mem);
        m.draw(&mut o, &mem, &Registers::new());
        assert_eq!(m.frozen_count(), 0);
    }

    /// Set MONITOR_PREVIEW to a file name to write the window as a PPM image
    #[test]
    fn write_a_preview_when_asked() {
        let Ok(path) = std::env::var("MONITOR_PREVIEW") else { return };
        let (mut m, mut mem) = setup();
        for (a, v) in [(0x5B6Cu16, 5u8), (0x5C3B, 3), (0x5CC6, 3), (0x5E30, 9), (0x79E0, 3), (0x9C42, 12), (0xCBB0, 3)] {
            mem.write(a, v);
        }
        click_act(&mut m, &mut mem, Act::New);
        for (a, v) in [(0x5B6Cu16, 6u8), (0x5C3B, 3), (0x5CC6, 4)] {
            mem.write(a, v);
        }
        click_act(&mut m, &mut mem, Act::Step(Step::Changed));
        m.search.start(&mem, Kind::U8, 1);
        click_act(&mut m, &mut mem, Act::SelectRow(0x5B00));
        m.pokes.add(23404, 9, "LIVES").unwrap();
        m.pokes.add(23611, 255, "ENERGY").unwrap();
        m.pokes.add(24112, 3, "KEYS").unwrap();
        m.pokes.set_frozen(0, true);
        m.pokes.set_frozen(1, true);
        m.file_name = "dizzy5.pokes".into();
        m.say("2 ADDRESSES LEFT");
        let mut regs = Registers::new();
        regs.pc = 0x5B00;
        regs.sp = 0xFF40;
        regs.af = 0x0044;
        let mut o = Overlay::new(WIN_W, WIN_H);
        m.draw(&mut o, &mem, &regs);
        let mut ppm = format!("P6\n{} {}\n255\n", o.width, o.height).into_bytes();
        for p in o.pixels.chunks(4) {
            let a = p[3] as u32;
            for i in 0..3 {
                ppm.push(((p[i] as u32 * a + 18 * (255 - a)) / 255) as u8);
            }
        }
        std::fs::write(path, ppm).unwrap();
    }
}
