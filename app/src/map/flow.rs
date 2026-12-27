//! What happens on a request or command: its steps in a drawing, or which boxes it passes and the steps as a list.

use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, glyphs};
use sidestack_core::calls::Step;
use sidestack_core::describe::flows as words;
use sidestack_core::describe::map::hidden;
use sidestack_core::map::Map;
use sidestack_core::trace::LinkKind;

use super::lanes;
use super::layout::Layout;
use crate::insights::{Entry, Open};
use crate::state::{App, FlowPage, MapPage};
use crate::view::{paragraph, section, small};

/// So many functions inside of a step are named.
const NAMES: usize = 40;

/// Which one it is, how far it goes, and how to read it.
pub fn about(page: &MapPage, flow: &FlowPage, map: &Map, layout: Option<&Layout>, k: &Kit) -> Vec<El> {
    let about = (!flow.way.about.is_empty()).then(|| paragraph(&flow.way.about, k.c.text_base, k));
    let far = match page.is_by_file {
        true => words::flow_by_file(&flow.flow, &flow.picture),
        false => words::flow(&flow.flow, &flow.picture, &page.picture),
    };
    let far = paragraph(&far, k.c.text_base, k);
    let columns = (!page.is_list).then(|| words::columns(&flow.picture).to_owned());
    let note = "This is what can happen, as far as the code tells. One run may skip steps or repeat them.";
    let left_out = layout.and_then(|layout| hidden(layout.implied, layout.too_many));
    let is_dashed = !page.is_list && flow.flow.steps.iter().any(|step| step.kind != LinkKind::Direct);
    let dashed = is_dashed.then(|| words::DASHED.to_owned());
    let notes = [columns, Some(note.to_owned()), dashed, left_out, words::unclear(map.calls.code.calls)];
    let note = small(&notes.into_iter().flatten().collect::<Vec<_>>().join(" "), k);
    let lines = [Some(title(page, flow, k)), about, Some(far), Some(note), buttons(page, flow, k)];
    lines.into_iter().flatten().collect()
}

/// The way back to the list, the name, and the ways to show it.
fn title(page: &MapPage, flow: &FlowPage, k: &Kit) -> El {
    let back = Link::new("All").variant(LinkVariant::Muted).leading_icon(&glyphs::CHEVRON_LEFT);
    let back = back.on_press(|s: &mut App| s.change_map(|page| page.flow = None)).build(k);
    let name = text(flow.way.name.clone()).font(k.ty.body_medium).color(k.c.text_base).truncate();
    let name = name.min_w(0.0).role("heading").key("map-way");
    let title = row().grow(1.0).min_w(0.0).items_center().gap(10.0);
    let title = title.child(back.key("map-ways").shrink_by(0.0)).child(name);
    let title = row().w_full().items_center().gap(14.0).child(title);
    title.child(super::ways_to_divide(page, k)).child(super::ways_to_show(page, k))
}

fn buttons(page: &MapPage, flow: &FlowPage, k: &Kit) -> Option<El> {
    let open = (!page.is_list).then(|| {
        let label = if flow.are_open { "Close all files" } else { "Open all files" };
        let turn = |s: &mut App| s.change_map(|page| page.flow.iter_mut().for_each(FlowPage::turn_all));
        button(label, turn, k).key("map-open-all")
    });
    let buttons: Vec<El> = open.into_iter().chain(errors(flow, k)).collect();
    (!buttons.is_empty()).then(|| row().w_full().flex_wrap().gap(8.0).children(buttons))
}

fn button(label: &str, press: fn(&mut App), k: &Kit) -> El {
    Button::new(label)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(press)
        .build(k)
}

/// Adds what only happens after an error, or leaves it out.
fn errors(flow: &FlowPage, k: &Kit) -> Option<El> {
    let label = match (flow.errors, flow.flow.left_out) {
        (true, _) => "Leave out what only happens after an error".to_owned(),
        (false, 0) => return None,
        (false, n) => format!("Show {n} more after an error"),
    };
    Some(button(&label, |s| s.change_map(MapPage::toggle_errors), k).key("map-errors"))
}

