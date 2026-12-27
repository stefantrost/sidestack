//! A function from end to end, in one picture: where it begins that this function runs, such as a request or a command,
//! what happens in between, and what comes of it, such as a table that changes. Why it is shown this way is in
//! `docs/decisions.md`, number 65.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::calls::Calls;
use crate::leads::{Leads, Next, Set, add};

pub use crate::leads::{End, Kind};

/// More boxes than this in one column are too many. The others share one.
pub const MOST: usize = 24;
/// With more requests and commands than this, those that belong together share a box.
const SINGLE: usize = 12;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct River {
    /// The first one is the function that it is about.
    pub stops: Vec<Stop>,
    pub streams: Vec<Stream>,
    pub columns: usize,
    /// By stop, the streams that lead there, and those that lead on from there.
    beside: Vec<[Vec<usize>; 2]>,
}

/// Something that is on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub column: usize,
    pub kind: Kind,
    /// Those that it stands for. For something outside of the code, those that do it.
    pub functions: Vec<usize>,
    /// How many of the outermost stops on its side it is connected with: where it all begins, or where it ends.
    pub count: usize,
}

impl Stop {
    /// The function that it stands for, if it is only one.
    pub fn function(&self) -> Option<usize> {
        let is_code = matches!(self.kind, Kind::Function(_) | Kind::File(_));
        self.functions.first().copied().filter(|_| is_code && self.functions.len() == 1)
    }
}

/// A way from one stop to one in the next column, by their places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    pub from: usize,
    pub to: usize,
    pub count: usize,
    /// Whether it is certain that it leads there.
    pub is_sure: bool,
}

/// Which stops and streams are on a way, by their places.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Passing {
    pub stops: Vec<bool>,
    pub streams: Vec<bool>,
}

impl River {
    pub fn new(stops: Vec<Stop>, streams: Vec<Stream>) -> River {
        let mut beside: Vec<[Vec<usize>; 2]> = vec![Default::default(); stops.len()];
        for (at, stream) in streams.iter().enumerate() {
            beside[stream.to][0].push(at);
            beside[stream.from][1].push(at);
        }
        let columns = stops.iter().map(|stop| stop.column + 1).max().unwrap_or(0);
        River { stops, streams, columns, beside }
    }

    /// The streams that lead to a stop, and those that lead on from there.
    pub fn beside(&self, stop: usize) -> [&[usize]; 2] {
        self.beside[stop].each_ref().map(Vec::as_slice)
    }

    /// All that leads to a stop, and all that it leads to.
    pub fn passing(&self, stop: usize) -> Passing {
        let mut passing =
            Passing { stops: vec![false; self.stops.len()], streams: vec![false; self.streams.len()] };
        passing.stops[stop] = true;
        for side in [0, 1] {
            self.mark(stop, side, &mut passing);
        }
        passing
    }

    /// Marks everything on one side.
    fn mark(&self, stop: usize, side: usize, passing: &mut Passing) {
        let mut open = vec![stop];
        while let Some(at) = open.pop() {
            for i in &self.beside[at][side] {
                let far = [self.streams[*i].from, self.streams[*i].to][side];
                passing.streams[*i] = true;
                if !std::mem::replace(&mut passing.stops[far], true) {
                    open.push(far);
                }
            }
        }
    }
}

impl Leads {
    /// Everything that leads to a function, and all that it leads to. With `is_by_file`, the functions of a file share a
    /// box. `groups` are requests and commands that belong together, each with a name.
    pub(crate) fn river(
        &self,
        calls: &Calls,
        function: usize,
        groups: &[(String, Vec<usize>)],
        is_by_file: bool,
    ) -> River {
        let middle = Kind::Function(function);
        let own = |kind: &Kind| match kind {
            Kind::Function(at) if is_by_file && *at != function => Kind::File(calls.code.symbols[*at].file),
            _ => kind.clone(),
        };
        let (before, after) = (self.before(calls, function), self.after(calls, function));
        let group_of = groups_of(&before, groups);
        let shared = |kind: &Kind| group_of.get(kind).cloned().unwrap_or_else(|| own(kind));
        joined(
            &Side::new(&middle, &before, shared).placed(true),
            &Side::new(&middle, &after, own).placed(false),
        )
    }
}

