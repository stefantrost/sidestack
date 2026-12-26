//! Which methods a type has, and which code runs in place of a method that is only announced.

use std::collections::HashSet;

use indexmap::IndexMap;

use super::index::{Id, Index, Place};
use super::types::find;
use crate::facts::TypeRef;
use crate::language::Family;
use crate::symbols::{Link, LinkKind, SymbolKind};

/// How many types above another one are looked at.
pub(super) const MAX_ABOVE: usize = 5;

type Methods<'a> = IndexMap<&'a str, Id>;

pub(super) struct Inheritance<'a> {
    /// By type. The code of a method can sit in another file than its type.
    methods: IndexMap<Id, Methods<'a>>,
    pub(super) parents: IndexMap<Id, Vec<Id>>,
    /// Types with something from a library above them.
    from_outside: HashSet<Id>,
}

/// Only Go has interfaces that fit without saying so.
fn is_go(index: &Index<'_>, ty: Id) -> bool {
    index.units[index.unit_of[ty]].family == Family::Go
}

impl<'a> Inheritance<'a> {
    pub(super) fn new(index: &Index<'a>) -> Self {
        let mut out =
            Self { methods: IndexMap::new(), parents: IndexMap::new(), from_outside: HashSet::new() };
        out.add_methods(index);
        out.add_bases(index);
        out.add_impls(index);
        out
    }

    fn add_methods(&mut self, index: &Index<'a>) {
        for (id, symbol) in index.symbols.iter().enumerate() {
            if let (SymbolKind::Function, Some(owner)) = (symbol.kind, &symbol.owner)
                && let Some(Place::Here(ty)) = find(index, &TypeRef::new(owner), index.unit_of[id], None)
            {
                self.methods.entry(ty).or_default().entry(symbol.name.as_str()).or_insert(id);
            }
        }
    }

    /// Those that a type names where it is declared.
    fn add_bases(&mut self, index: &Index<'a>) {
        for (id, symbol) in index.symbols.iter().enumerate() {
            for base in &symbol.bases {
                match find(index, base, index.unit_of[id], Some(symbol)) {
                    Some(Place::Here(base)) if base != id => self.parents.entry(id).or_default().push(base),
                    Some(Place::Outside) => {
                        self.from_outside.insert(id);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Rust: `impl Trait for Type`
    fn add_impls(&mut self, index: &Index<'a>) {
        for (number, unit) in index.units.iter().enumerate() {
            for one in &unit.facts.impls {
                if let (Some(Place::Here(ty)), Some(Place::Here(of))) =
                    (find(index, &one.ty, number, None), find(index, &one.of, number, None))
                {
                    self.parents.entry(ty).or_default().push(of);
                }
            }
        }
    }

    pub(super) fn parents_of(&self, ty: Id) -> &[Id] {
        self.parents.get(&ty).map_or(&[], Vec::as_slice)
    }

    /// The method of a type, its own or from above.
    pub(super) fn method_of(&self, ty: Id, name: &str, depth: usize) -> Option<Id> {
        if let Some(own) = self.methods.get(&ty).and_then(|m| m.get(name)) {
            return Some(*own);
        }
        if depth > MAX_ABOVE {
            return None;
        }
        self.parents_of(ty).iter().find_map(|above| self.method_of(*above, name, depth + 1))
    }

    /// All methods of a type. Its own come before those from above.
    fn all_methods(&self, ty: Id) -> Methods<'a> {
        let (mut out, mut seen, mut open) = (Methods::new(), HashSet::new(), vec![ty]);
        while let Some(ty) = open.pop() {
            if !seen.insert(ty) {
                continue;
            }
            for (name, method) in self.methods.get(&ty).into_iter().flatten() {
                out.entry(name).or_insert(*method);
            }
            open.extend(self.parents_of(ty).iter().rev());
        }
        out
    }

    /// Adds the links from a method of an interface or base class to the code that runs in its place.
    pub(super) fn dispatch(&self, index: &Index<'a>, links: &mut Vec<Link>) {
        let pairs = self.fitting(index).into_iter().chain(self.overriding(index));
        links.extend(pairs.filter(|(announced, real)| announced != real).map(|(announced, real)| Link {
            from: announced,
            to: real,
            line: index.symbols[announced].lines.0,
            kind: LinkKind::Dispatch,
        }));
    }

    /// Methods of interfaces in Go, each with that of a type that has all the interface wants.
    fn fitting(&self, index: &Index<'a>) -> Vec<(Id, Id)> {
        let mut out = Vec::new();
        let concrete: Vec<_> = self
            .methods
            .keys()
            .filter(|ty| is_go(index, **ty) && !index.symbols[**ty].structural)
            .map(|ty| self.all_methods(*ty))
            .collect();
        for (interface, _) in index.symbols.iter().enumerate().filter(|(_, s)| s.structural) {
            let wanted = self.all_methods(interface);
            // With an interface of a library inside, not all it wants is known.
            if wanted.is_empty() || self.from_outside.contains(&interface) {
                continue;
            }
            for have in concrete.iter().filter(|have| wanted.keys().all(|name| have.contains_key(name))) {
                for (name, announced) in self.methods.get(&interface).into_iter().flatten() {
                    out.push((*announced, have[name]));
                }
            }
        }
        out
    }

    /// Methods of types that others name as their base, each with the one that takes its place there.
    fn overriding(&self, index: &Index<'a>) -> Vec<(Id, Id)> {
        let mut out = Vec::new();
        for (ty, above) in self.parents.iter().filter(|(ty, _)| !is_go(index, **ty)) {
            for (name, real) in self.methods.get(ty).into_iter().flatten() {
                let announced = above.iter().filter_map(|above| self.method_of(*above, name, 0));
                out.extend(announced.map(|announced| (announced, *real)));
            }
        }
        out
    }
}
