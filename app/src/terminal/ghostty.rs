//! Ghostty's engine: understands what programs print, and knows what they expect for keys, the mouse and
//! pasting. Its types stay in this file, so that another engine could take its place.

use std::time::{Duration, Instant};

use anyhow::Result;
use libghostty_vt::color::{self, PaletteIndex};
use libghostty_vt::fmt::{Format, Formatter};
use libghostty_vt::mode::Mode;
use libghostty_vt::paste::Options;
use libghostty_vt::point::{Coordinate, Point};
use libghostty_vt::render::{CellIterator, RenderState, RowIterator};
use libghostty_vt::report::SizeReportSize;
use libghostty_vt::screen::{CellWide, Screen};
use libghostty_vt::style::Underline;
use libghostty_vt::terminal::{CursorStyle, ScrollViewport, Terminal};
use libghostty_vt::{effect, key, mouse};
use rune::{Key, KeyEvent, Mods};

use super::{At, Cell, Cursor, Line, Mouse, Rgb, Shape, Size, Theme, Unit};

/// How long a program may hold back drawing.
const HOLD: Duration = Duration::from_millis(150);

struct Handler {
    size: Size,
    replies: Vec<u8>,
    copied: Option<String>,
}

impl effect::OnPtyWrite for Handler {
    fn on_pty_write(&mut self, _: &Terminal<'_>, data: &[u8]) {
        self.replies.extend(data);
    }
}

/// Programs may set the clipboard, as tmux does with what is selected in it. They can't read it.
impl effect::OnClipboardWrite for Handler {
    fn on_clipboard_write<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        write: effect::ClipboardWrite<'t>,
    ) -> effect::Replied {
        let text = write.contents().find(|c| c.mime.starts_with(b"text/plain") || c.mime.is_empty());
        let text = text.and_then(|c| String::from_utf8(c.data.to_vec()).ok()).filter(|t| !t.is_empty());
        let result = if text.is_some() { Ok(()) } else { Err(effect::ClipboardWriteError::Unsupported) };
        self.copied = text.or(self.copied.take());
        write.reply(result).finish()
    }
}

impl effect::OnSize for Handler {
    fn on_size(&mut self, _: &Terminal<'_>) -> Option<SizeReportSize> {
        let Size { cols, rows, cell } = self.size;
        Some(SizeReportSize { rows, columns: cols, cell_width: cell.0.into(), cell_height: cell.1.into() })
    }
}

impl effect::OnDeviceAttributes for Handler {
    fn on_device_attributes(&mut self, _: &Terminal<'_>) -> Option<effect::DeviceAttributes> {
        Some(effect::DeviceAttributes {
            primary: effect::PrimaryDeviceAttributes::new(
                effect::ConformanceLevel::VT220,
                &[effect::DeviceAttributeFeature::ANSI_COLOR],
            ),
            secondary: effect::SecondaryDeviceAttributes {
                device_type: effect::DeviceType::VT220,
                firmware_version: 1,
                rom_cartridge: 0,
            },
            tertiary: effect::TertiaryDeviceAttributes::default(),
        })
    }
}

pub struct Ghostty {
    terminal: Terminal<'static>,
    screen: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    keys: key::Encoder<'static>,
    press: key::Event<'static>,
    mice: mouse::Encoder<'static>,
    click: mouse::Event<'static>,
    size: Size,
    held: Option<Instant>,
    cursor: Option<Cursor>,
    line: Line,
}

fn rgb(c: color::Rgb) -> Rgb {
    [c.r, c.g, c.b]
}

fn theirs([r, g, b]: Rgb) -> color::Rgb {
    color::Rgb { r, g, b }
}

