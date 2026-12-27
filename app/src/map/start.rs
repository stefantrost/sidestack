//! Where a flow or a trace can start: the requests, commands and programs, and any function.

use rune::{El, Tx, col};
use rune_kit::{Kit, TextInput};
use sidestack_core::describe::flows as words;
use sidestack_core::map::{Map, Module, Scope};

use crate::insights::{Entry, Open, entries};
use crate::state::{App, InsightsPage, Lens, MapPage};
use crate::view::{WIDTH, paragraph, section, small};

/// So many results are enough to see that one has to type more.
const RESULTS: usize = 12;

pub fn page(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let page = &code.map;
    let is_trace = page.lens == Lens::Trace;
    let about = match is_trace {
        true => {
            "Shows a function from end to end: where it begins that it runs, what is in between, and what it does in the \
             end. Also its code, and that of what is around it."
                .into()
        }
        false => words::ways(&map.calls),
    };
    let unclear = words::unclear(map.calls.code.calls).map(|note| small(&note, k));
    let head = col().w_full().gap(6.0).child(paragraph(&about, k.c.text_base, k)).children(unclear);
    let body = col().w_full().max_w(WIDTH).gap(24.0).child(head).child(field(page, k));
    if !page.search.text.trim().is_empty() {
        return body.children(results(code, map, k));
    }
    match map.module(&page.scope) {
        Some(module) => body.children(functions(code, map, module, k)),
        None if is_trace => body.child(most_called(code, map, k)),
        None => body.children(ways(code, map, k)),
    }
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
fn most_called(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let paths = code.map.picture.parts.iter().flat_map(|part| &part.modules);
    let functions = paths.flat_map(|at| &map.modules[*at].functions);
    let mut functions: Vec<usize> = functions.filter_map(|(place, _)| map.function(place)).collect();
    functions.sort_by_key(|at| std::cmp::Reverse(map.calls.code.callers(*at).len()));
    let entries = functions.into_iter().take(RESULTS).map(|at| called(map, at, k)).collect();
    section("Called from the most places", vec![self::entries("map-starts", entries, code, k)], k)
}

pub fn called(map: &Map, at: usize, k: &Kit) -> Entry {
    let callers = map.calls.code.callers(at).len();
    Entry { value: words::called(callers), ..function(map, at, None, k) }
}
