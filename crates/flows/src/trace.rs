//! Follows calls from one function to others: down to what it can reach, or up to where it all begins. Calls into
//! libraries are not followed, and where it is unclear what a call leads to, the way ends.

use std::collections::HashMap;

use crate::code::Code;
use crate::symbols::{Link, SymbolKind};

/// A function that was found, with the shortest way to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Place in [`Code::symbols`].
    pub symbol: usize,
    /// Lines of it that have the text, from 0. None if only its name has it.
    pub lines: Vec<usize>,
    /// The calls between it and the start, in the order they happen.
    pub way: Vec<Link>,
}

/// What can be reached from a function, nearest first.
struct Reach {
    down: bool,
    order: Vec<usize>,
    /// By symbol, how far it is and the call that leads there. It is the same for all ways through a function, so
    /// that they form a tree.
    known: HashMap<usize, (usize, Option<Link>)>,
}

impl Reach {
    /// The calls between the start and a function, in the order they happen.
    fn way(&self, symbol: usize) -> Vec<Link> {
        let (mut way, mut at) = (Vec::new(), symbol);
        while let Some(link) = self.known[&at].1 {
            way.push(link);
            at = if self.down { link.from } else { link.to };
        }
        if self.down {
            way.reverse();
        }
        way
    }
}

impl Code {
    /// Everything that can run because of a function and has `text` in its code or name, nearest first. Upper and
    /// lower case are the same.
    pub fn down(&self, start: usize, text: &str) -> Vec<Hit> {
        self.search(start, true, text)
    }

    /// Everything that can lead to a function and has `text` in its code or name, nearest first. Upper and lower
    /// case are the same.
    pub fn up(&self, start: usize, text: &str) -> Vec<Hit> {
        self.search(start, false, text)
    }

    /// Where it all begins: everything that can lead to a function and is not called by anything itself.
    pub fn starts(&self, symbol: usize) -> Vec<Hit> {
        let reach = self.reach(symbol, false);
        let is_start = |s: &&usize| **s != symbol && self.callers(**s).iter().all(|call| call.from == **s);
        let hit = |s: &usize| Hit { symbol: *s, lines: Vec::new(), way: reach.way(*s) };
        reach.order.iter().filter(is_start).map(hit).collect()
    }

    /// How many functions can run because of one, and how many can lead to it.
    pub fn reached(&self, symbol: usize) -> [usize; 2] {
        [true, false].map(|down| self.reach(symbol, down).order.len() - 1)
    }

    fn search(&self, start: usize, down: bool, text: &str) -> Vec<Hit> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Vec::new();
        }
        let reach = self.reach(start, down);
        let hit = |symbol: &usize| {
            let lines = self.lines_with(*symbol, &text);
            let is_named = || self.symbols[*symbol].label().to_lowercase().contains(&text);
            let found = !lines.is_empty() || (*symbol != start && is_named());
            found.then(|| Hit { symbol: *symbol, lines, way: reach.way(*symbol) })
        };
        reach.order.iter().filter_map(hit).collect()
    }

    /// Lines of a function with this text, which is in lower case.
    fn lines_with(&self, symbol: usize, text: &str) -> Vec<usize> {
        let s = &self.symbols[symbol];
        if s.kind != SymbolKind::Function {
            return Vec::new();
        }
        let lines = self.files[s.file].text.split('\n').enumerate();
        let own = lines.skip(s.start).take(s.end - s.start + 1);
        own.filter(|(_, line)| line.to_lowercase().contains(text)).map(|(at, _)| at).collect()
    }

    fn reach(&self, start: usize, down: bool) -> Reach {
        let mut known: HashMap<usize, (usize, Option<Link>)> = HashMap::from([(start, (0, None))]);
        let mut order = vec![start];
        let mut at = 0;
        while let Some(symbol) = order.get(at).copied() {
            at += 1;
            let distance = known[&symbol].0 + 1;
            for link in if down { self.calls(symbol) } else { self.callers(symbol) } {
                let to = if down { link.to } else { link.from };
                match known.get_mut(&to) {
                    None => {
                        known.insert(to, (distance, Some(*link)));
                        order.push(to);
                    }
                    // Of several that are as short, the most certain one.
                    Some((d, Some(best))) if *d == distance && link.kind < best.kind => *best = *link,
                    Some(_) => {}
                }
            }
        }
        Reach { down, order, known }
    }
}
