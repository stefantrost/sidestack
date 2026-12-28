//! A function from end to end, in one picture: where it begins that this function runs, such as a request or a command,
//! what happens in between, and what comes of it, such as a table that changes. Also the same for the whole project, with
//! all requests, commands and programs. Why it is shown this way is in `docs/decisions.md`, numbers 65 and 66.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::calls::Calls;
use crate::leads::{Lead, Leads, Next, add};

pub use crate::leads::{End, Kind, Set};

/// More boxes than this in one column are too many. The others share one.
pub const MOST: usize = 24;
/// With more requests and commands than this, those that belong together share a box.
const SINGLE: usize = 12;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct River {
    /// The function that it is about, by its place in `stops`. The whole project has none.
    pub middle: Option<usize>,
    pub stops: Vec<Stop>,
    pub streams: Vec<Stream>,
    pub columns: usize,
    /// By stop, the streams that lead there, and those that lead on from there.
    beside: Vec<[Vec<usize>; 2]>,
    /// The streams from left to right.
    order: Vec<usize>,
}

/// Something that is on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub column: usize,
    pub kind: Kind,
    /// Those that it stands for. For something outside of the code, those that do it.
    pub functions: Vec<usize>,
    /// How many of the outermost stops on its side it is connected with: where it all begins, or where it ends. For the
    /// whole project, how many `ways` there are.
    pub count: usize,
    /// For the whole project, the requests, commands and programs that pass it, by their places. Otherwise empty.
    pub ways: Set,
}

impl Stop {
    /// The function that it stands for, if it is only one.
    pub fn function(&self) -> Option<usize> {
        let is_code = matches!(self.kind, Kind::Function(_) | Kind::File(_) | Kind::Part(_));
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
    /// As for a stop.
    pub ways: Set,
}

/// How much of each stop and stream is on a way, by their places: from 0 for nothing to 1 for all of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Passing {
    pub stops: Vec<f32>,
    pub streams: Vec<f32>,
}

impl River {
    pub fn new(middle: Option<usize>, stops: Vec<Stop>, streams: Vec<Stream>) -> River {
        let mut beside: Vec<[Vec<usize>; 2]> = vec![Default::default(); stops.len()];
        for (at, stream) in streams.iter().enumerate() {
            beside[stream.to][0].push(at);
            beside[stream.from][1].push(at);
        }
        let columns = stops.iter().map(|stop| stop.column + 1).max().unwrap_or(0);
        let mut order: Vec<usize> = (0..streams.len()).collect();
        order.sort_by_key(|at| stops[streams[*at].from].column);
        River { middle, stops, streams, columns, beside, order }
    }

    /// The streams that lead to a stop, and those that lead on from there.
    pub fn beside(&self, stop: usize) -> [&[usize]; 2] {
        self.beside[stop].each_ref().map(Vec::as_slice)
    }

    /// All that leads to a stop, and all that it leads to. In the whole project, only for those that pass this stop: others
    /// often go through the same code to something else.
    pub fn passing(&self, stop: usize) -> Passing {
        let mut passing =
            Passing { stops: vec![0.0; self.stops.len()], streams: vec![0.0; self.streams.len()] };
        self.mark(stop, true, self.order.iter().rev(), &mut passing);
        self.mark(stop, false, self.order.iter(), &mut passing);
        passing.stops[stop] = 1.0;
        passing
    }

