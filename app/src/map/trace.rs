//! A function with its code. A click on a call opens the code behind it right below, so that one reads along the calls.

use std::ops::Range;
use std::rc::Rc;

use rune::{El, Link as Spot, LinkPaint, Span, Tx, col, row, text};
use rune_kit::syntax::{Highlight, Highlighter, SyntaxTheme, lang_for_path};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, TextInput, glyphs};
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::trace::{self, Call, Code, Node, Row, Site};

use crate::state::{App, Direction, MapPage, TracePage};
use crate::view::{paragraph, small};

/// So many callers have a button.
const CALLERS: usize = 12;
/// Spaces for a tab.
const TAB: &str = "    ";
/// How far the code of a function that is called is to the right.
const INSET: f32 = 28.0;

pub fn page(trace: &TracePage, map: &Map, k: &Kit) -> El {
    let code = &map.calls.code;
    let far = small(&words::reached(code.reached(trace.start)), k);
    let head = col().w_full().gap(6.0).child(title(trace, k)).child(far);
    let body = col().w_full().gap(16.0).child(head).child(choice(trace, k));
    let body = match trace.direction {
        Direction::Around => body.children(callers(trace, code, k)),
        direction if direction == Direction::Up || !trace.text.text.trim().is_empty() => {
            let found = words::found(&trace.found, &trace.text.text, direction == Direction::Down);
            body.child(paragraph(&found, k.c.text_base, k).key("map-found"))
        }
        _ => body.child(paragraph("Type what to look for on the way down.", k.c.text_muted, k)),
    };
    let cards = trace.found.roots.iter().enumerate().map(|(root, node)| {
        let place = Place { root, way: Vec::new(), start: trace.start };
        card(node, &place, code, k)
    });
    body.children(cards)
}

/// The way back.
fn title(trace: &TracePage, k: &Kit) -> El {
    let link = |label: &str, key: &str, go: fn(&mut MapPage)| {
        let link = Link::new(label).variant(LinkVariant::Muted).leading_icon(&glyphs::CHEVRON_LEFT);
        link.on_press(move |s: &mut App| s.change_map(go)).build(k).key(key).shrink_by(0.0)
    };
    let back = (!trace.past.is_empty()).then(|| link("Back", "map-trace-back", MapPage::trace_back));
    let all = link("All functions", "map-trace-all", |page| page.trace = None);
    row().w_full().items_center().gap(14.0).child(all).children(back)
}

/// Which way to look, and what for.
fn choice(trace: &TracePage, k: &Kit) -> El {
    const DIRECTIONS: [Direction; 3] = [Direction::Around, Direction::Down, Direction::Up];
    let selected = DIRECTIONS.iter().position(|direction| *direction == trace.direction);
    let choice = super::choice(&["Around it", "Down to", "Up to"], selected, k)
        .label("Look along the calls")
        .key("map-directions")
        .segment_key(0, "map-around")
        .segment_key(1, "map-down")
        .segment_key(2, "map-up")
        .on_pick(|s: &mut App, picked, _: &mut Tx| {
            s.change_map(|page| page.change_trace(|trace| trace.direction = DIRECTIONS[picked]));
        })
        .build(k);
    let hint = match trace.direction {
        Direction::Around => return row().w_full().child(choice.shrink_by(0.0)),
        Direction::Down => "A function or any text, such as INSERT INTO",
        Direction::Up => "A function or any text. Empty: where it all begins",
    };
    let field = TextInput::new(&trace.text)
        .label("Look for")
        .placeholder(hint)
        .width(None)
        .on_edit_opt(|s: &mut App| Some(&mut s.insights.as_mut()?.map.trace.as_mut()?.text))
        .on_change(|s: &mut App, _: &mut Tx| s.change_map(|page| page.change_trace(|_| {})))
        .build(k)
        .key("map-trace-text");
    let field = row().grow(1.0).min_w(k.text_size(200.0)).child(field);
    row().w_full().flex_wrap().items_center().gap(12.0).child(choice.shrink_by(0.0)).child(field)
}

/// What calls the function shown. A click starts there, with this call opened.
fn callers(trace: &TracePage, code: &Code, k: &Kit) -> Option<El> {
    let mut callers: Vec<usize> = code.callers(trace.start).iter().map(|link| link.from).collect();
    callers.retain(|caller| *caller != trace.start);
    callers.dedup();
    let buttons = callers.iter().take(CALLERS).enumerate().map(|(at, caller)| {
        let caller = *caller;
        let button = Button::new(code.symbols[caller].label()).variant(ButtonVariant::Outline);
        let button = button.control_size(ControlSize::Small);
        let button = button.on_press(move |s: &mut App| s.change_map(|page| page.trace_caller(caller)));
        button.build(k).key(format!("map-caller-{at}")).help(code.path_of(caller).to_owned())
    });
    let line = row().w_full().flex_wrap().items_center().gap(8.0).child(small("Called by", k));
    let more = callers.len().saturating_sub(CALLERS);
    let more = (more > 0).then(|| small(&format!("and {more} more"), k));
    (!callers.is_empty()).then(|| line.children(buttons).children(more).key("map-callers"))
}

