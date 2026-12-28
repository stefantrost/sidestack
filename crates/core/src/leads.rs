//! What leads to what in the code, from the requests and commands that it begins with to what happens outside of it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use code_flows::{Code, Effect, Flows, LinkKind, Way};

use crate::calls::{Calls, Outcome};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// By its place in [`Code::symbols`].
    Function(usize),
    /// All functions of a file that are on the way, by its place in [`Code::files`].
    File(usize),
    /// The same for a part of the code, by its name.
    Part(String),
    /// A request, command or program, by its place in [`Flows::ways`].
    Way(usize),
    /// Several of them that belong together, with a name.
    Ways(String, Vec<usize>),
    /// What happens outside of the code.
    End(End),
    /// Those of a column that have no box of their own.
    Others(Vec<Kind>),
    /// Nothing in this column: the way goes past it, to something that is further out.
    Past,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum End {
    /// Tables, by their names.
    Changes(String),
    Reads(String),
    /// A program, by its name if that is known.
    Runs(Option<String>),
    Does(Effect),
    /// Sends requests that the project answers itself. Only where the way doesn't go on with these.
    Sends,
}

impl End {
    /// Whether something is different afterwards.
    pub fn is_change(&self) -> bool {
        matches!(self, End::Changes(_) | End::Runs(_) | End::Does(Effect::Writes))
    }
}

/// What comes next, in the order of the code.
pub(crate) type Next = Vec<Lead>;

#[derive(Debug, Clone)]
pub(crate) struct Lead {
    pub to: Kind,
    /// Whether it is certain that it leads there.
    pub is_sure: bool,
    /// The requests, commands and programs that take it, by their places in [`Flows::ways`]. Empty for the calls around
    /// a single function.
    pub ways: Set,
}

pub(crate) fn add(next: &mut Next, to: Kind, is_sure: bool, ways: &Set) {
    let at = next.iter().position(|lead| lead.to == to).unwrap_or_else(|| {
        next.push(Lead { to, is_sure, ways: Set::default() });
        next.len() - 1
    });
    next[at].is_sure |= is_sure;
    next[at].ways.extend(ways);
}

/// What leads to what on all requests, commands and programs, in both directions. What one of them does is often in a
/// function that all of them pass, such as `main`. So each lead has those that take it.
#[derive(Debug, Default)]
pub struct Leads {
    next: HashMap<Kind, Next>,
    before: HashMap<Kind, Next>,
    /// Functions that a request, command or program begins with. What else calls them only puts them in place, as with
    /// `route("/orders", logged(create))`.
    first: HashSet<usize>,
}

impl Leads {
    pub(crate) fn new(Calls { code, flows, .. }: &Calls) -> Leads {
        let mut leads = Leads::default();
        let each: Vec<usize> = (0..code.symbols.len()).collect();
        for (at, way) in flows.ways.iter().enumerate() {
            leads.first.extend(way.chain.iter().map(|stretch| stretch.function));
            let own = Set::one(at);
            for (from, to, is_sure) in happens(code, flows, way, Some(Kind::Way(at)), &each) {
                add(leads.next.entry(from.clone()).or_default(), to.clone(), is_sure, &own);
                add(leads.before.entry(to).or_default(), from, is_sure, &own);
            }
        }
        leads
    }

    /// Those of `all` that one of these ways takes.
    fn taken(all: &HashMap<Kind, Next>, kind: &Kind, ways: &Set) -> Next {
        let leads = all.get(kind).into_iter().flatten().filter(|lead| lead.ways.has_one_of(ways));
        leads.cloned().collect()
    }

    /// Everything that all requests, commands and programs lead to. One that sends a request to the project itself ends
    /// there: that request is a way of its own.
    pub(crate) fn all(&self) -> BTreeMap<Kind, Next> {
        let to = |kind: &Kind| if let Kind::Way(_) = kind { Kind::End(End::Sends) } else { kind.clone() };
        let mut all: BTreeMap<Kind, Next> = BTreeMap::new();
        for (from, leads) in &self.next {
            let next = all.entry(from.clone()).or_default();
            leads.iter().for_each(|lead| add(next, to(&lead.to), lead.is_sure, &lead.ways));
            for lead in leads.iter().map(|lead| to(&lead.to)) {
                all.entry(lead).or_default();
            }
        }
        all
    }