    /// Marks everything on one side, away from the stop.
    fn mark<'a>(
        &self,
        stop: usize,
        is_before: bool,
        streams: impl Iterator<Item = &'a usize>,
        passing: &mut Passing,
    ) {
        // By stop, those that came there. Around a function, it is enough that something did.
        let mut there: Vec<Option<Set>> = vec![None; self.stops.len()];
        there[stop] = Some(self.stops[stop].ways.clone());
        let share = |ways: &Set, all: usize| match self.middle {
            Some(_) => 1.0,
            None => ways.count() as f32 / all.max(1) as f32,
        };
        for at in streams {
            let stream = &self.streams[*at];
            let (near, far) = if is_before { (stream.to, stream.from) } else { (stream.from, stream.to) };
            let Some(own) = there[near].as_ref().map(|own| own.both(&stream.ways)) else { continue };
            passing.streams[*at] = share(&own, stream.count);
            if passing.streams[*at] > 0.0 {
                there[far].get_or_insert_default().extend(&own);
            }
        }
        for (at, ways) in there.iter().enumerate().filter_map(|(at, ways)| Some((at, ways.as_ref()?))) {
            passing.stops[at] = share(ways, self.stops[at].count);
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
        let middle = [Kind::Function(function)];
        let own = |kind: &Kind| match kind {
            Kind::Function(at) if is_by_file && *at != function => Kind::File(calls.code.symbols[*at].file),
            _ => kind.clone(),
        };
        let (before, after) = (self.before(calls, function), self.after(calls, function));
        let group_of = groups_of(groups, |way| before.get(way).is_some_and(Vec::is_empty));
        let shared = |kind: &Kind| group_of.get(kind).cloned().unwrap_or_else(|| own(kind));
        joined(Side::new(&middle, &before, shared).away(true), Side::new(&middle, &after, own).away(false))
    }

    /// All requests, commands and programs, and all that they lead to. `own` tells the box that a function is in.
    pub(crate) fn whole(&self, groups: &[(String, Vec<usize>)], own: impl Fn(usize) -> Kind) -> River {
        let all = self.all();
        let group_of = groups_of(groups, |way| all.contains_key(way));
        let shared = |kind: &Kind| match kind {
            Kind::Function(at) => own(*at),
            _ => group_of.get(kind).unwrap_or(kind).clone(),
        };
        let mut starts: Vec<Kind> = Vec::new();
        for start in groups.iter().flat_map(|(_, ways)| ways).map(|way| Kind::Way(*way)) {
            if all.contains_key(&start) && !starts.contains(&shared(&start)) {
                starts.push(shared(&start));
            }
        }
        let side = Side::new(&starts, &all, shared);
        let Placed { mut stops, ways, streams } =
            side.placed(&side.columns(false), &side.ways, |lead| &lead.ways);
        stops.iter_mut().zip(ways).for_each(|(stop, ways)| stop.ways = ways);
        let stream = |((from, to), (is_sure, ways)): ((usize, usize), (bool, Set))| Stream {
            from,
            to,
            count: ways.count(),
            is_sure,
            ways,
        };
        River::new(None, stops, streams.into_iter().map(stream).collect())
    }
}