/// If it begins with many requests and commands, those that belong together, by what they are otherwise.
fn groups_of(all: &BTreeMap<Kind, Next>, groups: &[(String, Vec<usize>)]) -> HashMap<Kind, Kind> {
    let is_start = |way: &usize| all.get(&Kind::Way(*way)).is_some_and(Vec::is_empty);
    let groups = groups.iter().map(|(name, ways)| (name, ways.iter().copied().filter(is_start).collect()));
    let groups: Vec<(&String, Vec<usize>)> = groups.collect();
    if groups.iter().map(|(_, ways)| ways.len()).sum::<usize>() <= SINGLE {
        return HashMap::new();
    }
    let together = groups.iter().filter(|(_, ways)| ways.len() > 1).flat_map(|(name, ways)| {
        ways.iter().map(|way| (Kind::Way(*way), Kind::Ways((*name).clone(), ways.clone())))
    });
    together.collect()
}

/// One side of the picture, from the middle outwards.
struct Side {
    /// Each before all that it leads to. The first one is the middle.
    kinds: Vec<Kind>,
    /// By place, those that it stands for.
    functions: Vec<Vec<usize>>,
    /// By place, what is behind it, and whether that is certain. Without calls that lead back to where they come from.
    next: Vec<Vec<(usize, bool)>>,
    /// By place, whether nothing is behind it, not even that.
    is_last: Vec<bool>,
}

impl Side {
    /// `shared` tells the box that something is in.
    fn new(middle: &Kind, all: &BTreeMap<Kind, Next>, shared: impl Fn(&Kind) -> Kind) -> Side {
        let mut functions: HashMap<Kind, Vec<usize>> = HashMap::new();
        let mut next: HashMap<Kind, Next> = HashMap::new();
        for (kind, own) in all {
            let from = shared(kind);
            if let Kind::Function(at) = kind {
                functions.entry(from.clone()).or_default().push(*at);
                let ends = own.iter().map(|(to, _)| to).filter(|to| matches!(to, Kind::End(_)));
                ends.for_each(|end| functions.entry(end.clone()).or_default().push(*at));
            }
            let ways = next.entry(from.clone()).or_default();
            let own = own.iter().map(|(to, is_sure)| (shared(to), *is_sure)).filter(|(to, _)| *to != from);
            own.for_each(|(to, is_sure)| add(ways, to, is_sure));
        }
        let kinds = in_order(middle, &next);
        let place: HashMap<&Kind, usize> = kinds.iter().enumerate().map(|(at, kind)| (kind, at)).collect();
        let forward = |(at, kind): (usize, &Kind)| {
            let ways = next[kind].iter().map(|(to, is_sure)| (place[to], *is_sure));
            ways.filter(|(to, _)| *to > at).collect()
        };
        let is_last = kinds.iter().map(|kind| next[kind].is_empty()).collect();
        let next = kinds.iter().enumerate().map(forward).collect();
        let functions = kinds.iter().map(|kind| functions.remove(kind).unwrap_or_default()).collect();
        Side { kinds, functions, next, is_last }
    }

    /// Everything is as far out as the longest way to it. What is outermost is in the last column: all starts, or what
    /// happens outside of the code.
    fn placed(&self, is_before: bool) -> Placed {
        let mut columns = vec![0; self.kinds.len()];
        for at in 0..columns.len() {
            for (to, _) in &self.next[at] {
                columns[*to] = columns[*to].max(columns[at] + 1);
            }
        }
        let is_outermost =
            |at: usize| self.is_last[at] && (is_before || matches!(self.kinds[at], Kind::End(_)));
        // No other is in the column where it begins.
        let others =
            (0..columns.len()).filter(|at| !is_outermost(*at)).map(|at| columns[at]).max().unwrap_or(0);
        let last = columns.iter().copied().max().unwrap_or(0).max(if is_before { others + 1 } else { 0 });
        for (at, column) in columns.iter_mut().enumerate().skip(1).filter(|(at, _)| is_outermost(*at)) {
            debug_assert!(self.next[at].is_empty());
            *column = last;
        }
        let outermost = self.outermost();
        let (mut placed, place) = self.stops(&columns, &outermost);
        let mut past = HashMap::new();
        for (at, next) in self.next.iter().enumerate() {
            next.iter().for_each(|(to, is_sure)| placed.lead(place[at], place[*to], *is_sure, &mut past));
        }
        placed
    }

