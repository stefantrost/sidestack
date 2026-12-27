//! Where to find a symbol by its name.

use std::collections::HashMap;

use super::Unit;
use crate::facts::{Binding, RawSymbol};
use crate::language::Family;
use crate::modules::{Modules, Target};
use crate::symbols::SymbolKind;

pub(super) type Id = usize;

/// What a name stands for. Together with `None` for "no idea".
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    Here(Id),
    /// Code outside of the project.
    Outside,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Want {
    Type,
    Any,
}

/// So many modules can hand something on before it is where it is written.
const MAX_HANDED: usize = 6;

type Named<'a> = HashMap<(Family, &'a str), Vec<Id>>;

pub(super) struct Index<'a> {
    pub(super) units: &'a [Unit<'a>],
    modules: &'a Modules<'a>,
    pub(super) symbols: Vec<&'a RawSymbol>,
    pub(super) unit_of: Vec<usize>,
    /// By unit, the place of its first symbol.
    pub(super) first: Vec<Id>,
    /// By unit and alias, where its imports lead.
    targets: Vec<HashMap<&'a str, Option<Target>>>,
    /// By scope and name.
    functions_in: HashMap<(&'a str, &'a str), Id>,
    types_in: HashMap<(&'a str, &'a str), Id>,
    functions_named: Named<'a>,
    pub(super) types_named: Named<'a>,
    pub(super) methods_named: Named<'a>,
    /// By scope, its files.
    units_in: HashMap<&'a str, Vec<usize>>,
    /// By scope, what stands for code outside of functions.
    tops: HashMap<&'a str, Vec<&'a RawSymbol>>,
}

/// By alias, where the imports of a file lead.
fn targets<'a>(unit: &'a Unit<'a>, modules: &Modules<'_>) -> HashMap<&'a str, Option<Target>> {
    let imports = unit.facts.imports.iter();
    imports.map(|(alias, import)| (alias.as_str(), modules.resolve(unit.file, import))).collect()
}

