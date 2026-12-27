//! Links names to what they mean: which function a call leads to, and which code stands behind an interface.

mod index;
mod inherit;
mod types;

use std::collections::HashSet;

use index::{Id, Index, Place};
use inherit::Inheritance;
use types::Types;

use crate::facts::{Expr, Facts, Mention, RawSymbol};
use crate::language::Family;
use crate::modules::Modules;
use crate::symbols::{CallStats, Link, LinkKind, Symbol, SymbolKind};

/// A file that was taken apart.
pub(crate) struct Unit<'a> {
    pub(crate) file: usize,
    /// Languages never call each other by name.
    pub(crate) family: Family,
    pub(crate) facts: &'a Facts,
    /// What its names are visible in: the folder in Go, the file elsewhere.
    pub(crate) scope: &'a str,
}

pub(crate) struct Resolved {
    pub(crate) symbols: Vec<Symbol>,
    pub(crate) links: Vec<Link>,
    pub(crate) calls: CallStats,
}

pub(crate) fn resolve(units: &[Unit<'_>], modules: &Modules<'_>) -> Resolved {
    let index = Index::new(units, modules);
    let inheritance = Inheritance::new(&index);
    let types = Types { index: &index, inheritance: &inheritance };

    let mut links = Links {
        types,
        list: Vec::new(),
        calls: CallStats::default(),
        unclear: Vec::new(),
        outside: HashSet::new(),
    };
    for unit in 0..units.len() {
        links.add_all(unit);
    }
    links.guess();
    inheritance.dispatch(&index, &mut links.list);

    let mut seen = HashSet::with_capacity(links.list.len());
    links.list.retain(|link| seen.insert(*link));
    Resolved {
        symbols: index
            .symbols
            .iter()
            .enumerate()
            .map(|(id, s)| symbol(s, units[index.unit_of[id]].file))
            .collect(),
        links: links.list,
        calls: links.calls,
    }
}

fn symbol(s: &RawSymbol, file: usize) -> Symbol {
    Symbol {
        name: s.name.clone(),
        owner: s.owner.clone(),
        kind: s.kind,
        file,
        start: s.lines.0,
        end: s.lines.1,
        test: s.test,
        bodiless: s.bodiless,
    }
}

/// A call of a method on something whose type is not known.
struct Unclear<'a> {
    from: Id,
    line: usize,
    name: &'a str,
    unit: usize,
}

/// Rust: whether it is the path of a module, as in `a::b`. Types begin with a capital letter.
fn is_module(value: &Expr) -> bool {
    match value {
        Expr::Name { name, path } => *path && name.starts_with(char::is_lowercase),
        Expr::Member { of, name } => {
            name.starts_with(char::is_lowercase) && of.as_deref().is_some_and(is_module)
        }
        Expr::Call(_) | Expr::New(_) => false,
    }
}

struct Links<'a> {
    types: Types<'a>,
    list: Vec<Link>,
    calls: CallStats,
    unclear: Vec<Unclear<'a>>,
    /// Methods that are called on types of libraries. The same name in the project then proves nothing.
    outside: HashSet<(Family, &'a str)>,
}

impl<'a> Links<'a> {
    fn add(&mut self, from: Id, to: Id, line: usize, kind: LinkKind) {
        // Only a function can lead to itself.
        if from != to
            || kind != LinkKind::Direct
            || self.types.index.symbols[from].kind == SymbolKind::Function
        {
            self.list.push(Link { from, to, line, kind });
        }
    }

    fn add_all(&mut self, unit: usize) {
        let index = self.types.index;
        let facts: &'a Facts = index.units[unit].facts;
        for link in &facts.links {
            let around = &facts.symbols[link.from];
            let from = index.first[unit] + link.from;
            match &link.to {
                Mention::Type(ty) => {
                    if let Some(Place::Here(to)) = self.types.find(ty, unit, Some(around))
                        && to != from
                    {
                        self.add(from, to, link.line, LinkKind::Direct);
                    }
                }
                Mention::Value(value) => {
                    if let Some(to) = self.handed_over(value, unit, around) {
                        self.add(from, to, link.line, LinkKind::Value);
                    }
                }
                Mention::Call(function) => self.add_call(from, link.line, function, unit, around),
            }
        }
    }

    /// The function a value stands for, if it is one.
    fn handed_over(&self, value: &Expr, unit: usize, around: &RawSymbol) -> Option<Id> {
        let types = &self.types;
        // A variable can have the same name as the function its value comes from.
        if matches!(value, Expr::Name { name, .. } if around.names.contains_key(name)) {
            return None;
        }
        let Some(Place::Here(to)) = types.callee(value, unit, around, 0) else { return None };
        if types.index.symbols[to].kind != SymbolKind::Function {
            return None;
        }
        // A field can have the same name as a method.
        if let Expr::Member { of, name } = value
            && let Some(Place::Here(ty)) = types.type_of(of.as_deref(), unit, around, 0)
            && types.field_of(ty, name, 0).is_some()
        {
            return None;
        }
        Some(to)
    }

    fn add_call(&mut self, from: Id, line: usize, function: &'a Expr, unit: usize, around: &RawSymbol) {
        let index = self.types.index;
        let family = index.units[unit].family;
        match self.types.callee(function, unit, around, 0) {
            Some(Place::Here(to)) => {
                self.calls.resolved += 1;
                // `Thing()` and `new Thing()` run the constructor, if one is written out.
                let made = (index.symbols[to].kind == SymbolKind::Type)
                    .then(|| {
                        ["__init__", "constructor"]
                            .iter()
                            .find_map(|name| self.types.inheritance.method_of(to, name, 0))
                    })
                    .flatten();
                self.add(from, made.unwrap_or(to), line, LinkKind::Direct);
            }
            Some(Place::Outside) => {
                self.calls.external += 1;
                if let Expr::Member { name, .. } = function {
                    self.outside.insert((family, name));
                }
            }
            None => match function {
                Expr::Member { of, name } => self.add_unclear(from, line, of.as_deref(), name, unit),
                _ => self.calls.external += 1,
            },
        }
    }

    /// Keeps the call of a method, to look for it by its name once it is known which ones libraries have. What has the
    /// path of a module in front is no method.
    fn add_unclear(&mut self, from: Id, line: usize, of: Option<&Expr>, name: &'a str, unit: usize) {
        let index = self.types.index;
        let is_known = index.methods_named.contains_key(&(index.units[unit].family, name));
        if is_known && !of.is_some_and(is_module) {
            self.unclear.push(Unclear { from, line, name, unit });
        } else {
            self.calls.external += 1;
        }
    }

    /// Links calls by the name alone where that leaves no doubt.
    fn guess(&mut self) {
        for Unclear { from, line, name, unit } in std::mem::take(&mut self.unclear) {
            let index = self.types.index;
            let known_outside = self.outside.contains(&(index.units[unit].family, name));
            match index.only(&index.methods_named, unit, name).filter(|_| !known_outside) {
                Some(to) => {
                    self.calls.guessed += 1;
                    self.add(from, to, line, LinkKind::Guess);
                }
                // Most likely one of a library, such as `map`.
                None if known_outside => self.calls.external += 1,
                None => self.calls.ambiguous += 1,
            }
        }
    }
}
