//! Where a flow or a trace can start: the requests, commands and programs, and any function. A trace is chosen from a
//! picture of the whole project.

use rune::{El, Tx, col, row};
use rune_kit::{Kit, TextInput};
use sidestack_core::describe::flows as words;
use sidestack_core::map::{Map, Module, Scope};

use super::river;
use crate::insights::{Entry, Open, entries};
use crate::state::{App, InsightsPage, Lens, MapPage};
use crate::view::{WIDTH, paragraph, section, small};

/// So many results are enough to see that one has to type more.
const RESULTS: usize = 12;

pub fn page(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let page = &code.map;
    let is_trace = page.lens == Lens::Trace;
    let has_picture = is_trace && !page.whole.river.stops.is_empty() && page.search.text.trim().is_empty();
    let (picture, chosen) = has_picture.then(|| river::whole(code, map, k)).unzip();
    let body = col().key("map-start-page").w_full().gap(24.0).child(about(map, is_trace, has_picture, k));
    let field = row().grow(1.0).min_w(k.text_size(200.0)).max_w(WIDTH).child(field(page, k));
    let line = row().w_full().flex_wrap().items_center().gap(12.0).child(field);
    let line = line.children(has_picture.then(|| super::ways_to_divide(page, k)));
    let lists = match (map.module(&page.scope), chosen.flatten()) {
        _ if !page.search.text.trim().is_empty() => results(code, map, k),
        (_, Some(chosen)) => vec![chosen],
        (Some(module), _) => functions(code, map, module, k).into_iter().collect(),
        (None, _) if is_trace => vec![begin(code, map, k)],
        (None, _) => ways(code, map, k),
    };
    let lists = col().w_full().max_w(WIDTH).gap(24.0).children(lists);
    body.child(line).children(picture).child(lists)
}

/// What there is to choose from, and what is missing.
fn about(map: &Map, is_trace: bool, has_picture: bool, k: &Kit) -> El {
    let about = match is_trace {
        true if has_picture => words::whole(&map.calls),
        true => {
            "Shows a function from end to end: where it begins that it runs, what is in between, and what it does in the \
             end. Also its code, and that of what is around it."
                .into()
        }
        false => words::ways(&map.calls),
    };
    let beside = words::beside(map).filter(|_| has_picture);
    let notes = [beside, words::unclear(map.calls.code.calls)].into_iter().flatten().collect::<Vec<_>>();
    let notes = (!notes.is_empty()).then(|| small(&notes.join(" "), k));
    let about = paragraph(&about, k.c.text_base, k).key("map-about");
    col().w_full().max_w(WIDTH).gap(6.0).child(about).children(notes)
}

fn field(page: &MapPage, k: &Kit) -> El {
    let (label, hint) = match page.lens {
        Lens::Trace => ("Start at", "A function, or any text in the code"),
        _ => ("Follow", "A request, a command, a function, or what it does, such as “runs git”"),
    };
    TextInput::new(&page.search)
        .label(label)
        .placeholder(hint)
        .width(None)
        .leading_icon(k.glyph.search)
        .on_edit(|s: &mut App| &mut s.insights.get_or_insert_default().map.search)
        .on_change(|s: &mut App, _: &mut Tx| s.change_map(MapPage::look))
        .build(k)
        .key("map-search")
}

/// All requests, commands and programs that start in the picture, by where they belong.
fn ways(code: &InsightsPage, map: &Map, k: &Kit) -> Vec<El> {
    let page = &code.map;
    let start = |way: usize| map.calls.flows.ways[way].chain[0].function;
    let is_shown = |way: &usize| page.scope == Scope::All || map.shows(start(*way), &page.picture);
    let groups = words::groups(&map.calls).into_iter().filter_map(|(title, ways)| {
        let ways: Vec<usize> = ways.into_iter().filter(is_shown).collect();
        let rows = ways.iter().map(|way| self::way(map, *way, k).build(format!("map-way-{way}"), k));
        let rows = col().w_full().gap(2.0).children(rows);
        (!ways.is_empty()).then(|| section(&title, vec![rows], k).key(format!("map-ways-{}", ways[0])))
    });
    groups.collect()
}