impl Ghostty {
    pub fn new(size: Size, theme: &Theme) -> Result<Ghostty> {
        let mut terminal = Terminal::new(size.cols, size.rows)?;
        terminal
            .set_scrollback_max_lines(Some(10_000))?
            // Its default keeps less than a thousand lines.
            .set_scrollback_max_bytes(Some(usize::MAX))?;
        set_colors(&mut terminal, theme)?;
        // Joined emoji take one place, as in the Ghostty app.
        terminal.set_mode(Mode::GRAPHEME_CLUSTER, true)?;
        terminal
            .register_effects(Handler { size, replies: Vec::new(), copied: None })?
            .with_on_pty_write()?
            .with_on_clipboard_write()?
            .with_on_size()?
            .with_on_device_attributes()?;
        let mut ghostty = Ghostty {
            terminal,
            screen: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            keys: key::Encoder::new()?,
            press: key::Event::new()?,
            mice: mouse::Encoder::new()?,
            click: mouse::Event::new()?,
            size,
            held: None,
            cursor: None,
            line: Line::default(),
        };
        ghostty.resize(size);
        Ok(ghostty)
    }

    pub fn set_theme(&mut self, theme: &Theme) {
        report(set_colors(&mut self.terminal, theme));
    }

    fn try_draw(&mut self, row: &mut dyn FnMut(usize, &Line)) -> Result<()> {
        let snapshot = self.screen.update(&self.terminal)?;
        let colors = snapshot.colors()?;
        let (foreground, background) = (rgb(colors.foreground), rgb(colors.background));
        let cursor = snapshot.cursor()?;
        self.cursor = cursor.viewport.filter(|_| cursor.visible).map(|at| Cursor {
            col: at.x,
            row: at.y,
            shape: match cursor.visual_style {
                CursorStyle::Bar => Shape::Bar,
                CursorStyle::Underline => Shape::Underline,
                _ => Shape::Block,
            },
        });
        let mut rows = self.rows.update(&snapshot)?;
        while let Some((y, dirty)) = rows.next_dirty() {
            self.line.clear();
            let mut cells = self.cells.update(dirty)?;
            while let Some(cell) = cells.next() {
                let width = match cell.raw_cell()?.wide()? {
                    CellWide::SpacerTail => continue,
                    CellWide::Wide => 2,
                    _ => 1,
                };
                let start = self.line.text.len();
                if cell.graphemes_len()? > 0 {
                    // Replaces what the buffer holds.
                    let mut text = String::new();
                    cell.graphemes_utf8(&mut text)?;
                    self.line.text.push_str(&text);
                }
                if self.line.text.len() == start {
                    self.line.text.push(' ');
                }
                let mut fg = cell.fg_color()?.map_or(foreground, rgb);
                let mut bg = cell.bg_color()?.map(rgb);
                let mut look = Cell { width, selected: cell.is_selected()?, ..Cell::default() };
                if cell.has_styling()? {
                    let style = cell.style()?;
                    if style.inverse {
                        let back = bg.unwrap_or(background);
                        (fg, bg) = (back, Some(fg));
                    }
                    if style.invisible {
                        fg = bg.unwrap_or(background);
                    }
                    look.bold = style.bold;
                    look.dim = style.faint;
                    look.italic = style.italic;
                    look.underline = style.underline != Underline::None;
                    look.strike = style.strikethrough;
                }
                self.line.cells.push(Cell { end: self.line.text.len() as u32, fg, bg, ..look });
            }
            row(y.into(), &self.line);
        }
        snapshot.clean()?;
        Ok(())
    }

    fn try_select(&mut self, from: At, to: At, unit: Unit) -> Result<()> {
        let terminal = &self.terminal;
        let at = |(x, y): At| {
            terminal.grid_ref(Point::Viewport(Coordinate { x: x.min(self.size.cols - 1), y: y.into() }))
        };
        let selection = match unit {
            Unit::Character => Some(terminal.select(at(from)?, at(to)?, false)),
            Unit::Word => terminal.select_word(at(to)?).finish()?,
            Unit::Line => terminal.select_line(at(to)?).finish()?,
        };
        terminal.set_selection(selection)?;
        Ok(())
    }