/// Where a function is in a trace.
#[derive(Clone)]
struct Place {
    root: usize,
    /// The calls that lead there from the root.
    way: Vec<Call>,
    /// The function that the trace is about.
    start: usize,
}

impl Place {
    fn below(&self, call: Call) -> Place {
        Place { way: [&self.way[..], &[call]].concat(), ..self.clone() }
    }

    fn key(&self, what: &str) -> String {
        let way: Vec<String> = self.way.iter().map(|(line, to)| format!("{line}.{to}")).collect();
        format!("map-{what}-{}-{}", self.root, way.join("-"))
    }

    fn change(&self, s: &mut App, change: impl FnOnce(&mut Node)) {
        s.change_map(|page| page.change_node(self.root, &self.way, change));
    }
}

/// A function with its code, and in it those that are open.
fn card(node: &Node, place: &Place, code: &Code, k: &Kit) -> El {
    let listing = Listing::new(code, node.symbol, k);
    let sites = trace::sites(code, node.symbol);
    let rows = node.rows(code).into_iter().flat_map(|row| match row {
        Row::More(lines) => vec![more(&lines, place, k)],
        Row::Line(line) => {
            let sites: Vec<&Site> = sites.iter().filter(|site| site.line == line).collect();
            let shown = listing.line(line, &sites, node, place, code, k);
            let open = node.open.iter().filter(|((at, _), _)| *at == line);
            let open = open.map(|(call, node)| {
                let inner = card(node, &place.below(*call), code, k);
                inset(inner, k)
            });
            std::iter::once(shown).chain(open).collect()
        }
    });
    let rows = col().w_full().py(6.0).children(rows);
    let border = if node.symbol == place.start { k.c.icon_accent } else { k.c.border_base };
    let card =
        col().key(place.key("card")).w_full().radius(k.radius.md).border(1.0, border).fill(k.c.bg_base);
    card.child(header(node, place, code, k)).child(rows)
}

/// Room around a function that is opened inside of another one.
fn inset(card: El, k: &Kit) -> El {
    row().w_full().pl(k.text_size(INSET)).pr(8.0).py(6.0).child(card)
}

/// The name of a function, where it is, and what one can do with it.
fn header(node: &Node, place: &Place, code: &Code, k: &Kit) -> El {
    let symbol = &code.symbols[node.symbol];
    let (path, line, function) = (code.path_of(node.symbol).to_owned(), symbol.start + 1, node.symbol);
    let button = |label: &str, what: &str, go: Rc<dyn Fn(&mut App)>| {
        let button = Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
        button.on_press(move |s: &mut App| go(s)).build(k).key(place.key(what)).shrink_by(0.0)
    };
    let start = (function != place.start).then(|| {
        button("Start here", "start", Rc::new(move |s| s.change_map(|page| page.start_at(function))))
    });
    let name = text(symbol.label()).font(k.ty.ui_medium).color(k.c.text_base).truncate();
    let at = text(format!("{path}:{line}")).font(k.ty.small).color(k.c.text_faint).truncate_head();
    let nvim = button("Open in nvim", "nvim", Rc::new(move |s| s.edit_line(&path, line)));
    let words = row().grow(1.0).min_w(0.0).items_center().gap(10.0);
    let words = words.child(name.max_w_full().shrink_by(0.0)).child(at.min_w(0.0).shrink());
    let line = row().w_full().items_center().gap(6.0).pl(12.0).pr(6.0).py(4.0).fill(k.c.hover);
    line.child(words).children(start).child(nvim)
}

/// Lines that are left out, until a click.
fn more(lines: &Range<usize>, place: &Place, k: &Kit) -> El {
    let own = place.clone();
    let words = small(&format!("{} more lines", lines.len()), k).single_line();
    row()
        .key(format!("{}-{}", place.key("more"), lines.start))
        .w_full()
        .pl(k.text_size(52.0))
        .py(2.0)
        .hover_fill(k.c.hover)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .on_press(move |s: &mut App| own.change(s, |node| node.is_whole = true))
        .child(words)
}

/// The code of a function in colors.
struct Listing<'a> {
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
    fn new<'a>(code: &'a Code, symbol: usize, k: &Kit) -> Listing<'a> {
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
        let words = words.on_link(move |s: &mut App, id: &str, _: &mut Tx| {
            let site = all.iter().find(|site| id.ends_with(&format!("-{line}-{}", site.name.start)));
            site.into_iter().for_each(|site| own.change(s, |node| node.toggle(site)));
        });
        let number = text((line + 1).to_string()).font(k.ty.mono).color(k.c.text_faint).single_line();
        let number = row().w(k.text_size(40.0)).shrink_by(0.0).justify_end().child(number);
        let row = row().w_full().h(k.text_size(18.0)).items_center().gap(12.0).pr(8.0);
        let row = if node.marks.contains(&line) { row.fill(k.c.warning.icon.alpha(0.12)) } else { row };
        row.child(number).child(words)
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
