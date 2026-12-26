//! Turns a line of cells into a row of Rune's grid.

use std::sync::LazyLock;

use rune::{Color, GridRow, LineCap, Path, Shape as Vector, Span, TextDecoration, TextStyle};

use super::{Cell, Cursor, Font, Line, Rgb, Shape, Theme};

fn color([r, g, b]: Rgb) -> Color {
    Color::srgb_u8(r, g, b)
}

/// Two thirds of `a`, one third of `b`.
fn dimmed(a: Rgb, b: Rgb) -> Rgb {
    std::array::from_fn(|i| ((u16::from(a[i]) * 2 + u16::from(b[i])) / 3) as u8)
}

/// Characters the font surely has at the width of a cell. Others get a place of their own.
fn is_plain(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(' '..='~' | '\u{a1}'..='\u{24f}' | '\u{370}'..='\u{4ff}'), None)
    )
}

pub fn row(line: &Line, cursor: Option<Cursor>, font: &Font, theme: &Theme) -> GridRow {
    let mut row = Row { text: String::with_capacity(line.cells.len()), ..Row::default() };
    let block = cursor.filter(|cursor| cursor.shape == Shape::Block).map(|cursor| cursor.col);
    for (col, cell, content) in line.iter() {
        let (ink, fill) = colors(cell, block == Some(col), theme);
        if let Some(fill) = fill {
            row.fill(col, col + u16::from(cell.width), fill);
        }
        row.write(col, cell, content, ink, font);
    }
    if let Some(cursor) = cursor {
        row.point(cursor, color(theme.cursor), font);
    }
    row.finish(font.style)
}

/// The colors of a cell's text and of what is behind it.
fn colors(cell: &Cell, under_block: bool, theme: &Theme) -> (Rgb, Option<Rgb>) {
    if under_block {
        return (theme.background, Some(theme.cursor));
    }
    let ink = if cell.dim { dimmed(cell.fg, cell.bg.unwrap_or(theme.background)) } else { cell.fg };
    (ink, if cell.selected { Some(theme.selection) } else { cell.bg })
}

/// The parts of a row, which come in cell by cell.
#[derive(Default)]
struct Row {
    /// With spaces for what is drawn or placed.
    text: String,
    spans: Vec<Span>,
    /// Color, bold, italic and underlined, as the last span has it.
    look: Option<(Rgb, bool, bool, bool)>,
    strikes: Vec<TextDecoration>,
    /// What is behind the text, from one column to before another.
    fills: Vec<(u16, u16, Rgb)>,
    /// Characters with a place of their own: column and width come first.
    placed: Vec<(u16, u16, String, TextStyle, Color)>,
    /// Lines, blocks and the cursor.
    over: Vector,
}

impl Row {
    fn fill(&mut self, start: u16, end: u16, fill: Rgb) {
        match self.fills.last_mut() {
            Some(run) if run.1 == start && run.2 == fill => run.1 = end,
            _ => self.fills.push((start, end, fill)),
        }
    }

    fn write(&mut self, col: u16, cell: &Cell, content: &str, ink: Rgb, font: &Font) {
        let start = self.text.len();
        if is_plain(content) {
            self.text.push_str(content);
        } else {
            (0..cell.width).for_each(|_| self.text.push(' '));
            self.place(col, cell, content, color(ink), font);
        }
        self.style(start, cell, ink);
        if cell.strike {
            self.strikes.push(TextDecoration::strikethrough(start..self.text.len()));
        }
    }

    /// Draws the content of a cell, or gives it a place of its own.
    fn place(&mut self, col: u16, cell: &Cell, content: &str, ink: Color, font: &Font) {
        let mut chars = content.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && draw(&mut self.over, c, f32::from(col) * font.width, font, ink).is_some()
        {
            return;
        }
        let icon = content.starts_with(|c| matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}'));
        let mut style = if icon { font.icons } else { font.style };
        if cell.bold {
            style.weight = 700.0;
        }
        self.placed.push((col, cell.width.into(), content.to_owned(), style, ink));
    }