    fn try_selected(&mut self) -> Result<Option<String>> {
        let Some(selection) = self.terminal.selection()? else { return Ok(None) };
        let mut formatter = Formatter::new(&self.terminal)?;
        formatter.set_format(Format::Plain)?.set_unwrap(true)?.set_trim(true)?;
        formatter.set_selection(Some(selection))?;
        let mut text = vec![0; formatter.format_len()?];
        let length = formatter.format_buf(&mut text)?;
        text.truncate(length);
        Ok(Some(String::from_utf8_lossy(&text).into_owned()))
    }
}

fn set_colors(terminal: &mut Terminal<'_>, theme: &Theme) -> Result<()> {
    let mut colors = terminal.default_color_palette()?;
    for i in 0..=255 {
        colors.set(PaletteIndex(i), theirs(theme.palette(i)));
    }
    terminal
        .set_default_fg_color(Some(theirs(theme.foreground)))?
        .set_default_bg_color(Some(theirs(theme.background)))?
        .set_default_cursor_color(Some(theirs(theme.cursor)))?
        .set_default_color_palette(Some(colors))?;
    Ok(())
}

fn mods(mods: Mods) -> key::Mods {
    let mut theirs = key::Mods::empty();
    theirs.set(key::Mods::SHIFT, mods.shift);
    theirs.set(key::Mods::ALT, mods.alt);
    theirs.set(key::Mods::CTRL, mods.ctrl);
    theirs
}

/// The key, and the character it types without modifiers.
fn physical(key: &Key) -> Option<(key::Key, char)> {
    use key::Key as K;
    const LETTERS: [K; 26] = [
        K::A,
        K::B,
        K::C,
        K::D,
        K::E,
        K::F,
        K::G,
        K::H,
        K::I,
        K::J,
        K::K,
        K::L,
        K::M,
        K::N,
        K::O,
        K::P,
        K::Q,
        K::R,
        K::S,
        K::T,
        K::U,
        K::V,
        K::W,
        K::X,
        K::Y,
        K::Z,
    ];
    const DIGITS: [K; 10] = [
        K::Digit0,
        K::Digit1,
        K::Digit2,
        K::Digit3,
        K::Digit4,
        K::Digit5,
        K::Digit6,
        K::Digit7,
        K::Digit8,
        K::Digit9,
    ];
    const FUNCTIONS: [K; 12] =
        [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F11, K::F12];
    let named = |key| Some((key, '\0'));
    match key {
        Key::Enter => named(K::Enter),
        Key::Tab => named(K::Tab),
        Key::Backspace => named(K::Backspace),
        Key::Escape => named(K::Escape),
        Key::Up => named(K::ArrowUp),
        Key::Down => named(K::ArrowDown),
        Key::Left => named(K::ArrowLeft),
        Key::Right => named(K::ArrowRight),
        Key::Home => named(K::Home),
        Key::End => named(K::End),
        Key::Insert => named(K::Insert),
        Key::Delete => named(K::Delete),
        Key::PageUp => named(K::PageUp),
        Key::PageDown => named(K::PageDown),
        Key::Function(n @ 1..=12) => named(FUNCTIONS[usize::from(n - 1)]),
        Key::Text(text) => {
            let c = text.chars().next()?.to_lowercase().next()?;
            let key = match c {
                'a'..='z' => LETTERS[(c as u8 - b'a') as usize],
                '0'..='9' => DIGITS[(c as u8 - b'0') as usize],
                ' ' => K::Space,
                '[' => K::BracketLeft,
                ']' => K::BracketRight,
                '\\' => K::Backslash,
                '/' => K::Slash,
                '-' => K::Minus,
                _ => K::Unidentified,
            };
            Some((key, c))
        }
        _ => None,
    }
}

impl Ghostty {
    pub fn write(&mut self, bytes: &[u8]) {
        self.terminal.vt_write(bytes);
    }

