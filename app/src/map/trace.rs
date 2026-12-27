//! A function with its code. A click on a call opens the code behind it: next to it in the drawing, and right below in
//! the list, so that one reads along the calls.

use std::rc::Rc;

use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, TextInput, glyphs};
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::trace::{self, Code, Node, Row};

use super::listing::{Listing, Place};
use super::sheet;
use crate::state::{App, Direction, MapPage, TracePage};
use crate::view::{paragraph, small};

/// So many callers have a button.
const CALLERS: usize = 12;
/// How far the code of a function that is called is to the right.
const INSET: f32 = 28.0;

pub fn page(page: &MapPage, trace: &TracePage, map: &Map, k: &Kit) -> El {
    let code = &map.calls.code;
    let far = words::reached(code.reached(trace.start));
    let far = small(&if page.is_list { far } else { format!("{far} {}", words::DASHED) }, k);
    let head = col().w_full().gap(6.0).child(title(page, trace, k)).child(far);
    let is_wide = super::room().is_some_and(|room| room >= sheet::WIDE);
    // The drawing has boxes for them when there is enough room.
    let callers =
        if trace.direction == Direction::Around { callers_of(trace.start, code) } else { Vec::new() };
    let (drawn, named) = if is_wide && !page.is_list { (callers, Vec::new()) } else { (Vec::new(), callers) };
    let body = col().w_full().gap(16.0).child(head).child(choice(trace, k));
    let body = match trace.direction {
        Direction::Around => body.children(self::callers(&named, code, k)),
        direction if direction == Direction::Up || !trace.text.text.trim().is_empty() => {
            let found = words::found(&trace.found, &trace.text.text, direction == Direction::Down);
            body.child(paragraph(&found, k.c.text_base, k).key("map-found"))
        }
        _ => body.child(paragraph("Type what to look for on the way down.", k.c.text_muted, k)),
    };
    if !page.is_list {
        return body.child(super::in_room(|room| sheet::drawing(trace, &drawn, code, room, k)));
    }
    let cards = trace.found.roots.iter().enumerate();
    body.children(cards.map(|(root, node)| card(node, &Place::root(root, trace.start, false), code, k)))
}

/// What calls a function, as many as have a place.
fn callers_of(function: usize, code: &Code) -> Vec<usize> {
    let mut callers: Vec<usize> = code.callers(function).iter().map(|link| link.from).collect();
    callers.retain(|caller| *caller != function);
    callers.dedup();
    callers
}

/// The way back, and how to show it.
fn title(page: &MapPage, trace: &TracePage, k: &Kit) -> El {
    let link = |label: &str, key: &str, go: fn(&mut MapPage)| {
        let link = Link::new(label).variant(LinkVariant::Muted).leading_icon(&glyphs::CHEVRON_LEFT);
        link.on_press(move |s: &mut App| s.change_map(go)).build(k).key(key).shrink_by(0.0)
    };
    let back = (!trace.past.is_empty()).then(|| link("Back", "map-trace-back", MapPage::trace_back));
    let all = link("All functions", "map-trace-all", |page| page.trace = None);
    let ways = row().grow(1.0).items_center().gap(14.0).child(all).children(back);
    row().w_full().items_center().gap(14.0).child(ways).child(super::ways_to_show(page, k))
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
fn callers(callers: &[usize], code: &Code, k: &Kit) -> Option<El> {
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

/// A function with its code, and in it those that are open.
fn card(node: &Node, place: &Place, code: &Code, k: &Kit) -> El {
    let listing = Listing::new(code, node.symbol, k);
    let sites = trace::sites(code, node.symbol);
    let rows = node.rows(code).into_iter().flat_map(|row| {
        let shown = listing.row(&row, &sites, node, place, code, k);
        let open = node.open.iter().filter(|((at, _), _)| row == Row::Line(*at));
        let open = open.map(|(call, node)| inset(card(node, &place.below(*call), code, k), k));
        std::iter::once(shown).chain(open).collect::<Vec<El>>()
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