    /// How many functions a request, command or program leads to.
    pub(crate) fn functions(&self) -> usize {
        let first = self.first.iter().map(|at| Kind::Function(*at));
        let first = first.filter(|kind| !self.before.contains_key(kind)).count();
        first + self.before.keys().filter(|kind| matches!(kind, Kind::Function(_))).count()
    }

    /// What a function leads to. When it sends a request to the project itself, also what happens then.
    pub(crate) fn after(&self, calls: &Calls, function: usize) -> BTreeMap<Kind, Next> {
        let each: Vec<usize> = (0..calls.code.symbols.len()).collect();
        let (mut own, mut sent) = (HashMap::<Kind, Next>::new(), Set::default());
        let way = Way::from(&calls.code, function);
        for (from, to, is_sure) in happens(&calls.code, &calls.flows, &way, None, &each) {
            if let Kind::Way(way) = to {
                sent.insert(way);
            }
            add(own.entry(from).or_default(), to, is_sure, &Set::default());
        }
        let sent = self.with_sent(sent);
        reached(function, |kind| match own.get(kind) {
            Some(next) => next.clone(),
            None => Leads::taken(&self.next, kind, &sent),
        })
    }

    /// What leads to a function, away from it. Those that no request, command or program leads to are found by what
    /// calls them.
    pub(crate) fn before(&self, calls: &Calls, function: usize) -> BTreeMap<Kind, Next> {
        let known = &self.before;
        let own = calls.flows.ways.iter().enumerate().filter(|(_, way)| has_lines(way, function));
        let own: Vec<Kind> = own.map(|(way, _)| Kind::Way(way)).collect();
        let ways = self.that_reach(&Kind::Function(function));
        let is_known = |at: usize| self.first.contains(&at) || known.contains_key(&Kind::Function(at));
        let all = reached(function, |kind| {
            let mut next = Leads::taken(known, kind, &ways);
            if let Kind::Function(at) = kind {
                let callers = calls.code.callers(*at).iter().filter(|_| !self.first.contains(at));
                let callers = callers.filter(|link| link.from != *at && !is_known(link.from));
                let callers = callers.map(|link| (Kind::Function(link.from), link.kind == LinkKind::Direct));
                let own = own.iter().filter(|_| *at == function).map(|way| (way.clone(), true));
                callers.chain(own).for_each(|(to, is_sure)| add(&mut next, to, is_sure, &Set::default()));
            }
            next
        });
        from_starts(all, &Kind::Function(function))
    }

    /// These ways, with all that they send as requests to the project itself.
    fn with_sent(&self, mut ways: Set) -> Set {
        loop {
            let before = ways.count();
            for (kind, leads) in &self.before {
                if let Kind::Way(way) = kind
                    && leads.iter().any(|lead| lead.ways.has_one_of(&ways))
                {
                    ways.insert(*way);
                }
            }
            if ways.count() == before {
                return ways;
            }
        }
    }

    /// All that lead to a function, also by sending a request that does.
    fn that_reach(&self, function: &Kind) -> Set {
        let mut ways = Set::default();
        let mut open = vec![function.clone()];
        while let Some(kind) = open.pop() {
            for way in self.before.get(&kind).into_iter().flatten().flat_map(|lead| lead.ways.iter()) {
                if !ways.has(way) {
                    ways.insert(way);
                    open.push(Kind::Way(way));
                }
            }
        }
        ways
    }
}

/// What leads to what on a way, and whether that is certain. `each` numbers the functions, so that each is a step. One
/// that has lines for several commands isn't on the way: `start` leads right to what this command does.
fn happens(
    code: &Code,
    flows: &Flows,
    way: &Way,
    start: Option<Kind>,
    each: &[usize],
) -> Vec<(Kind, Kind, bool)> {
    let flow = flows.follow(code, way, each, true);
    let kind = |function: usize| match &start {
        Some(start) if has_lines(way, function) => start.clone(),
        _ => Kind::Function(function),
    };
    let first = start.iter().zip(flow.steps.first());
    let mut all: Vec<_> = first.map(|(start, first)| (start.clone(), kind(first.function), true)).collect();
    for step in &flow.steps {
        let own = kind(step.function);
        let from = step.from.map(|from| kind(flow.steps[from].function));
        all.extend(from.map(|from| (from, own.clone(), step.kind == LinkKind::Direct)));
        let ends = ends(Outcome::new(flows, std::iter::once(step))).into_iter().map(Kind::End);
        let done = ends.chain(step.sends.iter().copied().map(Kind::Way));
        all.extend(done.map(|to| (own.clone(), to, true)));
    }
    all.retain(|(from, to, _)| from != to);
    all
}