    pub fn resize(&mut self, size: Size) {
        self.size = size;
        if let Ok(handler) = self.terminal.effect_handler_mut::<Handler>() {
            handler.size = size;
        }
        let (width, height) = (u32::from(size.cell.0), u32::from(size.cell.1));
        report(self.terminal.resize(size.cols, size.rows, width, height));
        report(self.mice.set_size(mouse::EncoderSize {
            screen_width: width * u32::from(size.cols),
            screen_height: height * u32::from(size.rows),
            cell_width: width,
            cell_height: height,
            padding_top: 0,
            padding_bottom: 0,
            padding_left: 0,
            padding_right: 0,
        }));
    }

    /// Calls `row` with each row that changed since the last call. False while the program asks not to be
    /// drawn, because it is in the middle of an update.
    pub fn draw(&mut self, row: &mut dyn FnMut(usize, &Line)) -> bool {
        // The engine applies an unfinished update at once, and leaves holding it back to us.
        if self.terminal.mode(Mode::SYNC_OUTPUT).unwrap_or(false) {
            if self.held.get_or_insert_with(Instant::now).elapsed() < HOLD {
                return false;
            }
        } else {
            self.held = None;
        }
        report(self.try_draw(row));
        true
    }

    /// `None` while the program hides it, or when it is scrolled out of view.
    pub fn cursor(&mut self) -> Option<Cursor> {
        self.cursor
    }

    /// Moves through the lines that left the screen; positive goes back.
    pub fn scroll(&mut self, lines: i32) {
        report(self.terminal.scroll_viewport(ScrollViewport::Delta(-lines as isize)));
    }

    pub fn scroll_to_end(&mut self) {
        report(self.terminal.scroll_viewport(ScrollViewport::Bottom));
    }

    /// Appends what the program gets for a key.
    pub fn key(&mut self, event: &KeyEvent, out: &mut Vec<u8>) {
        let Some((key, plain)) = physical(&event.key) else { return };
        let mut held = mods(event.mods);
        let text = match &event.key {
            Key::Text(text) if !event.mods.ctrl => {
                // Shift and Option already chose the character.
                held = key::Mods::empty();
                Some(text.as_str())
            }
            // The engine works out the control character from it.
            Key::Text(text) => Some(text.as_str()),
            _ => None,
        };
        self.press
            .set_action(key::Action::Press)
            .set_key(key)
            .set_mods(held)
            .set_consumed_mods(key::Mods::empty())
            .set_unshifted_codepoint(plain)
            .set_utf8(text);
        report(self.keys.set_options_from_terminal(&self.terminal).encode_to_vec(&self.press, out));
    }

    /// The answer comes with [`Ghostty::replies`].
    pub fn paste(&mut self, text: &str) {
        let kinds = [effect::ClipboardMime::new(b"text/plain")];
        let read = |_: &[u8], out: &mut dyn std::io::Write| out.write_all(text.as_bytes());
        report(self.terminal.paste(Options::new().with_allow_unsafe(true), &kinds, read));
    }

    /// Whether the program wants the mouse for itself.
    pub fn wants_mouse(&self) -> bool {
        self.terminal.is_mouse_tracking().unwrap_or(false)
    }

    /// Whether the wheel means the arrow keys, as in a pager.
    pub fn wheel_is_arrows(&self) -> bool {
        self.terminal.active_screen().is_ok_and(|s| s == Screen::Alternate)
            && self.terminal.mode(Mode::ALT_SCROLL).unwrap_or(false)
    }

    pub fn mouse(&mut self, mouse: Mouse, (col, row): At, held: Mods, out: &mut Vec<u8>) {
        let (action, button) = match mouse {
            Mouse::Press => (mouse::Action::Press, mouse::Button::Left),
            Mouse::Drag => (mouse::Action::Motion, mouse::Button::Left),
            Mouse::Release => (mouse::Action::Release, mouse::Button::Left),
            Mouse::WheelUp => (mouse::Action::Press, mouse::Button::Four),
            Mouse::WheelDown => (mouse::Action::Press, mouse::Button::Five),
        };
        let middle = |at: u16, size: u16| (f32::from(at) + 0.5) * f32::from(size);
        let (x, y) = (middle(col, self.size.cell.0), middle(row, self.size.cell.1));
        self.click.set_action(action).set_button(Some(button)).set_mods(mods(held));
        self.click.set_position(mouse::Position { x, y });
        let encoder = self.mice.set_options_from_terminal(&self.terminal);
        encoder.set_any_button_pressed(mouse == Mouse::Drag);
        report(encoder.encode_to_vec(&self.click, out));
    }