/// What a box says about the steps that visit it: their numbers, and what they do.
pub fn words(map: &Map, flow: &FlowPage, part: usize) -> (String, String) {
    let steps = flow.flow.steps.iter().enumerate();
    let visits: Vec<(usize, &Step)> = steps.filter(|(_, step)| step.part == part).collect();
    (words::numbers(&visits), words::visits(map, &visits))
}

/// A lane for each part, with the steps in them.
pub fn drawing(page: &MapPage, flow: &FlowPage, map: &Map, k: &Kit) -> Vec<El> {
    let about = col().w_full().gap(6.0).children(about(page, flow, map, None, k));
    let drawn = super::in_room(|room| lanes::drawing(page, flow, map, room, k));
    [Some(about), Some(drawn), more(flow, k)].into_iter().flatten().collect()
}

/// All steps from top to bottom.
pub fn steps(page: &MapPage, flow: &FlowPage, map: &Map, k: &Kit) -> El {
    let steps = flow.flow.steps.iter().enumerate().take(flow.shown);
    let rows = steps.map(|(at, step)| self::step(at, step, page, flow, map, k));
    let rows = col().w_full().gap(2.0).children(rows).children(more(flow, k));
    section("Step by step", vec![rows], k).key("map-steps")
}

fn more(flow: &FlowPage, k: &Kit) -> Option<El> {
    let (more, left) = flow.more();
    (left > 0).then(|| {
        let label =
            if more < left { format!("Show {more} of {left} more") } else { format!("Show {left} more") };
        let button = Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
        let show = |s: &mut App| s.change_map(|page| page.flow.iter_mut().for_each(FlowPage::show_more));
        row().pt(2.0).child(button.on_press(show).build(k).key("more-steps"))
    })
}

/// All that is known about a step, to read when the pointer is on it.
pub fn help(at: usize, step: &Step, flow: &FlowPage, map: &Map) -> String {
    let code = &map.calls.code;
    let symbol = &code.symbols[step.function];
    let inner = step.inner.iter().take(NAMES).map(|inner| code.symbols[inner.function].label());
    let inner: Vec<String> = inner.collect();
    let inside = if inner.is_empty() { String::new() } else { format!("Inside: {}", inner.join(", ")) };
    let place = format!("{}\n{}, line {}", symbol.label(), code.path_of(step.function), symbol.start + 1);
    let about = [place, flow.about[at].clone(), words::doubt(step.kind).into(), inside];
    about.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join("\n")
}

/// A click opens it in nvim, and the button behind it shows its code right here.
fn step(at: usize, step: &Step, page: &MapPage, flow: &FlowPage, map: &Map, k: &Kit) -> El {
    let code = &map.calls.code;
    let symbol = &code.symbols[step.function];
    let (path, line, name) = (code.path_of(step.function), symbol.start + 1, symbol.label());
    let says = &flow.about[at];
    let part = (!page.is_by_file).then(|| &flow.picture.parts[step.part].name);
    let words = part.into_iter().chain([&flow.files[at], says]).filter(|words| !words.is_empty());
    let entry = Entry {
        name,
        code: Some(words.cloned().collect::<Vec<_>>().join(" · ")),
        value: words::step(map, step),
        about: help(at, step, flow, map),
        open: Open::Function(path.to_owned(), line),
        ..Entry::file(path, 0.0, k)
    };
    let number = text((at + 1).to_string()).font(k.ty.small).color(k.c.icon_accent).single_line();
    let number = row().w(k.text_size(24.0)).shrink_by(0.0).justify_end().child(number);
    let trace = Button::new("Trace").variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
    let function = step.function;
    let trace = trace.on_press(move |s: &mut App| s.change_map(|page| page.trace(function))).build(k);
    let entry = entry.build(format!("map-step-row-{at}"), k).min_w(0.0).shrink();
    let row = row().w_full().items_center().gap(4.0).child(number).child(entry);
    row.child(trace.key(format!("map-trace-{at}")).shrink_by(0.0))
}