    /// Has the text from `start` on look as its cell says.
    fn style(&mut self, start: usize, cell: &Cell, ink: Rgb) {
        let look = Some((ink, cell.bold, cell.italic, cell.underline));
        if let Some(span) = self.spans.last_mut().filter(|_| self.look == look) {
            span.end = self.text.len() as u32;
            return;
        }
        let mut span = Span::new(start, self.text.len()).color(color(ink));
        if cell.bold {
            span = span.weight(700.0);
        }
        if cell.italic {
            span = span.italic();
        }
        span.underline = cell.underline.then(|| color(ink));
        self.spans.push(span);
        self.look = look;
    }

    /// Draws the cursor, unless it is a block: that is in the colors of its cell.
    fn point(&mut self, cursor: Cursor, ink: Color, font: &Font) {
        let x = f32::from(cursor.col) * font.width;
        let rect = match cursor.shape {
            Shape::Block => return,
            Shape::Bar => [x, 0.0, 2.0, font.height],
            Shape::Underline => [x, font.height - 2.0, font.width, 2.0],
        };
        self.over = std::mem::take(&mut self.over).rect(rect, ink);
    }

    fn finish(self, style: TextStyle) -> GridRow {
        let mut row = GridRow::new(self.text, self.spans, style).text_decorations(self.strikes);
        for (start, end, fill) in self.fills {
            row = row.fill(start, end, color(fill));
        }
        for (col, width, content, style, ink) in self.placed {
            row = row.cell(col, width, content, style, ink);
        }
        row.shape(self.over)
    }
}

/// Characters of lines, thin and thick, by where they go from the middle of a cell: to its top, bottom,
/// left and right.
const LINES: [(&str, &str, [u8; 4]); 15] = [
    ("─╌┄┈", "━╍┅┉", [0, 0, 1, 1]),
    ("│╎┆┊", "┃╏┇┋", [1, 1, 0, 0]),
    ("┌", "┏", [0, 1, 0, 1]),
    ("┐", "┓", [0, 1, 1, 0]),
    ("└", "┗", [1, 0, 0, 1]),
    ("┘", "┛", [1, 0, 1, 0]),
    ("├", "┣", [1, 1, 0, 1]),
    ("┤", "┫", [1, 1, 1, 0]),
    ("┬", "┳", [0, 1, 1, 1]),
    ("┴", "┻", [1, 0, 1, 1]),
    ("┼", "╋", [1, 1, 1, 1]),
    ("╴", "", [0, 0, 1, 0]),
    ("╵", "", [1, 0, 0, 0]),
    ("╶", "", [0, 0, 0, 1]),
    ("╷", "", [0, 1, 0, 0]),
];

/// The strokes of each character from `─` on. A search in [`LINES`] takes too long for rows full of them.
static STROKES: LazyLock<[[u8; 4]; 128]> = LazyLock::new(|| {
    let mut strokes = [[0; 4]; 128];
    for (thin, thick, sides) in LINES {
        for (characters, width) in [(thin, 1), (thick, 2)] {
            for c in characters.chars() {
                strokes[c as usize - '─' as usize] = sides.map(|side| side * width);
            }
        }
    }
    strokes
});

/// How wide the strokes of a line are to each side, in the order of [`LINES`]: 0 none, 1 thin, 2 thick.
fn strokes(c: char) -> Option<[u8; 4]> {
    let strokes = STROKES.get((c as usize).checked_sub('─' as usize)?)?;
    (*strokes != [0; 4]).then_some(*strokes)
}

/// The quarters of a cell that the characters from `▖` to `▟` fill: the upper two, then the lower two.
const QUARTERS: [[bool; 4]; 10] = [
    [false, false, true, false], // ▖
    [false, false, false, true], // ▗
    [true, false, false, false], // ▘
    [true, false, true, true],   // ▙
    [true, false, false, true],  // ▚
    [true, true, true, false],   // ▛
    [true, true, false, true],   // ▜
    [false, true, false, false], // ▝
    [false, true, true, false],  // ▞
    [false, true, true, true],   // ▟
];

