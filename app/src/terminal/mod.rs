//! The terminal, in its tab or in a split: shows a tmux session of the project.

mod draw;
mod ghostty;
mod shell;

use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use anyhow::Result;
use rune::text::TextSystem;
use rune::{
    Color, Cx, Drag, El, Family, GridRow, Key, KeyEvent, Live, Mods, Phase, RetainedRegion, TextStyle, Tx,
    Waker, WheelEvent, el, grid,
};

use crate::state::App;
use ghostty::Ghostty;
use shell::Shell;

pub const KEY: &str = "terminal-screen";
const PADDING: f32 = 8.0;
/// Bytes taken in before the window is drawn again.
const BITE: usize = 1 << 20;
/// How long to wait before looking again at a program that holds drawing back.
const HOLD: Duration = Duration::from_millis(40);

type Rgb = [u8; 3];
/// Column and row on the screen.
type At = (u16, u16);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    cols: u16,
    rows: u16,
    /// Points of a cell, rounded.
    cell: (u16, u16),
}

struct Theme {
    foreground: Rgb,
    background: Rgb,
    cursor: Rgb,
    selection: Rgb,
    /// Black, red, green, yellow, blue, magenta, cyan and white, then their bright versions.
    base: [u32; 16],
}

static DARK: Theme = Theme {
    foreground: [0xe4, 0xe4, 0xe7],
    background: [0x18, 0x18, 0x1b],
    cursor: [0xe4, 0xe4, 0xe7],
    selection: [0x3b, 0x4f, 0x7a],
    base: [
        0x27272a, 0xf87171, 0x86d98a, 0xf5c45e, 0x7aa8f8, 0xc992f5, 0x5ed0d8, 0xd4d4d8, 0x71717a, 0xfca5a5,
        0xb0ebb2, 0xfcd98a, 0xa5c4fb, 0xddb8fa, 0x93e5ea, 0xfafafa,
    ],
};

static LIGHT: Theme = Theme {
    foreground: [0x27, 0x27, 0x2a],
    background: [0xfc, 0xfc, 0xfd],
    cursor: [0x27, 0x27, 0x2a],
    selection: [0xbf, 0xd4, 0xf7],
    base: [
        0x27272a, 0xc42b2b, 0x1f7a33, 0x8f6200, 0x2057c4, 0x8a35b8, 0x0c7580, 0xa1a1aa, 0x71717a, 0xdc3f3f,
        0x2b9444, 0xa87500, 0x3570e4, 0xa24fd0, 0x128f9c, 0xd4d4d8,
    ],
};

