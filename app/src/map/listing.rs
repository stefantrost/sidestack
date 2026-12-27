//! The code of a function in colors, with the calls in it to click. Both ways to show a trace use it.

use std::ops::Range;
use std::rc::Rc;

use rune::{Cursor, El, Link as Spot, LinkPaint, Span, Tx, row, text};
use rune_kit::Kit;
use rune_kit::syntax::{Highlight, Highlighter, SyntaxTheme, lang_for_path};
use sidestack_core::describe::flows as words;
use sidestack_core::trace::{Call, Code, Node, Row, Site};

use crate::state::App;
use crate::view::small;

/// Spaces for a tab.
const TAB: &str = "    ";
/// How high a line is.
pub const LINE: f32 = 18.0;

/// Where a function is in a trace.
#[derive(Clone)]
pub struct Place {
    root: usize,
    /// The calls that lead there from the root.
    way: Vec<Call>,
    /// The function that the trace is about.
    pub start: usize,
    /// Whether functions are next to each other, where each is only once for the one that calls it.
    is_drawn: bool,
}

impl Place {
    pub fn root(root: usize, start: usize, is_drawn: bool) -> Place {
        Place { root, way: Vec::new(), start, is_drawn }
    }

    pub fn below(&self, call: Call) -> Place {
        Place { way: [&self.way[..], &[call]].concat(), ..self.clone() }
    }

    pub fn key(&self, what: &str) -> String {
        let way: Vec<String> = self.way.iter().map(|(line, to)| format!("{line}.{to}")).collect();
        format!("map-{what}-{}-{}", self.root, way.join("-"))
    }

    pub fn change(&self, s: &mut App, change: impl FnOnce(&mut Node)) {
        s.change_map(|page| page.change_node(self.root, &self.way, change));
    }

    /// Opens or closes what a name in the code leads to.
    fn press(&self, site: &Site, s: &mut App, tx: &mut Tx) {
        if self.is_drawn {
            site.to.iter().for_each(|to| self.switch((site.line, *to), s, tx));
        } else {
            self.change(s, |node| node.toggle(site));
        }
    }

    /// Opens or closes a function that is called here, and has it in view.
    pub fn switch(&self, call: Call, s: &mut App, tx: &mut Tx) {
        self.change(s, |node| node.switch(call));
        tx.scroll_into_view(self.below(call).key("reach"));
    }

    /// Closes the function itself. `None` for the one that a trace begins with.
    pub fn close(&self) -> Option<impl Fn(&mut App) + 'static> {
        let (call, way) = self.way.split_last()?;
        let (call, above) = (*call, Place { way: way.to_vec(), ..self.clone() });
        Some(move |s: &mut App| above.change(s, |node| node.switch(call)))
    }
}

/// Lines that are left out, until a click.
fn more(lines: &Range<usize>, place: &Place, k: &Kit) -> El {
    let own = place.clone();
    let words = small(&format!("{} more lines", lines.len()), k).single_line();
    row()
        .key(format!("{}-{}", place.key("more"), lines.start))
        .w_full()
        .h(k.text_size(LINE))
        .items_center()
        .pl(k.text_size(52.0))
        .hover_fill(k.c.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .on_press(move |s: &mut App| own.change(s, |node| node.is_whole = true))
        .child(words)
}

/// The code of a function in colors.
pub struct Listing<'a> {
    /// Its first line in the file.
    first: usize,
    /// As they are in the file.
    raw: Vec<&'a str>,
    /// Without the indentation that all of them have, and with spaces for tabs.
    lines: Vec<String>,
    /// Where each line begins in the text that has the colors.
    begins: Vec<usize>,
    indent: usize,
    colors: Rc<[Highlight]>,
    theme: SyntaxTheme,
}

