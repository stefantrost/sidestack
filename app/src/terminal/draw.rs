//! Turns a line of cells into a row of Rune's grid.

use rune::{Color, GridRow, LineCap, Path, Shape as Vector, Span, TextDecoration, TextStyle};

use super::{Cursor, Font, Line, Rgb, Shape, Theme};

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
    let mut text = String::with_capacity(line.cells.len());
    let mut spans: Vec<Span> = Vec::new();
    let mut last = None;
    let mut fills: Vec<(u16, u16, Rgb)> = Vec::new();
    let mut placed = Vec::new();
    let mut strikes = Vec::new();
    let mut over = Vector::new();
    for (col, cell, content) in line.iter() {
        let on_block = cursor.is_some_and(|c| c.col == col && c.shape == Shape::Block);
        let back = cell.bg.unwrap_or(theme.background);
        let mut ink = if cell.dim { dimmed(cell.fg, back) } else { cell.fg };
        let mut fill = if cell.selected { Some(theme.selection) } else { cell.bg };
        if on_block {
            (ink, fill) = (theme.background, Some(theme.cursor));
        }
        let end = col + u16::from(cell.width);
        if let Some(fill) = fill {
            match fills.last_mut() {
                Some(run) if run.1 == col && run.2 == fill => run.1 = end,
                _ => fills.push((col, end, fill)),
            }
        }
        let start = text.len();
        let drawn = content.chars().next().filter(|_| content.chars().count() == 1);
        if is_plain(content) {
            text.push_str(content);
        } else {
            (0..cell.width).for_each(|_| text.push(' '));
            let x = f32::from(col) * font.width;
            match drawn.and_then(|c| draw(&mut over, c, x, font, color(ink))) {
                Some(()) => {}
                None => placed.push((col, cell.width.into(), content.to_owned(), cell.bold, color(ink))),
            }
        }
        let look = (ink, cell.bold, cell.italic, cell.underline);
        match spans.last_mut() {
            Some(span) if last == Some(look) => span.end = text.len() as u32,
            _ => {
                let mut span = Span::new(start, text.len()).color(color(ink));
                if cell.bold {
                    span = span.weight(700.0);
                }
                if cell.italic {
                    span = span.italic();
                }
                span.underline = cell.underline.then(|| color(ink));
                spans.push(span);
                last = Some(look);
            }
        }
        if cell.strike {
            strikes.push(TextDecoration::strikethrough(start..text.len()));
        }
    }
    if let Some(cursor) = cursor {
        let x = f32::from(cursor.col) * font.width;
        let ink = color(theme.cursor);
        over = match cursor.shape {
            Shape::Block => over,
            Shape::Bar => over.rect([x, 0.0, 2.0, font.height], ink),
            Shape::Underline => over.rect([x, font.height - 2.0, font.width, 2.0], ink),
        };
    }
    let mut row = GridRow::new(text, spans, font.style).text_decorations(strikes);
    for (start, end, fill) in fills {
        row = row.fill(start, end, color(fill));
    }
    for (col, width, content, bold, ink) in placed {
        let icon = content.starts_with(|c| matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}'));
        let style = if icon { font.icons } else { font.style };
        let style = TextStyle { weight: if bold { 700.0 } else { style.weight }, ..style };
        row = row.cell(col, width, content, style, ink);
    }
    row.shape(over)
}

/// Strokes from the middle of a cell to its top, bottom, left and right: 0 none, 1 thin, 2 thick.
fn strokes(c: char) -> Option<[u8; 4]> {
    Some(match c {
        '─' | '╌' | '┄' | '┈' => [0, 0, 1, 1],
        '│' | '╎' | '┆' | '┊' => [1, 1, 0, 0],
        '┌' => [0, 1, 0, 1],
        '┐' => [0, 1, 1, 0],
        '└' => [1, 0, 0, 1],
        '┘' => [1, 0, 1, 0],
        '├' => [1, 1, 0, 1],
        '┤' => [1, 1, 1, 0],
        '┬' => [0, 1, 1, 1],
        '┴' => [1, 0, 1, 1],
        '┼' => [1, 1, 1, 1],
        '╴' => [0, 0, 1, 0],
        '╵' => [1, 0, 0, 0],
        '╶' => [0, 0, 0, 1],
        '╷' => [0, 1, 0, 0],
        '━' | '╍' | '┅' | '┉' => [0, 0, 2, 2],
        '┃' | '╏' | '┇' | '┋' => [2, 2, 0, 0],
        '┏' => [0, 2, 0, 2],
        '┓' => [0, 2, 2, 0],
        '┗' => [2, 0, 0, 2],
        '┛' => [2, 0, 2, 0],
        '┣' => [2, 2, 0, 2],
        '┫' => [2, 2, 2, 0],
        '┳' => [0, 2, 2, 2],
        '┻' => [2, 0, 2, 2],
        '╋' => [2, 2, 2, 2],
        _ => return None,
    })
}