impl Theme {
    fn of(dark: bool) -> &'static Theme {
        if dark { &DARK } else { &LIGHT }
    }

    /// Color `index` of 256: ours, then the usual cube and grays.
    fn palette(&self, index: u8) -> Rgb {
        match index {
            0..16 => {
                let [_, r, g, b] = self.base[usize::from(index)].to_be_bytes();
                [r, g, b]
            }
            16..232 => {
                let i = index - 16;
                [i / 36, i / 6 % 6, i % 6].map(|v| if v == 0 { 0 } else { 55 + v * 40 })
            }
            _ => [8 + (index - 232) * 10; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cell {
    /// Where its text ends in [`Line::text`]; it starts where the cell before ends.
    end: u32,
    /// Columns: 1 or 2.
    width: u8,
    fg: Rgb,
    bg: Option<Rgb>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    selected: bool,
}

/// A row of the screen.
#[derive(Clone, Default, PartialEq)]
struct Line {
    text: String,
    cells: Vec<Cell>,
}

impl Line {
    fn clear(&mut self) {
        self.text.clear();
        self.cells.clear();
    }

    /// Each cell with its column and text.
    fn iter(&self) -> impl Iterator<Item = (u16, &Cell, &str)> {
        let (mut col, mut start) = (0, 0);
        self.cells.iter().map(move |cell| {
            let text = &self.text[start..cell.end as usize];
            let at = col;
            (start, col) = (cell.end as usize, col + u16::from(cell.width));
            (at, cell, text)
        })
    }

    /// The web address written at `col`.
    fn link(&self, col: u16) -> Option<&str> {
        let (_, cell, text) =
            self.iter().find(|(at, cell, _)| (*at..at + u16::from(cell.width)).contains(&col))?;
        let at = cell.end as usize - text.len();
        let starts = ["https://", "http://"].map(|scheme| self.text[..cell.end as usize].rfind(scheme));
        // The mouse may be on the scheme itself.
        let around = ["https://", "http://"].map(|scheme| {
            let from = self.text[..at].char_indices().rev().nth(7).map_or(0, |(i, _)| i);
            self.text[from..].find(scheme).map(|i| from + i).filter(|start| *start <= at)
        });
        let start = starts.into_iter().chain(around).flatten().max()?;
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"'`|│".contains(c);
        let mut link = self.text[start..].split(ends).next()?;
        // Punctuation around an address isn't part of it, nor is a bracket that opens before it.
        while let Some(last) = link.chars().last() {
            let unopened = |open: char, close: char| {
                last == close && link.matches(close).count() > link.matches(open).count()
            };
            if !(".,;:!?*".contains(last) || unopened('(', ')') || unopened('[', ']') || unopened('{', '}')) {
                break;
            }
            link = &link[..link.len() - last.len_utf8()];
        }
        (start + link.len() > at).then_some(link)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Block,
    Bar,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cursor {
    col: u16,
    row: u16,
    shape: Shape,
}

#[derive(Clone, Copy, PartialEq)]
enum Mouse {
    Press,
    Drag,
    Release,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Character,
    Word,
    Line,
}

struct Font {
    style: TextStyle,
    /// For the private characters that prompts and editors use as icons.
    icons: TextStyle,
    width: f32,
    height: f32,
}

static FONT: LazyLock<Font> = LazyLock::new(|| {
    let style = TextStyle::new(13.0, 400.0).mono().lh(17.0);
    let width = TextSystem::default().measure(&"M".repeat(100), style, 2.0).0 / 100.0;
    let icons = icon_font().map_or(style, |name| style.family(Family::intern(&name)));
    Font { style, icons, width, height: 17.0 }
});

/// A font with icons that the user has installed: https://www.nerdfonts.com
fn icon_font() -> Option<String> {
    let home = std::env::var_os("HOME").map(|home| Path::new(&home).join("Library/Fonts"));
    let folders = home.into_iter().chain(["/Library/Fonts".into()]);
    let files = folders.filter_map(|dir| std::fs::read_dir(dir).ok()).flatten().flatten();
    let names = files.filter_map(|file| {
        let name = file.file_name().into_string().ok()?;
        let family = name.strip_suffix(".ttf")?.strip_suffix("-Regular")?.strip_suffix("NerdFontMono")?;
        Some(format!("{family} Nerd Font Mono"))
    });
    // The one with only icons is as good as any.
    names.min()
}

/// A tmux session and what it shows.
pub struct Screen {
    pub session: String,
    /// The program that shows it has ended: detached, or the session is over.
    pub ended: bool,
    engine: Ghostty,
    shell: Shell,
    size: Size,
    dark: bool,
    lines: Vec<Line>,
    rows: Vec<Rc<GridRow>>,
    /// Draws the rows without the rest of the window.
    region: RetainedRegion,
    cursor: Option<Cursor>,
    /// Points from the first cell to the cursor.
    caret: Live<[f32; 2]>,
    /// Where the pointer went down, and whether the program gets the mouse.
    pressed: Option<(At, bool)>,
    /// Points the wheel moved that don't fill a line yet.
    wheel: f32,
    waker: Waker,
}

impl Screen {
    /// Shows what `command` prints as the screen of `session`.
    pub fn run(
        command: &[String],
        session: &str,
        dir: &Path,
        size: Size,
        dark: bool,
        waker: Waker,
    ) -> Result<Screen> {
        let wake = waker.clone();
        Ok(Screen {
            session: session.to_owned(),
            ended: false,
            engine: Ghostty::new(size, Theme::of(dark))?,
            shell: Shell::start(command, dir, size, move || wake())?,
            size,
            dark,
            lines: Vec::new(),
            rows: Vec::new(),
            region: RetainedRegion::new(),
            cursor: None,
            caret: Live::new([0.0; 2]),
            pressed: None,
            wheel: 0.0,
            waker,
        })
    }

    /// The size that fits an area of the window.
    pub fn fitting(width: f32, height: f32) -> Size {
        let cells = |points: f32, cell: f32| ((points - 2.0 * PADDING) / cell).max(2.0) as u16;
        let Font { width: w, height: h, .. } = *FONT;
        Size { cols: cells(width, w), rows: cells(height, h), cell: (w.round() as u16, h.round() as u16) }
    }

    pub fn resize(&mut self, size: Size) {
        if self.size != size {
            self.size = size;
            self.engine.resize(size);
            self.shell.resize(size);
            self.lines.clear();
            self.rows.clear();
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        if self.dark != dark {
            self.dark = dark;
            self.engine.set_theme(Theme::of(dark));
            self.rows.clear();
        }
    }

    /// Takes in what was printed. True when the picture changed.
    pub fn refresh(&mut self) -> bool {
        let mut taken = 0;
        while taken < BITE && !self.ended {
            match self.shell.output().try_recv() {
                Ok(bytes) => {
                    taken += bytes.len();
                    self.engine.write(&bytes);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.ended = true,
            }
        }
        if taken > 0 {
            let replies = self.engine.replies();
            self.shell.send(&replies);
        }
        if taken >= BITE {
            (self.waker)();
        }
        self.build() || self.ended
    }

    /// Has the next frame draw the rows, and nothing else unless something else changed. False when
    /// the window doesn't show this screen yet, so that all of it has to be drawn.
    pub fn redraw(&self, tx: &mut Tx) -> bool {
        tx.invalidate_region(self.region.token());
        self.region.is_mounted()
    }

    /// Whether there is a place for input methods to show their choices.
    pub fn has_caret(&self) -> bool {
        self.cursor.is_some()
    }

    /// Builds the rows that changed. True when there were any.
    fn build(&mut self) -> bool {
        let mut changed = Vec::new();
        let lines = &mut self.lines;
        let drawn = self.engine.draw(&mut |y, line| {
            if lines.len() <= y {
                lines.resize(y + 1, Line::default());
            }
            // Programs also print what is there already.
            if lines[y] != *line {
                lines[y].clone_from(line);
                changed.push(y);
            }
        });
        if !drawn {
            // Nothing else may arrive to end the wait.
            let wake = self.waker.clone();
            std::thread::spawn(move || {
                std::thread::sleep(HOLD);
                wake();
            });
            return false;
        }
        let cursor = self.engine.cursor();
        if cursor != self.cursor {
            changed.extend([self.cursor, cursor].into_iter().flatten().map(|c| usize::from(c.row)));
            self.cursor = cursor;
            if let Some(Cursor { col, row, .. }) = cursor {
                self.caret.set([f32::from(col) * FONT.width, f32::from(row) * FONT.height]);
            }
        }
        if self.rows.len() < self.lines.len() {
            self.rows.clear();
            changed = (0..self.lines.len()).collect();
        }
        changed.sort_unstable();
        changed.dedup();
        for y in &changed {
            let Some(line) = self.lines.get(*y) else { continue };
            let cursor = cursor.filter(|c| usize::from(c.row) == *y);
            let row = Rc::new(draw::row(line, cursor, &FONT, Theme::of(self.dark)));
            match self.rows.get_mut(*y) {
                Some(old) => *old = row,
                None => self.rows.push(row),
            }
        }
        !changed.is_empty()
    }

    /// For input that makes the program answer: back to the last line, nothing selected.
    fn send(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.engine.scroll_to_end();
            self.engine.clear_selection();
            self.shell.send(bytes);
        }
    }

    pub fn key(&mut self, event: &KeyEvent) {
        let mut out = Vec::new();
        self.engine.key(event, &mut out);
        self.send(&out);
    }

    pub fn text(&mut self, text: &str) {
        self.send(text.as_bytes());
    }

    pub fn paste(&mut self, text: &str) {
        self.engine.paste(text);
        let out = self.engine.replies();
        self.send(&out);
    }

    /// What the user selected here, not what is selected inside tmux.
    pub fn selected(&mut self) -> Option<String> {
        self.engine.selected()
    }

    /// What a program put on the clipboard, as tmux does with what is selected in it.
    pub fn copied(&mut self) -> Option<String> {
        self.engine.copied()
    }

    fn at(&self, x: f32, y: f32) -> At {
        let cell = |at: f32, cell: f32, count: u16| ((at.max(0.0) / cell) as u16).min(count - 1);
        (cell(x, FONT.width, self.size.cols), cell(y, FONT.height, self.size.rows))
    }

    fn drag(&mut self, drag: &Drag, mods: Mods) {
        let at = self.at(drag.x, drag.y);
        // Shift selects even when the program wants the mouse.
        let program = match (drag.phase, self.pressed) {
            (Phase::Down, _) => self.engine.wants_mouse() && !mods.shift,
            (_, Some((_, program))) => program,
            // The press opened a link.
            (_, None) => return,
        };
        if program {
            self.pass_on(drag.phase, at, mods);
        } else {
            self.select(drag, at);
        }
        self.pressed = (drag.phase != Phase::Up).then_some((at, program));
    }

    /// Tells the program about the mouse. Not when it moved within a cell.
    fn pass_on(&mut self, phase: Phase, at: At, mods: Mods) {
        let mouse = match phase {
            Phase::Down => Mouse::Press,
            Phase::Move if self.pressed.is_some_and(|(last, _)| last == at) => return,
            Phase::Move => Mouse::Drag,
            Phase::Up => Mouse::Release,
        };
        let mut out = Vec::new();
        self.engine.mouse(mouse, at, mods, &mut out);
        self.shell.send(&out);
    }

    /// Selects from where the mouse went down to `at`: characters, or words and lines with more clicks.
    fn select(&mut self, drag: &Drag, at: At) {
        let from = self.at(drag.start_x, drag.start_y);
        let unit = [Unit::Character, Unit::Word, Unit::Line][(drag.clicks.clamp(1, 3) - 1) as usize];
        match drag.phase {
            Phase::Down if unit == Unit::Character => self.engine.clear_selection(),
            Phase::Down => self.engine.select(at, at, unit),
            Phase::Move => self.engine.select(from, at, unit),
            Phase::Up => {}
        }
    }

    /// The web address at a point of the screen.
    fn link(&self, x: f32, y: f32) -> Option<String> {
        let at = self.at(x, y);
        let written = || self.lines.get(usize::from(at.1))?.link(at.0).map(str::to_owned);
        // A program could name anything here, such as a file or another app.
        let given =
            self.engine.link(at).filter(|link| link.starts_with("https://") || link.starts_with("http://"));
        given.or_else(written)
    }

    fn wheel(&mut self, event: WheelEvent) {
        self.wheel += event.dy;
        let lines = (self.wheel / FONT.height) as i32;
        self.wheel -= lines as f32 * FONT.height;
        let mut out = Vec::new();
        if self.engine.wants_mouse() {
            let mouse = if lines > 0 { Mouse::WheelUp } else { Mouse::WheelDown };
            let at = self.at(event.x, event.y);
            (0..lines.abs()).for_each(|_| self.engine.mouse(mouse, at, event.mods, &mut out));
        } else if self.engine.wheel_is_arrows() {
            let key = KeyEvent::from(if lines > 0 { Key::Up } else { Key::Down });
            (0..lines.abs()).for_each(|_| self.engine.key(&key, &mut out));
        } else {
            self.engine.scroll(lines);
        }
        self.shell.send(&out);
    }
}

/// The rows. All that is drawn anew when a program prints, so nothing else may depend on them.
fn rows(s: &App, _: &mut Cx<App>) -> El {
    let Some(screen) = &s.screen else { return el() };
    let grid = grid(screen.size.cols, FONT.width, FONT.height, screen.rows.clone());
    match screen.cursor {
        Some(cursor) => grid.grid_caret(cursor.col, cursor.row),
        None => grid,
    }
}

/// Fills what is left of the page. Its size decides the size of the terminal.
pub fn view(s: &App) -> El {
    let screen = s.screen.as_ref();
    // Accents and other input methods show their choices there. A region can't hold that, so it is
    // moved instead of built again. Below the rows, which get the mouse.
    let caret = screen.filter(|screen| screen.has_caret()).map(|screen| {
        el().pin(Some(PADDING), Some(PADDING), None, None)
            .size(FONT.width, FONT.height)
            .live_offset(&screen.caret)
            .ime_cursor()
    });
    let rows = screen.map(|screen| {
        let Size { cols, rows: count, .. } = screen.size;
        let rows = screen.region.view("terminal-rows", rows);
        // Without a fixed size, the whole window would be laid out again.
        let rows = rows.size(f32::from(cols) * FONT.width, f32::from(count) * FONT.height);
        rows.on_drag(|s: &mut App, drag: &mut Drag, tx: &mut Tx| {
            let mods = tx.mods();
            let Some(screen) = &mut s.screen else { return };
            if drag.phase == Phase::Down {
                tx.focus(KEY, false);
                tx.clear_text_selection();
                if mods.cmd {
                    screen.pressed = None;
                    if let Some(link) = screen.link(drag.x, drag.y) {
                        s.browse_to(link);
                    }
                    return;
                }
            }
            screen.drag(drag, mods);
            screen.build();
        })
        .on_wheel(|s: &mut App, event, _: &mut Tx| {
            if let Some(screen) = &mut s.screen {
                screen.wheel(event);
                screen.build();
            }
            true
        })
    });
    let [r, g, b] = Theme::of(s.dark.get()).background;
    el().key(KEY)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(PADDING)
        .fill(Color::srgb_u8(r, g, b))
        .focusable(true)
        .no_focus_ring()
        .on_layout(|s: &mut App, [_, _, width, height]: [f32; 4]| s.fit_terminal(width, height))
        .children(caret)
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_found_under_the_mouse() {
        let line = |text: &str| {
            let mut line = Line { text: text.into(), cells: Vec::new() };
            for (i, c) in text.char_indices() {
                let end = (i + c.len_utf8()) as u32;
                line.cells.push(Cell { end, width: if c > '\u{2e80}' { 2 } else { 1 }, ..Cell::default() });
            }
            line
        };
        let docs = line("漢 see (https://a.dev/x_(y)), http://b.dev. end");
        assert_eq!(docs.link(3), None, "before it");
        for col in [8, 12, 20, 26] {
            assert_eq!(docs.link(col), Some("https://a.dev/x_(y)"), "column {col}");
        }
        assert_eq!(docs.link(32), Some("http://b.dev"));
        assert_eq!((docs.link(43), docs.link(200)), (None, None), "after it");
        assert_eq!(line("[docs](https://a.dev)").link(12), Some("https://a.dev"));
        assert_eq!(line("no address").link(4), None);
    }
}