impl<'a> Index<'a> {
    pub(super) fn new(units: &'a [Unit<'a>], modules: &'a Modules<'a>) -> Self {
        let mut index = Self {
            units,
            modules,
            symbols: Vec::new(),
            unit_of: Vec::new(),
            first: Vec::with_capacity(units.len()),
            targets: units.iter().map(|unit| targets(unit, modules)).collect(),
            functions_in: HashMap::new(),
            types_in: HashMap::new(),
            functions_named: HashMap::new(),
            types_named: HashMap::new(),
            methods_named: HashMap::new(),
            units_in: HashMap::new(),
            tops: HashMap::new(),
        };
        for (number, unit) in units.iter().enumerate() {
            index.first.push(index.symbols.len());
            index.units_in.entry(unit.scope).or_default().push(number);
            for symbol in &unit.facts.symbols {
                index.add(number, unit, symbol);
            }
        }
        index
    }

    fn add(&mut self, number: usize, unit: &'a Unit<'a>, symbol: &'a RawSymbol) {
        let id = self.symbols.len();
        self.symbols.push(symbol);
        self.unit_of.push(number);
        let (local, named) = ((unit.scope, symbol.name.as_str()), (unit.family, symbol.name.as_str()));
        match symbol.kind {
            SymbolKind::File => self.tops.entry(unit.scope).or_default().push(symbol),
            SymbolKind::Type => {
                self.types_in.entry(local).or_insert(id);
                self.types_named.entry(named).or_default().push(id);
            }
            SymbolKind::Function if symbol.owner.is_some() => {
                self.methods_named.entry(named).or_default().push(id)
            }
            SymbolKind::Function => {
                self.functions_in.entry(local).or_insert(id);
                self.functions_named.entry(named).or_default().push(id);
            }
        }
    }

    pub(super) fn has_import(&self, unit: usize, name: &str) -> bool {
        self.targets[unit].contains_key(name)
    }

    pub(super) fn type_here(&self, unit: usize, name: &str) -> Option<Id> {
        self.types_in.get(&(self.units[unit].scope, name)).copied()
    }

    /// A function or type in the same scope.
    pub(super) fn here(&self, unit: usize, name: &str) -> Option<Id> {
        self.functions_in.get(&(self.units[unit].scope, name)).copied().or_else(|| self.type_here(unit, name))
    }

    /// The one with this name, if there is only one in all files of the language.
    pub(super) fn only(&self, named: &Named<'a>, unit: usize, name: &str) -> Option<Id> {
        match named.get(&(self.units[unit].family, name))?.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }

    pub(super) fn only_type(&self, unit: usize, name: &str) -> Option<Id> {
        self.only(&self.types_named, unit, name)
    }

    pub(super) fn has_type_named(&self, unit: usize, name: &str) -> bool {
        self.types_named.contains_key(&(self.units[unit].family, name))
    }

    /// A variable outside of functions.
    pub(super) fn variable(&self, unit: usize, name: &str) -> Option<&'a Binding> {
        self.tops.get(self.units[unit].scope)?.iter().find_map(|top| top.names.get(name))
    }

    /// Where a module leads that goes by an alias or, in Rust, by a path such as `crate::a`. `None` when that isn't
    /// known, and nothing inside of it outside of the project.
    fn module(&self, unit: usize, path: &str) -> Option<Option<Target>> {
        if let Some(target) = self.targets[unit].get(path) {
            return Some(target.clone());
        }
        let segments: Vec<&str> = path.split("::").collect();
        let found = match self.targets[unit].get(segments[0]) {
            Some(None) => return Some(None),
            // `use a::b;` and then `b::c`
            Some(Some(target)) if target.name.is_none() => self.modules.below(&target.scope, &segments[1..]),
            _ => self.modules.from(self.units[unit].file, &segments),
        };
        found.map(Some)
    }

    /// What `alias.name` stands for, or `alias` alone.
    pub(super) fn in_module(
        &self,
        unit: usize,
        alias: &str,
        name: Option<&str>,
        want: Want,
    ) -> Option<Place> {
        let Some(target) = self.module(unit, alias)? else { return Some(Place::Outside) };
        // `import x` then `x.y.z`: an alias that already names something cannot be looked into further.
        let wanted = match (name, target.name.as_deref()) {
            (Some(_), Some(_)) | (None, None) => return None,
            (Some(name), None) | (None, Some(name)) => name,
        };
        if let Some(id) = self.in_scope(&target.scope, wanted, want) {
            return Some(Place::Here(id));
        }
        if self.is_variable(&target.scope, wanted) {
            return None;
        }
        // Not where the import points: handed on from there. The import proves it is ours.
        let found = self.handed_on(&target.scope, wanted, want, 0);
        found.or_else(|| self.only_wanted(unit, wanted, want).map(Place::Here))
    }

    /// What a module has from elsewhere, as with `pub use a::b;`.
    fn handed_on(&self, scope: &str, name: &str, want: Want, steps: usize) -> Option<Place> {
        let units = self.units_in.get(scope).filter(|_| steps < MAX_HANDED)?;
        let Some(target) = units.iter().find_map(|unit| self.targets[*unit].get(name))? else {
            return Some(Place::Outside);
        };
        let name = target.name.as_deref()?;
        let found = self.in_scope(&target.scope, name, want).map(Place::Here);
        found.or_else(|| self.handed_on(&target.scope, name, want, steps + 1))
    }

    fn in_scope(&self, scope: &str, name: &str, want: Want) -> Option<Id> {
        let function = (want == Want::Any).then(|| self.functions_in.get(&(scope, name))).flatten();
        function.or_else(|| self.types_in.get(&(scope, name))).copied()
    }

    /// Whether this is a variable outside of functions.
    fn is_variable(&self, scope: &str, name: &str) -> bool {
        self.tops.get(scope).is_some_and(|tops| tops.iter().any(|top| top.names.contains_key(name)))
    }

    /// The function or type with this name, if there is only one in all files of the language.
    fn only_wanted(&self, unit: usize, name: &str, want: Want) -> Option<Id> {
        let function = (want == Want::Any).then(|| self.only(&self.functions_named, unit, name)).flatten();
        function.or_else(|| self.only_type(unit, name))
    }
}