/// Parts of a cell that block characters fill: left, top, right and bottom, as fractions.
fn blocks(c: char) -> Option<Vec<[f32; 4]>> {
    let quarters = |parts: [bool; 4]| {
        let places = [[0.0, 0.0, 0.5, 0.5], [0.5, 0.0, 1.0, 0.5], [0.0, 0.5, 0.5, 1.0], [0.5, 0.5, 1.0, 1.0]];
        places.into_iter().zip(parts).filter(|(_, on)| *on).map(|(place, _)| place).collect()
    };
    Some(match c {
        '▀' => vec![[0.0, 0.0, 1.0, 0.5]],
        '▁'..='█' => vec![[0.0, 1.0 - (c as u32 - 0x2580) as f32 / 8.0, 1.0, 1.0]],
        '▉'..='▏' => vec![[0.0, 0.0, (0x2590 - c as u32) as f32 / 8.0, 1.0]],
        '▐' => vec![[0.5, 0.0, 1.0, 1.0]],
        '▔' => vec![[0.0, 0.0, 1.0, 0.125]],
        '▕' => vec![[0.875, 0.0, 1.0, 1.0]],
        '▖' => quarters([false, false, true, false]),
        '▗' => quarters([false, false, false, true]),
        '▘' => quarters([true, false, false, false]),
        '▙' => quarters([true, false, true, true]),
        '▚' => quarters([true, false, false, true]),
        '▛' => quarters([true, true, true, false]),
        '▜' => quarters([true, true, false, true]),
        '▝' => quarters([false, true, false, false]),
        '▞' => quarters([false, true, true, false]),
        '▟' => quarters([false, true, true, true]),
        _ => return None,
    })
}

/// Draws lines and blocks, which must meet across cells. `None` for other characters.
fn draw(over: &mut Vector, c: char, x: f32, font: &Font, ink: Color) -> Option<()> {
    let (w, h) = (font.width, font.height);
    let shape = std::mem::take(over);
    // On whole points, so that lines are sharp.
    let (mx, my) = ((x + w / 2.0).floor(), (h / 2.0).floor());
    let (result, shape) = if let Some(arms) = strokes(c) {
        let [up, down, left, right] = arms.map(f32::from);
        let parts = [
            (up, [mx, 0.0, up, my + up]),
            (down, [mx, my, down, h - my]),
            (left, [x, my, mx - x + left, left]),
            (right, [mx, my, x + w - mx, right]),
        ];
        let lines = parts.into_iter().filter(|(size, _)| *size > 0.0);
        (Some(()), lines.fold(shape, |shape, (_, rect)| shape.rect(rect, ink)))
    } else if let Some(parts) = blocks(c) {
        let rect = |[l, t, r, b]: [f32; 4]| [x + l * w, t * h, (r - l) * w, (b - t) * h];
        (Some(()), parts.into_iter().fold(shape, |shape, part| shape.rect(rect(part), ink)))
    } else if let '░' | '▒' | '▓' = c {
        let share = (c as u32 - 0x2590) as f32 / 4.0;
        (Some(()), shape.rect([x, 0.0, w, h], ink.alpha(share)))
    } else if let '╭' | '╮' | '╯' | '╰' = c {
        let (mid_x, mid_y) = (mx + 0.5, my + 0.5);
        let side = if matches!(c, '╭' | '╰') { x + w } else { x };
        let end = if matches!(c, '╭' | '╮') { h } else { 0.0 };
        let bend = w / 2.0;
        let toward = |from: f32, to: f32| from + bend.min((to - from).abs()) * (to - from).signum();
        let path = Path::new()
            .move_to([mid_x, end])
            .line_to([mid_x, toward(mid_y, end)])
            .quad_to([mid_x, mid_y], [toward(mid_x, side), mid_y])
            .line_to([side, mid_y]);
        (Some(()), shape.stroke_path(&path, 1.0, LineCap::Butt, ink))
    } else {
        (None, shape)
    };
    *over = shape;
    result
}
