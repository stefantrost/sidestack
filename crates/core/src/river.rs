//! All requests, commands and programs of a project in one picture, like the visitors of a website: how many of them go
//! from where to where. Why it is shown this way is in `docs/decisions.md`, number 65.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::calls::{Effect, Flow, Outcome, Step};
use crate::map::{Map, Part, Picture, Scope};

/// More boxes than this in one column are too many. The others share one.
pub const MOST: usize = 24;

/// Which ones pass, by their places in the project's flows.
pub type Ways = BTreeSet<usize>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct River {
    /// Those of a column are after each other.
    pub stops: Vec<Stop>,
    pub streams: Vec<Stream>,
    pub ways: Ways,
    pub columns: usize,
}

/// A box: something that several ways pass at the same distance from where they begin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub column: usize,
    pub kind: Kind,
    /// Of a start or a part.
    pub name: String,
    pub ways: Ways,
    /// What it is about, such as the tables that change.
    pub things: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Requests, commands or programs that belong together.
    Start(String),
    /// A part of the code or a file, by the key of its scope.
    Part(String),
    /// What happens outside of the code.
    End(End),
    /// Several parts that have no box of their own.
    Others,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum End {
    Changes,
    Reads,
    /// A request that the project answers itself.
    Sends,
    Does(Effect),
}

impl End {
    /// Whether something is different afterwards.
    pub fn is_change(self) -> bool {
        matches!(self, End::Changes | End::Does(Effect::Runs | Effect::Writes))
    }
}

/// A band between two boxes, by their places, with those that go there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub from: usize,
    pub to: usize,
    pub ways: Ways,
}

impl Stop {
    /// A name that no other one has.
    pub fn key(&self) -> String {
        match &self.kind {
            Kind::Start(name) => format!("start/{name}"),
            Kind::Part(key) => format!("{}/{key}", self.column),
            Kind::End(end) => format!("{}/end/{end:?}", self.column),
            Kind::Others => format!("{}/others", self.column),
        }
    }
}

impl Map {
    /// Puts all ways together that pass a part of `picture`. They go from part to part, or from file to file. `groups`
    /// has those that begin in the same box, with its name.
    pub fn river(&self, groups: &[(String, Vec<usize>)], picture: &Picture, is_by_file: bool) -> River {
        let mut draft = Draft::default();
        for (title, at) in groups.iter().flat_map(|(title, ways)| ways.iter().map(move |at| (title, *at))) {
            let way = &self.calls.flows.ways[at];
            let (flow, passed) = self.follow(way, (!is_by_file).then_some(picture), false);
            if passed.parts.iter().any(|part| self.is_in(part, picture)) {
                draft.add(self, at, title, &flow, &passed);
            }
        }
        draft.finish(self, is_by_file)
    }
}

/// A river while ways are added to it.
#[derive(Default)]
struct Draft {
    stops: Vec<Stop>,
    places: HashMap<(usize, Kind), usize>,
    streams: BTreeMap<(usize, usize), Ways>,
    /// By key, the file that a part is.
    files: BTreeMap<String, usize>,
}

impl Draft {
    fn add(&mut self, map: &Map, way: usize, title: &str, flow: &Flow, passed: &Picture) {
        let start = self.stop(0, Kind::Start(title.to_owned()), title, way);
        let mut stops: Vec<usize> = Vec::with_capacity(flow.steps.len());
        for step in &flow.steps {
            let from = step.from.map_or(start, |from| stops[from]);
            let part: &Part = &passed.parts[step.part];
            let key = part.scope.key();
            if let Scope::File(_) = part.scope {
                self.files.insert(key.clone(), map.calls.code.symbols[step.function].file);
            }
            let stop = self.stop(self.stops[from].column + 1, Kind::Part(key), &part.name, way);
            self.streams.entry((from, stop)).or_default().insert(way);
            stops.push(stop);
            self.end(map, way, stop, step);
        }
    }

    /// What a step does outside of the code.
    fn end(&mut self, map: &Map, way: usize, from: usize, step: &Step) {
        let Outcome { writes, reads, programs, effects } =
            Outcome::new(&map.calls.flows, std::iter::once(step));
        let sent = step.sends.iter().map(|way| map.calls.flows.ways[*way].name.clone()).collect();
        let named = [(End::Changes, writes), (End::Reads, reads), (End::Sends, sent)];
        let named = named.into_iter().filter(|(_, names)| !names.is_empty());
        let runs = |effect| if effect == Effect::Runs { programs.clone() } else { Vec::new() };
        let effects = effects.into_iter().map(|effect| (End::Does(effect), runs(effect)));
        for (end, names) in named.chain(effects) {
            let stop = self.stop(self.stops[from].column + 1, Kind::End(end), "", way);
            self.stops[stop].things.extend(names);
            self.streams.entry((from, stop)).or_default().insert(way);
        }
    }