    pub fn select(&mut self, from: At, to: At, unit: Unit) {
        report(self.try_select(from, to, unit));
    }

    pub fn clear_selection(&mut self) {
        report(self.terminal.set_selection(None).map(drop));
    }

    pub fn selected(&mut self) -> Option<String> {
        self.try_selected().ok().flatten().filter(|text| !text.is_empty())
    }

    /// Answers to questions of the program, to send back to it.
    pub fn replies(&mut self) -> Vec<u8> {
        self.terminal
            .effect_handler_mut::<Handler>()
            .map(|h| std::mem::take(&mut h.replies))
            .unwrap_or_default()
    }

    /// What the program put on the clipboard.
    pub fn copied(&mut self) -> Option<String> {
        self.terminal.effect_handler_mut::<Handler>().ok()?.copied.take()
    }

    /// The address a program gave the text at `at`, as `ls --hyperlink` does.
    pub fn link(&self, (x, y): At) -> Option<String> {
        let at = self.terminal.grid_ref(Point::Viewport(Coordinate { x, y: y.into() })).ok()?;
        let mut address = vec![0; 4096];
        let length = at.hyperlink_uri(&mut address).ok().filter(|length| *length > 0)?;
        address.truncate(length);
        String::from_utf8(address).ok()
    }
}

/// The terminal goes on after a failed call: the next output usually puts it right.
fn report<T, E: std::fmt::Display>(result: Result<T, E>) {
    if let Err(e) = result {
        eprintln!("libghostty: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { cols: 20, rows: 3, cell: (8, 17) };

    #[test]
    fn programs_can_set_the_clipboard_but_not_read_it() {
        let mut engine = Ghostty::new(SIZE, Theme::of(true)).unwrap();
        engine.write(b"\x1b]52;c;aGVsbG8=\x07");
        assert_eq!((engine.copied().as_deref(), engine.copied()), (Some("hello"), None));
        engine.write(b"\x1b]52;c;?\x07");
        assert!(engine.replies().is_empty());
    }

    #[test]
    fn a_new_theme_changes_what_is_on_the_screen() {
        let mut engine = Ghostty::new(SIZE, Theme::of(true)).unwrap();
        engine.write(b"\x1b[31mred\x1b[0m \x1b[38;2;1;2;3mown");
        let colors = |engine: &mut Ghostty| {
            let mut found = Vec::new();
            engine.draw(&mut |y, line| {
                if y == 0 {
                    found = [0, 4].map(|x| line.cells[x].fg).into();
                }
            });
            found
        };
        assert_eq!(colors(&mut engine), [Theme::of(true).palette(1), [1, 2, 3]]);
        engine.set_theme(Theme::of(false));
        assert_eq!(colors(&mut engine), [Theme::of(false).palette(1), [1, 2, 3]]);
    }

    #[test]
    fn an_unfinished_update_is_held_back_for_a_moment() {
        let mut engine = Ghostty::new(SIZE, Theme::of(true)).unwrap();
        engine.write(b"\x1b[?2026hhalf");
        assert!(!engine.draw(&mut |_, _| panic!("drawn too early")));
        engine.write(b" done\x1b[?2026l");
        assert!(engine.draw(&mut |_, _| ()));
    }

    #[test]
    fn a_link_with_an_address_of_its_own_is_found() {
        let mut engine = Ghostty::new(SIZE, Theme::of(true)).unwrap();
        engine.write(b"a \x1b]8;;https://a.dev\x1b\\link\x1b]8;;\x1b\\");
        assert_eq!((engine.link((0, 0)), engine.link((3, 0)).as_deref()), (None, Some("https://a.dev")));
    }
}