pub fn way(map: &Map, at: usize, k: &Kit) -> Entry {
    let way = &map.calls.flows.ways[at];
    let outcome = words::outcome(&map.calls.outcomes[at]);
    let about = [&*way.name, &*way.about, &*outcome].into_iter().filter(|words| !words.is_empty());
    Entry {
        about: about.collect::<Vec<_>>().join("\n"),
        value: words::changes(&map.calls.outcomes[at]),
        code: Some(way.about.clone()),
        name: way.name.clone(),
        open: Open::Way(at),
        ..Entry::file("", 0.0, k)
    }
}

/// A function to start at, or a line in it.
fn function(map: &Map, at: usize, line: Option<usize>, k: &Kit) -> Entry {
    let code = &map.calls.code;
    let symbol = &code.symbols[at];
    let (path, name) = (code.path_of(at), symbol.label());
    let number = line.unwrap_or(symbol.start) + 1;
    let written = line.and_then(|line| code.files[symbol.file].text.split('\n').nth(line));
    Entry {
        about: format!("{name}\n{path}, line {number}"),
        name,
        code: written.map(|line| line.trim().to_owned()),
        open: Open::Start(at),
        place: path.to_owned(),
        ..Entry::file(path, 0.0, k)
    }
}

/// What has the text typed.
fn results(code: &InsightsPage, map: &Map, k: &Kit) -> Vec<El> {
    let page = &code.map;
    let list = |title: &str, key: &str, all: usize, entries: Vec<Entry>| {
        let rows = entries.into_iter().enumerate().map(|(i, entry)| entry.build(format!("{key}-{i}"), k));
        let more = (all > RESULTS).then(|| small(&format!("{} more", all - RESULTS), k));
        let rows = col().w_full().gap(2.0).children(rows).children(more);
        (all > 0).then(|| section(title, vec![rows], k).key(format!("in-{key}")))
    };
    let results = &page.results;
    let ways = results.ways.iter().take(RESULTS).map(|at| way(map, *at, k)).collect();
    let functions = results.functions.iter().take(RESULTS).map(|at| function(map, *at, None, k)).collect();
    let lines = results.lines.iter().take(RESULTS);
    let lines = lines.map(|(at, line)| function(map, *at, Some(*line), k)).collect();
    let is_trace = page.lens == Lens::Trace;
    let ways = list("Requests, commands and programs", "map-way", results.ways.len(), ways);
    let functions = list("Functions", "map-start", results.functions.len(), functions);
    let lines = list("In the code", "map-line", results.lines.len(), lines);
    let found: Vec<El> =
        [ways.filter(|_| !is_trace), functions, lines.filter(|_| is_trace)].into_iter().flatten().collect();
    if found.is_empty() { vec![paragraph("Nothing has this in it.", k.c.text_muted, k)] } else { found }
}

/// Those of a module, in the order of the code.
fn functions(code: &InsightsPage, map: &Map, module: &Module, k: &Kit) -> Option<El> {
    let functions = module.functions.iter().filter_map(|(place, _)| map.function(place));
    let entries: Vec<Entry> = functions.map(|at| called(map, at, k)).collect();
    let title = format!("Start in {}", module.name);
    (!entries.is_empty()).then(|| section(&title, vec![self::entries("map-starts", entries, code, k)], k))
}

/// Functions that many others call are good places to begin.
fn begin(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let paths = code.map.picture.parts.iter().flat_map(|part| &part.modules);
    let functions = paths.flat_map(|at| &map.modules[*at].functions);
    let functions = functions.filter_map(|(place, _)| map.function(place)).collect();
    let entries = entries("map-starts", most_called(map, functions, RESULTS, k), code, k);
    section("Called from the most places", vec![entries], k)
}

/// The functions that are called in the most places first.
pub fn most_called(map: &Map, mut functions: Vec<usize>, most: usize, k: &Kit) -> Vec<Entry> {
    functions.sort_by_key(|at| std::cmp::Reverse(map.calls.code.callers(*at).len()));
    functions.into_iter().take(most).map(|at| called(map, at, k)).collect()
}

pub fn called(map: &Map, at: usize, k: &Kit) -> Entry {
    let callers = map.calls.code.callers(at).len();
    Entry { value: words::called(callers), ..function(map, at, None, k) }
}