    fn stop(&mut self, column: usize, kind: Kind, name: &str, way: usize) -> usize {
        let at = *self.places.entry((column, kind.clone())).or_insert_with(|| {
            let (ways, things) = Default::default();
            self.stops.push(Stop { column, kind, name: name.to_owned(), ways, things });
            self.stops.len() - 1
        });
        self.stops[at].ways.insert(way);
        at
    }

    /// Names the files so that none is mistaken for another, and puts the boxes in order: by column, and in there those
    /// that the most pass first.
    fn finish(mut self, map: &Map, is_by_file: bool) -> River {
        if is_by_file {
            let files: Vec<usize> = self.files.values().copied().collect();
            let names: HashMap<&String, String> = self.files.keys().zip(map.file_names(&files)).collect();
            for stop in &mut self.stops {
                if let Kind::Part(key) = &stop.kind {
                    stop.name.clone_from(&names[key]);
                }
            }
        }
        let mut order: Vec<usize> = (0..self.stops.len()).collect();
        order.sort_by_key(|at| (self.stops[*at].column, Reverse(self.stops[*at].ways.len())));
        let (stops, place) = gathered(&self.stops, &order);
        let mut streams: BTreeMap<(usize, usize), Ways> = BTreeMap::new();
        for ((from, to), ways) in self.streams {
            streams.entry((place[from], place[to])).or_default().extend(ways);
        }
        let streams = streams.into_iter().map(|((from, to), ways)| Stream { from, to, ways }).collect();
        let ways =
            stops.iter().filter(|stop| stop.column == 0).flat_map(|stop| &stop.ways).copied().collect();
        River { columns: stops.last().map_or(0, |stop| stop.column + 1), stops, streams, ways }
    }
}

/// The boxes in this order, with one for all parts of a column that are too many. By their places before, where they are
/// now.
fn gathered(all: &[Stop], order: &[usize]) -> (Vec<Stop>, Vec<usize>) {
    let mut stops: Vec<Stop> = Vec::new();
    let mut place = vec![0; all.len()];
    for column in order.chunk_by(|a, b| all[*a].column == all[*b].column) {
        let is_part = |at: &&usize| matches!(all[**at].kind, Kind::Part(_));
        let parts: Vec<usize> = column.iter().filter(is_part).copied().collect();
        // A box for a single one would take as much room.
        let kept = if parts.len() > MOST { MOST - 1 } else { parts.len() };
        for at in column.iter().filter(|at| !parts[kept..].contains(at)) {
            place[*at] = stops.len();
            stops.push(all[*at].clone());
        }
        if kept < parts.len() {
            let others = || parts[kept..].iter().map(|at| &all[*at]);
            parts[kept..].iter().for_each(|at| place[*at] = stops.len());
            stops.push(Stop {
                column: all[parts[0]].column,
                kind: Kind::Others,
                name: String::new(),
                ways: others().flat_map(|stop| &stop.ways).copied().collect(),
                things: others().map(|stop| stop.name.clone()).collect(),
            });
        }
    }
    (stops, place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_that_few_pass_share_a_box_when_there_are_too_many() {
        let mut draft = Draft::default();
        let start = draft.stop(0, Kind::Start("All".into()), "All", 0);
        for part in 0..30 {
            for way in 0..=part {
                let name = format!("part{part}");
                let stop = draft.stop(1, Kind::Part(name.clone()), &name, way);
                draft.stop(0, Kind::Start("All".into()), "All", way);
                draft.streams.entry((start, stop)).or_default().insert(way);
            }
        }
        let river = draft.finish(&Map::default(), false);
        assert_eq!((river.stops.len(), river.columns, river.ways.len()), (1 + MOST, 2, 30));
        assert_eq!((&*river.stops[1].name, river.stops[1].ways.len()), ("part29", 30));
        let others = river.stops.last().unwrap();
        assert_eq!((&others.kind, others.things.len(), others.ways.len()), (&Kind::Others, 7, 7));
        // Its band has all that go to one of them, each once.
        let last = river.streams.last().unwrap();
        assert_eq!((last.from, last.to, last.ways.len()), (0, MOST, 7));
    }
}