/// Parts of a cell that block characters fill: left, top, right and bottom, as fractions.
fn blocks(c: char) -> Option<Vec<[f32; 4]>> {
    Some(match c {
        '▀' => vec![[0.0, 0.0, 1.0, 0.5]],
        '▁'..='█' => vec![[0.0, 1.0 - (c as u32 - 0x2580) as f32 / 8.0, 1.0, 1.0]],
        '▉'..='▏' => vec![[0.0, 0.0, (0x2590 - c as u32) as f32 / 8.0, 1.0]],
        '▐' => vec![[0.5, 0.0, 1.0, 1.0]],
        '▔' => vec![[0.0, 0.0, 1.0, 0.125]],
        '▕' => vec![[0.875, 0.0, 1.0, 1.0]],
        '▖'..='▟' => {
            let places =
                [[0.0, 0.0, 0.5, 0.5], [0.5, 0.0, 1.0, 0.5], [0.0, 0.5, 0.5, 1.0], [0.5, 0.5, 1.0, 1.0]];
            let filled = places.into_iter().zip(QUARTERS[c as usize - '▖' as usize]);
            filled.filter(|(_, is_filled)| *is_filled).map(|(place, _)| place).collect()
        }
        _ => return None,
    })
}

/// Draws lines and blocks, which must meet across cells. `None` for other characters.
fn draw(over: &mut Vector, c: char, x: f32, font: &Font, ink: Color) -> Option<()> {
    let (w, h) = (font.width, font.height);
    let shape = std::mem::take(over);
    *over = if let Some(arms) = strokes(c) {
        draw_line(shape, arms, x, font, ink)
    } else if let Some(parts) = blocks(c) {
        let rect = |[l, t, r, b]: [f32; 4]| [x + l * w, t * h, (r - l) * w, (b - t) * h];
        parts.into_iter().fold(shape, |shape, part| shape.rect(rect(part), ink))
    } else if let '░' | '▒' | '▓' = c {
        let share = (c as u32 - 0x2590) as f32 / 4.0;
        shape.rect([x, 0.0, w, h], ink.alpha(share))
    } else if let '╭' | '╮' | '╯' | '╰' = c {
        shape.stroke_path(&corner(c, x, font), 1.0, LineCap::Butt, ink)
    } else {
        *over = shape;
        return None;
    };
    Some(())
}

/// Where the lines of a cell at `x` meet. On whole points, so that they are sharp.
fn middle(x: f32, font: &Font) -> (f32, f32) {
    ((x + font.width / 2.0).floor(), (font.height / 2.0).floor())
}

/// Adds the strokes of a line to `shape`, with their widths as [`strokes`] has them.
fn draw_line(shape: Vector, arms: [u8; 4], x: f32, font: &Font, ink: Color) -> Vector {
    let (mx, my) = middle(x, font);
    let [up, down, left, right] = arms.map(f32::from);
    let parts = [
        (up, [mx, 0.0, up, my + up]),
        (down, [mx, my, down, font.height - my]),
        (left, [x, my, mx - x + left, left]),
        (right, [mx, my, x + font.width - mx, right]),
    ];
    let lines = parts.into_iter().filter(|(size, _)| *size > 0.0);
    lines.fold(shape, |shape, (_, rect)| shape.rect(rect, ink))
}

/// The way of a round corner: from the top or the bottom of the cell to one of its sides.
fn corner(c: char, x: f32, font: &Font) -> Path {
    let (mx, my) = middle(x, font);
    let (mid_x, mid_y) = (mx + 0.5, my + 0.5);
    let side = if matches!(c, '╭' | '╰') { x + font.width } else { x };
    let end = if matches!(c, '╭' | '╮') { font.height } else { 0.0 };
    let bend = font.width / 2.0;
    let toward = |from: f32, to: f32| from + bend.min((to - from).abs()) * (to - from).signum();
    Path::new()
        .move_to([mid_x, end])
        .line_to([mid_x, toward(mid_y, end)])
        .quad_to([mid_x, mid_y], [toward(mid_x, side), mid_y])
        .line_to([side, mid_y])
}