impl Listing<'_> {
    pub fn new<'a>(code: &'a Code, symbol: usize, k: &Kit) -> Listing<'a> {
        let (path, symbol) = (code.path_of(symbol), &code.symbols[symbol]);
        let raw = code.files[symbol.file].text.split('\n').skip(symbol.start);
        let raw: Vec<&str> = raw.take(symbol.end - symbol.start + 1).collect();
        let mut lines: Vec<String> = raw.iter().map(|line| line.replace('\t', TAB)).collect();
        let text = lines.join("\n");
        let begins = lines.iter().scan(0, |next, line| {
            let begins = *next;
            *next += line.len() + 1;
            Some(begins)
        });
        let begins = begins.collect();
        let filled = lines.iter().filter(|line| !line.trim().is_empty());
        let indent = filled.map(|line| line.len() - line.trim_start().len()).min().unwrap_or(0);
        for line in &mut lines {
            *line = line.get(indent..).unwrap_or_default().to_owned();
        }
        let colors = Highlighter::builtin().highlight(lang_for_path(path), &text);
        let theme = SyntaxTheme::from_kit(k);
        Listing { first: symbol.start, raw, lines, begins, indent, colors, theme }
    }

    /// How many letters a line has.
    pub fn letters(&self, line: usize) -> usize {
        self.lines[line - self.first].chars().count()
    }

    /// Where a name is in the line as it is shown here.
    fn shown(&self, at: usize, name: &Range<usize>) -> Range<usize> {
        let tabs = self.raw[at][..name.start].matches('\t').count();
        let start = (name.start + tabs * (TAB.len() - 1)).saturating_sub(self.indent);
        start..start + name.len()
    }

    /// The colors of a line, by the bytes in there. Names that lead on are underlined.
    fn spans(&self, at: usize, names: &[(Range<usize>, bool)], k: &Kit) -> Vec<Span> {
        let begins = self.begins[at] + self.indent;
        let ends = begins + self.lines[at].len();
        let first = self.colors.partition_point(|(range, _)| range.end <= begins);
        let own = self.colors[first..].iter().take_while(|(range, _)| range.start < ends);
        let mut spans: Vec<Span> = own
            .map(|(range, paint)| {
                let range = range.start.max(begins) - begins..range.end.min(ends) - begins;
                Span::new(range.start, range.end).color(self.theme.paint(*paint))
            })
            .filter(|span| {
                !names
                    .iter()
                    .any(|(name, _)| (span.start as usize) < name.end && name.start < span.end as usize)
            })
            .collect();
        spans.extend(names.iter().map(|(name, is_open)| Span {
            color: Some(k.c.text_accent),
            underline: Some(k.c.icon_accent.alpha(0.6)),
            bg: is_open.then(|| k.c.icon_accent.alpha(0.18)),
            ..Span::new(name.start, name.end)
        }));
        spans.sort_by_key(|span| span.start);
        spans
    }

    /// A line, or what stands for those that are left out. `sites` are all calls of the function.
    pub fn row(&self, row: &Row, sites: &[Site], node: &Node, place: &Place, code: &Code, k: &Kit) -> El {
        match row {
            Row::More(lines) => more(lines, place, k),
            Row::Line(line) => {
                let sites: Vec<&Site> = sites.iter().filter(|site| site.line == *line).collect();
                self.line(*line, &sites, node, place, code, k)
            }
        }
    }

    fn line(&self, line: usize, sites: &[&Site], node: &Node, place: &Place, code: &Code, k: &Kit) -> El {
        let at = line - self.first;
        let is_open = |site: &Site| site.to.iter().any(|to| node.open.contains_key(&(line, *to)));
        let names: Vec<_> = sites.iter().map(|site| (self.shown(at, &site.name), is_open(site))).collect();
        let mut words = text(self.lines[at].clone()).font(k.ty.mono).color(k.c.text_base).truncate();
        words = words.spans(self.spans(at, &names, k)).min_w(0.0);
        for (site, (name, _)) in sites.iter().zip(names) {
            let id = format!("{}-{line}-{}", place.key("call"), site.name.start);
            let paint = LinkPaint::new().bg(k.c.icon_accent.alpha(0.18));
            words = words.link(Spot::new(name, id).hover(paint).role("button").help(behind(site, code)));
        }
        let (own, all): (Place, Vec<Site>) =
            (place.clone(), sites.iter().map(|site| (*site).clone()).collect());
        let words = words.on_link(move |s: &mut App, id: &str, tx: &mut Tx| {
            let site = all.iter().find(|site| id.ends_with(&format!("-{line}-{}", site.name.start)));
            site.into_iter().for_each(|site| own.press(site, s, tx));
        });
        let number = text((line + 1).to_string()).font(k.ty.mono).color(k.c.text_faint).single_line();
        let number = row().w(k.text_size(40.0)).shrink_by(0.0).justify_end().child(number);
        let row = row().w_full().h(k.text_size(LINE)).items_center().gap(12.0).pr(8.0);
        let row = if node.marks.contains(&line) { row.fill(k.c.warning.icon.alpha(0.12)) } else { row };
        row.key(format!("{}-{line}", place.key("code"))).child(number).child(words)
    }
}

/// What a click on a name opens.
fn behind(site: &Site, code: &Code) -> String {
    let places = site.to.iter().map(|to| {
        let symbol = &code.symbols[*to];
        format!("{}\n{}, line {}", symbol.label(), code.path_of(*to), symbol.start + 1)
    });
    let doubt = Some(words::doubt(site.kind).to_owned()).filter(|doubt| !doubt.is_empty());
    places.chain(doubt).collect::<Vec<_>>().join("\n")
}
