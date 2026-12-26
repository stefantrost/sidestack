//! What all searches for ways need to look up.

use std::cell::RefCell;
use std::collections::HashMap;

use super::marks::{Branch, Hand, Handed};
use super::{Contacts, Found, Marks, Stretch, within};
use crate::code::Code;
use crate::comments::describe;
use crate::symbols::{Link, LinkKind, SymbolKind};
use crate::text::{folder, pattern};

pub(super) struct Finder<'a> {
    pub(super) code: &'a Code,
    pub(super) lines: Vec<Vec<&'a str>>,
    /// By file, whether it counts here.
    live: Vec<bool>,
    pub(super) found: &'a Found,
    /// By file, lines that depend on a command word.
    pub(super) branches: Vec<Vec<Branch>>,
    /// By symbol, the calls it makes, and those that lead to it.
    pub(super) from: Vec<Vec<Link>>,
    pub(super) into: Vec<Vec<Link>>,
    pub(super) in_file: Vec<Vec<usize>>,
    /// Functions handed over as values, by file and line.
    values: HashMap<(usize, usize), Vec<usize>>,
    constants: RefCell<HashMap<(usize, String), String>>,
}

impl<'a> Finder<'a> {
    pub(super) fn new(code: &'a Code, live: Vec<bool>, found: &'a Found) -> Self {
        let mut finder = Self {
            code,
            lines: code.lines(),
            live,
            found,
            branches: Vec::new(),
            from: vec![Vec::new(); code.symbols.len()],
            into: vec![Vec::new(); code.symbols.len()],
            in_file: code.symbols_by_file(),
            values: HashMap::new(),
            constants: RefCell::default(),
        };
        let calls: Vec<Link> = finder.calls().copied().collect();
        for call in calls {
            finder.from[call.from].push(call);
            finder.into[call.to].push(call);
        }
        finder.from.iter_mut().for_each(|calls| calls.sort_by_key(|call| call.line));
        for link in code.links.iter().filter(|l| l.kind == LinkKind::Value) {
            if finder.is_live(link.from) {
                finder.values.entry((code.symbols[link.from].file, link.line)).or_default().push(link.to);
            }
        }
        finder.branches = finder.find_branches();
        finder
    }

    pub(super) fn is_live(&self, symbol: usize) -> bool {
        self.live[self.code.symbols[symbol].file] && !self.code.symbols[symbol].test
    }

    /// Calls between functions that count here.
    pub(super) fn calls(&self) -> impl Iterator<Item = &'a Link> {
        self.code.links.iter().filter(|c| {
            self.is_live(c.from) && self.is_live(c.to) && self.code.symbols[c.to].kind == SymbolKind::Function
        })
    }

    pub(super) fn live_files(&self) -> impl Iterator<Item = (usize, &'a (Marks, Contacts))> {
        self.found.iter().enumerate().filter_map(|(file, found)| Some((file, found.as_ref()?)))
    }

    /// The function a line is in, or the file outside of functions.
    pub(super) fn at(&self, file: usize, line: usize) -> Option<usize> {
        let symbols = &self.code.symbols;
        let around = self.in_file[file]
            .iter()
            .copied()
            .filter(|i| symbols[*i].kind != SymbolKind::Type && symbols[*i].has_line(line));
        around.reduce(|a, b| {
            if symbols[b].start > symbols[a].start || symbols[a].kind == SymbolKind::File { b } else { a }
        })
    }

    /// Whether a line of a function only runs after something went wrong.
    pub(super) fn is_after_error(&self, function: usize, line: usize) -> bool {
        let marks = self.found[self.code.symbols[function].file].as_ref();
        marks.is_some_and(|(marks, _)| marks.failed.iter().any(|lines| within(line, *lines)))
    }

    pub(super) fn about(&self, symbol: usize) -> String {
        let s = &self.code.symbols[symbol];
        describe(&self.lines[s.file], s.start, self.code.files[s.file].lang, &s.name)
    }

    /// The code that was handed over.
    pub(super) fn given(&self, file: usize, hand: &Hand) -> Option<Stretch> {
        let symbols = &self.code.symbols;
        let name = match &hand.what {
            Handed::Lines(lines) => {
                return Some(Stretch { function: self.at(file, lines.0)?, lines: Some(*lines) });
            }
            Handed::Function(name) => name,
        };
        let is_named = |i: &&usize| symbols[**i].kind == SymbolKind::Function && symbols[**i].name == *name;
        let function = if hand.to.starts_with('@') {
            self.in_file[file].iter().find(|i| is_named(i) && symbols[**i].has_line(hand.line))
        } else {
            self.values.get(&(file, hand.line))?.iter().find(is_named)
        };
        function.map(|i| Stretch::whole(*i))
    }

    /// Value of a string constant, looked for in its own folder. Empty if there is none.
    pub(super) fn constant(&self, file: usize, name: &str) -> String {
        self.find_constant(file, name, 0)
    }

    fn find_constant(&self, file: usize, name: &str, depth: usize) -> String {
        let key = (file, name.to_owned());
        if let Some(known) = self.constants.borrow().get(&key) {
            return known.clone();
        }
        let value = self.look_for_constant(file, name, depth).unwrap_or_default();
        self.constants.borrow_mut().insert(key, value.clone());
        value
    }

    fn look_for_constant(&self, file: usize, name: &str, depth: usize) -> Option<String> {
        let files = &self.code.files;
        let own = &files[file];
        let beside = (0..files.len()).filter(|f| {
            self.live[*f] && files[*f].lang == own.lang && folder(&files[*f].path) == folder(&own.path)
        });
        let mut texts = std::iter::once(file)
            .chain(beside)
            .map(|f| &files[f].text)
            .filter(|text| text.contains(name))
            .peekable();
        texts.peek()?;
        let quoted = r#"["'`]([^"'`]*)["'`]"#;
        let name = regex::escape(name);
        let definition = pattern(&format!(
            r"(?m)(?:^|[\s,(]){name}\s*(?:string|:\s*&?(?:'static )?str)?\s*:?=\s*(?:{quoted}|(\w+)\s*$)"
        ))
        .ok()?;
        let found = texts.find_map(|text| definition.captures(text))?;
        match (found.get(1), found.get(2)) {
            (Some(text), _) => Some(text.as_str().to_owned()),
            (None, Some(other)) if depth < 3 => Some(self.find_constant(file, other.as_str(), depth + 1)),
            _ => None,
        }
    }

    /// Lines between which a call lies that a way does not take.
    pub(super) fn is_skipped(skip: &[Stretch], call: &Link) -> bool {
        skip.iter().any(|s| s.has_line(call.from, call.line))
    }

    pub(super) fn has_lines(&self, symbol: usize, (from, to): (usize, usize)) -> bool {
        let s = &self.code.symbols[symbol];
        within(from, (s.start, s.end)) && within(to, (s.start, s.end))
    }
}