    /// By place, where its ways end.
    fn outermost(&self) -> Vec<Set> {
        let mut all = vec![Set::default(); self.kinds.len()];
        for at in (1..self.kinds.len()).rev() {
            all[at] = Set::of(self.next[at].iter().map(|(to, _)| &all[*to]));
            if self.next[at].is_empty() {
                all[at].insert(at);
            }
        }
        all[0] = Set::of(self.next[0].iter().map(|(to, _)| &all[*to]));
        all
    }

    /// The boxes, and by place which one something is in.
    fn stops(&self, columns: &[usize], outermost: &[Set]) -> (Placed, Vec<usize>) {
        let mut stops = Vec::new();
        let mut place = vec![0; self.kinds.len()];
        let shared = self.shared(columns, outermost);
        for at in (0..self.kinds.len()).filter(|at| !shared[columns[*at]].contains(at)) {
            place[at] = stops.len();
            let (kind, functions) = (self.kinds[at].clone(), self.functions[at].clone());
            stops.push(Stop { column: columns[at], kind, functions, count: outermost[at].count() });
        }
        for (column, own) in shared.iter().enumerate().filter(|(_, own)| !own.is_empty()) {
            own.iter().for_each(|at| place[*at] = stops.len());
            let kind = Kind::Others(own.iter().map(|at| self.kinds[*at].clone()).collect());
            let functions = own.iter().flat_map(|at| &self.functions[*at]).copied().collect();
            let count = Set::of(own.iter().map(|at| &outermost[*at])).count();
            stops.push(Stop { column, kind, functions, count });
        }
        (Placed { stops, streams: BTreeMap::new() }, place)
    }

    /// Those that share a box, by column. What leads outside of the code is the last to do that, and then what leads to
    /// the most.
    fn shared(&self, columns: &[usize], outermost: &[Set]) -> Vec<Vec<usize>> {
        let mut leads_out = vec![false; self.kinds.len()];
        for at in (0..self.kinds.len()).rev() {
            let is_out = !matches!(self.kinds[at], Kind::Function(_) | Kind::File(_));
            leads_out[at] = is_out || self.next[at].iter().any(|(to, _)| leads_out[*to]);
        }
        let mut by_column = vec![Vec::new(); columns.iter().max().map_or(0, |last| last + 1)];
        columns.iter().enumerate().for_each(|(at, column)| by_column[*column].push(at));
        for own in &mut by_column {
            // A box for a single one would take as much room.
            let kept = if own.len() > MOST { MOST - 1 } else { own.len() };
            own.sort_by_key(|at| Reverse((leads_out[*at], outermost[*at].count())));
            own.drain(..kept);
            own.sort_unstable();
        }
        by_column
    }
}

/// All that `middle` leads to, each before what it leads to itself. Where calls go in a circle, that isn't possible for
/// the one that leads back.
fn in_order(middle: &Kind, next: &HashMap<Kind, Next>) -> Vec<Kind> {
    let mut known: HashSet<&Kind> = HashSet::from([middle]);
    let mut done: Vec<&Kind> = Vec::new();
    // With a list of its own, as calls can be nested deeply. In reverse, so that they end up in the order of the code.
    let mut open = vec![(middle, next[middle].iter().rev())];
    while let Some((kind, rest)) = open.last_mut() {
        match rest.next() {
            Some((to, _)) if known.insert(to) => open.push((to, next[to].iter().rev())),
            Some(_) => {}
            None => {
                done.push(*kind);
                open.pop();
            }
        }
    }
    done.into_iter().rev().cloned().collect()
}