/// If there are many requests and commands, those that belong together, by what they are otherwise.
fn groups_of(groups: &[(String, Vec<usize>)], is_start: impl Fn(&Kind) -> bool) -> HashMap<Kind, Kind> {
    let is_start = |way: &usize| is_start(&Kind::Way(*way));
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

/// One side of the picture, from the middle outwards. The whole project has only this one, from where it all begins.
struct Side {
    /// Each before all that it leads to. The first one is the middle.
    kinds: Vec<Kind>,
    /// By place, those that it stands for.
    functions: Vec<Vec<usize>>,
    /// By place, what is behind it. Without calls that lead back to where they come from.
    next: Vec<Vec<Onward>>,
    /// By place, whether nothing is behind it, not even that.
    is_last: Vec<bool>,
    /// By place, the requests, commands and programs that pass it, if that is known.
    ways: Vec<Set>,
}

/// A [`Lead`] to one of the places.
struct Onward {
    to: usize,
    is_sure: bool,
    ways: Set,
}

/// What shares a box, while it is put together.
#[derive(Default)]
struct Shared {
    functions: Vec<usize>,
    next: Next,
    ways: Set,
}

impl Side {
    /// `shared` tells the box that something is in. `starts` are boxes, too.
    fn new(starts: &[Kind], all: &BTreeMap<Kind, Next>, shared: impl Fn(&Kind) -> Kind) -> Side {
        let mut boxes = boxes(all, shared);
        let kinds = in_order(starts, &boxes);
        let place: HashMap<&Kind, usize> = kinds.iter().enumerate().map(|(at, kind)| (kind, at)).collect();
        let forward = |(at, kind): (usize, &Kind)| {
            let onward = |Lead { to, is_sure, ways }: &Lead| Onward {
                to: place[to],
                is_sure: *is_sure,
                ways: ways.clone(),
            };
            boxes[kind].next.iter().map(onward).filter(|lead| lead.to > at).collect()
        };
        let is_last = kinds.iter().map(|kind| boxes[kind].next.is_empty()).collect();
        let next = kinds.iter().enumerate().map(forward).collect();
        let own = kinds.iter().map(|kind| boxes.remove(kind).unwrap_or_default());
        let (functions, ways) = own.map(|own| (own.functions, own.ways)).unzip();
        Side { kinds, functions, next, is_last, ways }
    }

    /// Everything is as far out as the longest way to it. What is outermost is in the last column: all starts, or what
    /// happens outside of the code.
    fn columns(&self, is_before: bool) -> Vec<usize> {
        let mut columns = vec![0; self.kinds.len()];
        for at in 0..columns.len() {
            for Onward { to, .. } in &self.next[at] {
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
        columns
    }

    /// By place, where its ways end.
    fn outermost(&self) -> Vec<Set> {
        let mut all = vec![Set::default(); self.kinds.len()];
        for at in (0..self.kinds.len()).rev() {
            all[at] = Set::of(self.next[at].iter().map(|lead| &all[lead.to]));
            if at > 0 && self.next[at].is_empty() {
                all[at].insert(at);
            }
        }
        all
    }

    /// The side of a function. What counts is where its ways end.
    fn away(&self, is_before: bool) -> Placed {
        let outermost = self.outermost();
        self.placed(&self.columns(is_before), &outermost, |lead| &outermost[lead.to])
    }

    /// Puts the boxes in their columns, with bands between them. `ways` has what counts for a box, and `of` for a band.
    fn placed<'a>(&'a self, columns: &[usize], ways: &[Set], of: impl Fn(&'a Onward) -> &'a Set) -> Placed {
        let (mut placed, place) = self.stops(columns, ways);
        let mut past = HashMap::new();
        for (at, next) in self.next.iter().enumerate() {
            for lead in next {
                placed.lead([place[at], place[lead.to]], lead.is_sure, of(lead), &mut past);
            }
        }
        placed.stops.iter_mut().zip(&placed.ways).for_each(|(stop, ways)| stop.count = ways.count());
        placed
    }

    /// The boxes, and by place which one something is in.
    fn stops(&self, columns: &[usize], ways: &[Set]) -> (Placed, Vec<usize>) {
        let mut placed = Placed::default();
        let mut place = vec![0; self.kinds.len()];
        let shared = self.shared(columns, ways);
        for at in (0..self.kinds.len()).filter(|at| !shared[columns[*at]].contains(at)) {
            let (kind, functions) = (self.kinds[at].clone(), self.functions[at].clone());
            place[at] = placed.add(columns[at], kind, functions, ways[at].clone());
        }
        for (column, own) in shared.iter().enumerate().filter(|(_, own)| !own.is_empty()) {
            let kind = Kind::Others(own.iter().map(|at| self.kinds[*at].clone()).collect());
            let functions = own.iter().flat_map(|at| &self.functions[*at]).copied().collect();
            let stop = placed.add(column, kind, functions, Set::of(own.iter().map(|at| &ways[*at])));
            own.iter().for_each(|at| place[*at] = stop);
        }
        (placed, place)
    }

    /// Those that share a box, by column. What leads outside of the code is the last to do that, and then what leads to
    /// the most.
    fn shared(&self, columns: &[usize], ways: &[Set]) -> Vec<Vec<usize>> {
        let mut leads_out = vec![false; self.kinds.len()];
        for at in (0..self.kinds.len()).rev() {
            let is_out = !matches!(self.kinds[at], Kind::Function(_) | Kind::File(_) | Kind::Part(_));
            leads_out[at] = is_out || self.next[at].iter().any(|lead| leads_out[lead.to]);
        }
        let mut by_column = vec![Vec::new(); columns.iter().max().map_or(0, |last| last + 1)];
        columns.iter().enumerate().for_each(|(at, column)| by_column[*column].push(at));
        for own in &mut by_column {
            // A box for a single one would take as much room.
            let kept = if own.len() > MOST { MOST - 1 } else { own.len() };
            own.sort_by_key(|at| Reverse((leads_out[*at], ways[*at].count())));
            own.drain(..kept);
            own.sort_unstable();
        }
        by_column
    }
}

/// Puts everything into the boxes that `shared` tells.
fn boxes(all: &BTreeMap<Kind, Next>, shared: impl Fn(&Kind) -> Kind) -> HashMap<Kind, Shared> {
    let mut boxes: HashMap<Kind, Shared> = HashMap::new();
    for (kind, leads) in all {
        let from = shared(kind);
        if let Kind::Function(at) = kind {
            boxes.entry(from.clone()).or_default().functions.push(*at);
            let ends = leads.iter().map(|lead| &lead.to).filter(|to| matches!(to, Kind::End(_)));
            ends.for_each(|end| boxes.entry(end.clone()).or_default().functions.push(*at));
        }
        boxes.entry(from.clone()).or_default();
        for Lead { to, is_sure, ways } in leads {
            let to = shared(to);
            boxes.entry(to.clone()).or_default().ways.extend(ways);
            let own = boxes.entry(from.clone()).or_default();
            own.ways.extend(ways);
            if to != from {
                add(&mut own.next, to, *is_sure, ways);
            }
        }
    }
    boxes
}

/// All that `starts` lead to, each before what it leads to itself. Where calls go in a circle, that isn't possible for
/// the one that leads back.
fn in_order(starts: &[Kind], boxes: &HashMap<Kind, Shared>) -> Vec<Kind> {
    let mut known: HashSet<&Kind> = HashSet::new();
    let mut done: Vec<&Kind> = Vec::new();
    // In reverse, so that they end up in the order of the code.
    for start in starts.iter().rev().filter(|start| boxes.contains_key(start)) {
        // With a list of its own, as calls can be nested deeply.
        let mut open = Vec::new();
        if known.insert(start) {
            open.push((start, boxes[start].next.iter().rev()));
        }
        while let Some((kind, rest)) = open.last_mut() {
            match rest.next() {
                Some(Lead { to, .. }) if known.insert(to) => open.push((to, boxes[to].next.iter().rev())),
                Some(_) => {}
                None => {
                    done.push(*kind);
                    open.pop();
                }
            }
        }
    }
    done.into_iter().rev().cloned().collect()
}

/// A side with its columns. The first one, 0, has the middle.
#[derive(Default)]
struct Placed {
    stops: Vec<Stop>,
    /// By stop, what counts for it.
    ways: Vec<Set>,
    /// From the inner to the outer one, whether it is certain, and what counts for it.
    streams: BTreeMap<(usize, usize), (bool, Set)>,
}

impl Placed {
    fn add(&mut self, column: usize, kind: Kind, functions: Vec<usize>, ways: Set) -> usize {
        self.stops.push(Stop { column, kind, functions, count: 0, ways: Set::default() });
        self.ways.push(ways);
        self.stops.len() - 1
    }

    /// Leads from one stop to another, past the columns in between. All ways that go past a column to the same stop are
    /// together from there on: `past` has where, by that stop and the column.
    fn lead(
        &mut self,
        [from, to]: [usize; 2],
        is_sure: bool,
        ways: &Set,
        past: &mut HashMap<(usize, usize), usize>,
    ) {
        let mut at = from;
        for column in self.stops[from].column + 1..self.stops[to].column {
            let next = *past
                .entry((to, column))
                .or_insert_with(|| self.add(column, Kind::Past, Vec::new(), Set::default()));
            self.ways[next].extend(ways);
            self.connect(at, next, is_sure, ways);
            at = next;
        }
        self.connect(at, to, is_sure, ways);
    }

    fn connect(&mut self, from: usize, to: usize, is_sure: bool, ways: &Set) {
        let (was_sure, all) = self.streams.entry((from, to)).or_default();
        *was_sure |= is_sure;
        all.extend(ways);
    }
}

/// Both sides, which have the middle in common.
fn joined(before: Placed, after: Placed) -> River {
    let middle = before.stops.iter().map(|stop| stop.column).max().unwrap_or(0);
    let count = before.stops[0].count.max(after.stops[0].count);
    let mut stops: Vec<Stop> = before.stops;
    stops.iter_mut().for_each(|stop| stop.column = middle - stop.column);
    stops[0].count = count;
    let others = stops.len() - 1;
    stops.extend(after.stops.into_iter().skip(1).map(|stop| Stop { column: middle + stop.column, ..stop }));
    // What counts is another thing on each side, so only how much it is stays.
    let stream = |from, to, (is_sure, ways): (bool, Set)| Stream {
        from,
        to,
        count: ways.count(),
        is_sure,
        ways: Set::default(),
    };
    let place = |at: usize| if at == 0 { 0 } else { at + others };
    let behind = after.streams.into_iter().map(|((from, to), own)| stream(place(from), place(to), own));
    let streams = before.streams.into_iter().map(|((inner, outer), own)| stream(outer, inner, own));
    River::new(Some(0), stops, streams.chain(behind).collect())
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
