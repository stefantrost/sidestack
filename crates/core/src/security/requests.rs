//! The requests that a project takes, by what runs before their functions. Whether that checks a login isn't said: a
//! function called `gate` can check something else. One that is missing for a few requests is what one looks for here.

use std::cmp::Reverse;

use code_flows::{SymbolKind, WayKind};

use crate::calls::{Calls, Outcome, Way};

#[derive(Debug, Clone, Default)]
pub struct Requests {
    /// What runs before all of them, from the outside in.
    pub common: Vec<Before>,
    /// Those with the least before them first.
    pub groups: Vec<Group>,
    /// Names of what is set for many requests at once, such as middleware. For which ones isn't known.
    pub shared: Vec<String>,
}

/// Requests that have the same before them.
#[derive(Debug, Clone)]
pub struct Group {
    /// Besides what all have.
    pub before: Vec<Before>,
    /// Those that change data first.
    pub requests: Vec<Request>,
}

/// A function that runs before a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Before {
    pub name: String,
    /// What it says about itself. Empty when it doesn't, or when its code isn't known.
    pub about: String,
    /// Its file and line, from 1. `None` when it isn't in the project.
    pub place: Option<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct Request {
    /// Such as `GET /users/{id}`.
    pub name: String,
    /// The file and line of the code that answers it, from 1.
    pub place: (String, usize),
    pub outcome: Outcome,
}

impl Request {
    /// Whether it changes a table.
    pub fn changes_data(&self) -> bool {
        !self.outcome.writes.is_empty()
    }
}

pub(crate) fn group(calls: &Calls) -> Requests {
    let requests = calls.flows.ways.iter().zip(&calls.outcomes);
    let requests = requests.filter(|(way, _)| way.kind == WayKind::Request);
    let mut groups: Vec<Group> = Vec::new();
    for (way, outcome) in requests {
        let (before, request) = (before(calls, way), request(calls, way, outcome));
        match groups.iter_mut().find(|group| group.before == before) {
            Some(group) => group.requests.push(request),
            None => groups.push(Group { before, requests: vec![request] }),
        }
    }
    let is_common = |before: &Before| groups.iter().all(|group| group.before.contains(before));
    let common: Vec<Before> =
        groups.iter().take(1).flat_map(|group| &group.before).filter(|one| is_common(one)).cloned().collect();
    for group in &mut groups {
        group.before.retain(|before| !common.contains(before));
        group.requests.sort_by_key(|request| !request.changes_data());
    }
    groups.sort_by_key(|group| (group.before.len(), Reverse(group.requests.len())));
    Requests { common, groups, shared: calls.flows.shared.clone() }
}

/// All that runs before the last function, from the outside in, each once.
fn before(calls: &Calls, way: &Way) -> Vec<Before> {
    let known = |function: usize| {
        let symbol = &calls.code.symbols[function];
        let place = Some((calls.code.path_of(function).to_owned(), symbol.start + 1));
        Before { name: symbol.label(), about: calls.code.about(function), place }
    };
    let file = |function: usize| calls.code.symbols[function].file;
    let named = |name: &String| {
        let symbols = calls.code.symbols.iter();
        let is_it = |at: &usize| {
            let symbol = &calls.code.symbols[*at];
            symbol.name == *name && symbol.kind == SymbolKind::Function && !calls.code.is_test(*at)
        };
        // Of several with this name, the one next to the request.
        let is_elsewhere = |at: &usize| way.chain.last().is_none_or(|last| file(*at) != file(last.function));
        match (0..symbols.len()).filter(is_it).min_by_key(is_elsewhere) {
            Some(function) => known(function),
            None => Before { name: name.clone(), about: String::new(), place: None },
        }
    };
    let chain = way.chain.split_last().map_or(&[][..], |(_, before)| before);
    let mut all: Vec<Before> = Vec::new();
    for before in chain.iter().map(|part| known(part.function)).chain(way.around.iter().map(named)) {
        if !all.contains(&before) {
            all.push(before);
        }
    }
    all
}

fn request(calls: &Calls, way: &Way, outcome: &Outcome) -> Request {
    let last = way.chain.last();
    let place = last.map_or_else(Default::default, |last| {
        let line = last.lines.map_or(calls.code.symbols[last.function].start, |(first, _)| first);
        (calls.code.path_of(last.function).to_owned(), line + 1)
    });
    Request { name: way.name.clone(), place, outcome: outcome.clone() }
}