/// A side with its columns. The first one, 0, has the middle.
struct Placed {
    stops: Vec<Stop>,
    /// From the inner to the outer one, and whether it is certain.
    streams: BTreeMap<(usize, usize), bool>,
}

impl Placed {
    /// Leads from one stop to another, past the columns in between. All ways that go past a column to the same stop are
    /// together from there on: `past` has where, by that stop and the column.
    fn lead(&mut self, from: usize, to: usize, is_sure: bool, past: &mut HashMap<(usize, usize), usize>) {
        let mut at = from;
        for column in self.stops[from].column + 1..self.stops[to].column {
            let next = *past.entry((to, column)).or_insert_with(|| {
                let count = self.stops[to].count;
                self.stops.push(Stop { column, kind: Kind::Past, functions: Vec::new(), count });
                self.stops.len() - 1
            });
            *self.streams.entry((at, next)).or_default() |= is_sure;
            at = next;
        }
        *self.streams.entry((at, to)).or_default() |= is_sure;
    }

    fn columns(&self) -> usize {
        self.stops.iter().map(|stop| stop.column).max().unwrap_or(0)
    }

    /// With the places that the stops have in the whole picture. The one that is further out tells how wide it is.
    fn streams(&self, place: impl Fn(usize) -> usize, is_before: bool) -> impl Iterator<Item = Stream> {
        self.streams.iter().map(move |((inner, outer), is_sure)| {
            let (count, is_sure) = (self.stops[*outer].count, *is_sure);
            let (inner, outer) = (place(*inner), place(*outer));
            let (from, to) = if is_before { (outer, inner) } else { (inner, outer) };
            Stream { from, to, count, is_sure }
        })
    }
}

/// Both sides, which have the middle in common.
fn joined(before: &Placed, after: &Placed) -> River {
    let middle = before.columns();
    let moved = |stop: &Stop, column: usize| Stop { column, ..stop.clone() };
    let mut stops: Vec<Stop> = before.stops.iter().map(|stop| moved(stop, middle - stop.column)).collect();
    let others = stops.len() - 1;
    stops[0].count = stops[0].count.max(after.stops[0].count);
    stops.extend(after.stops[1..].iter().map(|stop| moved(stop, middle + stop.column)));
    let behind = after.streams(|at| if at == 0 { 0 } else { at + others }, false);
    let streams = before.streams(|at| at, true).chain(behind).collect();
    River::new(stops, streams)
}

#[cfg(test)]
mod tests {
    use code_flows::Source;

    use super::*;

    #[test]
    fn functions_that_lead_nowhere_share_a_box_when_there_are_too_many() {
        // 40 that main calls. One in the middle writes a file.
        let mut text = String::from("package main\n\nfunc main() {\n");
        (0..40).for_each(|at| text += &format!("\tf{at}()\n"));
        text += "}\n\n";
        (0..40).for_each(|at| {
            let body = if at == 30 { "os.WriteFile(\"x\", nil, 0)" } else { "" };
            text += &format!("func f{at}() {{ {body} }}\n");
        });
        let calls = Calls::new("shop", vec![Source { path: "main.go".into(), text }]);
        let leads = Leads::new(&calls);
        let function = |name: &str| calls.code.symbols.iter().position(|symbol| symbol.name == name).unwrap();
        let river = leads.river(&calls, function("main"), &[], false);
        let next: Vec<&Stop> = river.stops.iter().filter(|stop| stop.column == 2).collect();
        assert_eq!((next.len(), river.columns), (MOST, 4));
        assert!(next.iter().any(|stop| stop.functions == [function("f30")]), "it does something");
        let others = next.iter().find(|stop| matches!(stop.kind, Kind::Others(_))).unwrap();
        assert_eq!((others.functions.len(), others.count), (17, 17));
        assert_eq!(river.stops[0].count, 40);
    }
}