/// Whether only some lines of a function are for this way, as when others are for other commands.
fn has_lines(way: &Way, function: usize) -> bool {
    way.chain.iter().any(|stretch| stretch.function == function && stretch.lines.is_some())
}

fn ends(Outcome { writes, reads, programs, effects }: Outcome) -> Vec<End> {
    let is_named = !programs.is_empty();
    let tables = writes.into_iter().map(End::Changes).chain(reads.into_iter().map(End::Reads));
    let programs = programs.into_iter().map(|name| End::Runs(Some(name)));
    let effects = effects.into_iter().filter(|effect| !is_named || *effect != Effect::Runs);
    let effects = effects.map(|effect| match effect {
        Effect::Runs => End::Runs(None),
        effect => End::Does(effect),
    });
    tables.chain(programs).chain(effects).collect()
}

/// Without what only leads to the function because it is called by it, as when two call each other.
fn from_starts(mut all: BTreeMap<Kind, Next>, middle: &Kind) -> BTreeMap<Kind, Next> {
    let mut back: HashMap<&Kind, Vec<&Kind>> = HashMap::new();
    for (kind, next) in &all {
        next.iter().for_each(|lead| back.entry(&lead.to).or_default().push(kind));
    }
    let mut open: Vec<&Kind> = all.iter().filter(|(_, next)| next.is_empty()).map(|(kind, _)| kind).collect();
    let mut kept: HashSet<Kind> = HashSet::from([middle.clone()]);
    while let Some(kind) = open.pop() {
        if kept.insert(kind.clone()) {
            open.extend(back.get(kind).into_iter().flatten());
        }
    }
    // When nothing leads there from elsewhere, the circle is all there is.
    if kept.len() > 1 {
        all.retain(|kind, _| kept.contains(kind));
        all.values_mut().for_each(|next| next.retain(|lead| kept.contains(&lead.to)));
    }
    all
}

/// Everything that can be reached from a function.
fn reached(function: usize, next: impl Fn(&Kind) -> Next) -> BTreeMap<Kind, Next> {
    let (mut all, mut open) = (BTreeMap::new(), vec![Kind::Function(function)]);
    while let Some(kind) = open.pop() {
        if let Entry::Vacant(place) = all.entry(kind) {
            let next = next(place.key());
            open.extend(next.iter().map(|lead| lead.to.clone()));
            place.insert(next);
        }
    }
    all
}

/// Some of the stops or ways, by their places.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Set(Vec<u64>);

impl Set {
    fn one(at: usize) -> Set {
        let mut one = Set::default();
        one.insert(at);
        one
    }

    /// All that are in one of these.
    pub(crate) fn of<'a>(sets: impl Iterator<Item = &'a Set>) -> Set {
        let mut all = Set::default();
        sets.for_each(|set| all.extend(set));
        all
    }

    pub(crate) fn extend(&mut self, Set(other): &Set) {
        self.0.resize(self.0.len().max(other.len()), 0);
        self.0.iter_mut().zip(other).for_each(|(own, other)| *own |= other);
    }

    /// Those that are in both.
    pub(crate) fn both(&self, other: &Set) -> Set {
        Set(self.0.iter().zip(&other.0).map(|(own, other)| own & other).collect())
    }

    pub(crate) fn insert(&mut self, at: usize) {
        self.0.resize(self.0.len().max(at / 64 + 1), 0);
        self.0[at / 64] |= 1 << (at % 64);
    }

    fn has(&self, at: usize) -> bool {
        self.0.get(at / 64).is_some_and(|bits| bits & 1 << (at % 64) != 0)
    }

    fn has_one_of(&self, other: &Set) -> bool {
        self.0.iter().zip(&other.0).any(|(own, other)| own & other != 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> {
        (0..self.0.len() * 64).filter(|at| self.has(*at))
    }

    pub fn count(&self) -> usize {
        self.0.iter().map(|bits| bits.count_ones() as usize).sum()
    }
}
