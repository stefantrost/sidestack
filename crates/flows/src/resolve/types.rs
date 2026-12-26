//! Works out what type an expression has, as far as declarations tell.

use super::index::{Id, Index, Place, Want};
use super::inherit::{Inheritance, MAX_ABOVE};
use crate::facts::{Expr, RawSymbol, TypeRef};
use crate::language::Family;
use crate::symbols::SymbolKind;
use crate::text::last_name;

/// How many steps an expression is followed.
const MAX_STEPS: usize = 12;

/// Names a value goes by inside of its own methods.
fn is_self(name: &str) -> bool {
    matches!(name, "Self" | "self" | "this")
}

/// Hands back what it was called on, seen through the wrappers that are stripped from types.
fn passes_through(method: &str) -> bool {
    matches!(
        method,
        "unwrap"
            | "expect"
            | "clone"
            | "default"
            | "borrow"
            | "borrow_mut"
            | "lock"
            | "read"
            | "write"
            | "as_ref"
            | "as_mut"
            | "iter"
            | "iter_mut"
            | "into_iter"
            | "unwrap_or_default"
            | "ok"
            | "first"
            | "last"
            | "next"
            | "to_owned"
    )
}

/// Those of them that hand back what is inside of an `Option`, a `Result` or a list.
fn takes_out(method: &str) -> bool {
    matches!(method, "unwrap" | "expect" | "unwrap_or_default")
}

/// The function whose result a value comes from, as in `name(x)?` or `name(x).sorted()`.
fn called_first(value: &Expr) -> Option<&str> {
    match value {
        Expr::Call(Some(function)) => match function.as_ref() {
            Expr::Name { name, .. } => Some(name),
            function => called_first(function),
        },
        Expr::Member { of: Some(of), .. } => called_first(of),
        _ => None,
    }
}

/// Rust: a path such as `crate::a`, as it is written. `None` for anything else, such as `a.b`.
fn rust_path(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name { name, path: true } => Some(name.clone()),
        Expr::Member { of: Some(of), name } => Some(format!("{}::{name}", rust_path(of)?)),
        _ => None,
    }
}

/// The type a name in a declaration stands for. `around` is where it is written.
pub(super) fn find(
    index: &Index<'_>,
    ty: &TypeRef,
    unit: usize,
    around: Option<&RawSymbol>,
) -> Option<Place> {
    let owner = around.and_then(|s| s.owner.as_deref()).filter(|_| is_self(&ty.name));
    if let (None, Some(module)) = (owner, &ty.module) {
        let within = |module: &str| index.in_module(unit, module, Some(&ty.name), Want::Type);
        return within(module).or_else(|| within(last_name(module))).or(Some(Place::Outside));
    }
    let name = owner.unwrap_or(&ty.name);
    if let Some(here) = index.type_here(unit, name) {
        return Some(Place::Here(here));
    }
    if index.has_import(unit, name) {
        return index.in_module(unit, name, None, Want::Type);
    }
    match index.units[unit].family {
        // They have to name what they bring in.
        Family::Go | Family::Script => Some(Place::Outside),
        // These can bring in names with a star.
        Family::Rust | Family::Python => match index.only_type(unit, name) {
            Some(id) => Some(Place::Here(id)),
            None => (!index.has_type_named(unit, name)).then_some(Place::Outside),
        },
    }
}

pub(super) struct Types<'a> {
    pub(super) index: &'a Index<'a>,
    pub(super) inheritance: &'a Inheritance<'a>,
}

impl Types<'_> {
    pub(super) fn find(&self, ty: &TypeRef, unit: usize, around: Option<&RawSymbol>) -> Option<Place> {
        find(self.index, ty, unit, around)
    }

    /// The type of a field, its own or from above.
    pub(super) fn field_of(&self, ty: Id, name: &str, depth: usize) -> Option<Place> {
        let symbol = self.index.symbols[ty];
        if let Some(field) = symbol.fields.get(name) {
            return self.find(field, self.index.unit_of[ty], Some(symbol));
        }
        if depth > MAX_ABOVE {
            return None;
        }
        self.inheritance.parents_of(ty).iter().find_map(|above| self.field_of(*above, name, depth + 1))
    }

    /// The function or type that is called.
    pub(super) fn callee(
        &self,
        called: &Expr,
        unit: usize,
        around: &RawSymbol,
        steps: usize,
    ) -> Option<Place> {
        if steps > MAX_STEPS {
            return None;
        }
        match called {
            Expr::Name { name, .. } => self.named(name, unit, around),
            Expr::Member { of, name } => {
                if let Some(found) = self.in_module(of.as_deref(), name, unit, around) {
                    return Some(found);
                }
                match self.type_of(of.as_deref(), unit, around, steps + 1)? {
                    Place::Here(ty) if self.wrapped(of.as_deref(), unit, around, steps + 1) == 0 => {
                        Some(self.inheritance.method_of(ty, name, 0).map_or(Place::Outside, Place::Here))
                    }
                    _ => Some(Place::Outside),
                }
            }
            Expr::Call(_) | Expr::New(_) => None,
        }
    }

    fn named(&self, name: &str, unit: usize, around: &RawSymbol) -> Option<Place> {
        if let Some(local) = around.names.get(name) {
            // `let name = name(x)?` still calls the function.
            if local.value.as_ref().and_then(called_first) != Some(name) {
                return Some(Place::Outside);
            }
        }
        if name == "super" {
            return None;
        }
        if let Some(here) = self.index.here(unit, name) {
            return Some(Place::Here(here));
        }
        if self.index.has_import(unit, name) {
            return self.index.in_module(unit, name, None, Want::Any);
        }
        if is_self(name) { self.find(&TypeRef::new(name), unit, Some(around)) } else { Some(Place::Outside) }
    }

    /// `module.name`, if what is before the dot is a module.
    fn in_module(&self, of: Option<&Expr>, name: &str, unit: usize, around: &RawSymbol) -> Option<Place> {
        // In Rust, a dot never comes after a module.
        let is_rust = self.index.units[unit].family == Family::Rust;
        match of? {
            Expr::Name { name: module, path }
                if (*path || !is_rust && !around.names.contains_key(module)) && !is_self(module) =>
            {
                if self.index.type_here(unit, module).is_some() {
                    return None;
                }
                self.index.in_module(unit, module, Some(name), Want::Any)
            }
            of @ Expr::Member { name: module, .. } if is_rust && !self.index.has_type_named(unit, module) => {
                let within = |module: &str| self.index.in_module(unit, module, Some(name), Want::Any);
                // What comes through another module goes by its last name.
                rust_path(of).and_then(|path| within(&path)).or_else(|| within(module))
            }
            _ => None,
        }
    }

    /// `module.Type`. `None` when what is before the dot is no module: `module.variable` stays unknown.
    fn type_in_module(
        &self,
        of: Option<&Expr>,
        name: &str,
        unit: usize,
        around: &RawSymbol,
    ) -> Option<Place> {
        let of = of?;
        let within = |module: &str| self.index.in_module(unit, module, Some(name), Want::Type);
        if self.index.units[unit].family == Family::Rust
            && let Some(path) = rust_path(of).filter(|path| !is_self(path))
        {
            return within(&path);
        }
        match of {
            Expr::Name { name: module, path }
                if (*path || !around.names.contains_key(module)) && self.index.has_import(unit, module) =>
            {
                within(module)
            }
            _ => None,
        }
    }

    pub(super) fn type_of(
        &self,
        value: Option<&Expr>,
        unit: usize,
        around: &RawSymbol,
        steps: usize,
    ) -> Option<Place> {
        let value = value.filter(|_| steps <= MAX_STEPS)?;
        match value {
            Expr::New(ty) => self.find(ty, unit, Some(around)),
            Expr::Call(function) => self.result(function.as_deref()?, 0, unit, around, steps + 1),
            Expr::Name { name, path } => self.type_of_name(name, *path, unit, around, steps),
            Expr::Member { of, name } => {
                if let Some(found) = self.type_in_module(of.as_deref(), name, unit, around) {
                    return Some(found);
                }
                match self.type_of(of.as_deref(), unit, around, steps + 1)? {
                    Place::Here(ty) => self.field_of(ty, name, 0),
                    Place::Outside => Some(Place::Outside),
                }
            }
        }
    }

    /// Rust: how many `Option`, `Result` and lists are around a value. Its type goes by what is inside.
    fn wrapped(&self, value: Option<&Expr>, unit: usize, around: &RawSymbol, steps: usize) -> usize {
        let is_rust = self.index.units[unit].family == Family::Rust;
        let Some(value) = value.filter(|_| is_rust && steps <= MAX_STEPS) else { return 0 };
        match value {
            Expr::New(ty) => ty.wrapped,
            Expr::Call(function) => self.wrapped_result(function.as_deref(), unit, around, steps + 1),
            Expr::Member { of, name } => match self.type_of(of.as_deref(), unit, around, steps + 1) {
                Some(Place::Here(ty)) => self.index.symbols[ty].fields.get(name).map_or(0, |ty| ty.wrapped),
                _ => 0,
            },
            Expr::Name { name, path } => {
                let variable = around.names.get(name).or_else(|| self.index.variable(unit, name));
                match variable.filter(|_| !path).map(|variable| (&variable.ty, &variable.value)) {
                    Some((Some(ty), _)) => ty.wrapped,
                    Some((None, Some(value))) if value != &Expr::Name { name: name.clone(), path: false } => {
                        self.wrapped(Some(value), unit, around, steps + 1)
                    }
                    _ => 0,
                }
            }
        }
    }

    fn wrapped_result(
        &self,
        function: Option<&Expr>,
        unit: usize,
        around: &RawSymbol,
        steps: usize,
    ) -> usize {
        let called = function.and_then(|function| self.callee(function, unit, around, steps));
        match (called, function) {
            (Some(Place::Here(id)), _) => {
                let returned = self.index.symbols[id].returns.first();
                returned.and_then(Option::as_ref).map_or(0, |ty| ty.wrapped)
            }
            (_, Some(Expr::Member { of, name })) if passes_through(name) => {
                let wrapped = self.wrapped(of.as_deref(), unit, around, steps);
                wrapped.saturating_sub(usize::from(takes_out(name)))
            }
            _ => 0,
        }
    }

    fn type_of_name(
        &self,
        name: &str,
        path: bool,
        unit: usize,
        around: &RawSymbol,
        steps: usize,
    ) -> Option<Place> {
        let variable = if path && !is_self(name) {
            None
        } else {
            around.names.get(name).or_else(|| self.index.variable(unit, name))
        };
        let Some(variable) = variable else {
            let found = self.find(&TypeRef::new(name), unit, Some(around));
            return found.filter(|f| *f != Place::Outside || self.index.has_import(unit, name));
        };
        if let Some(ty) = &variable.ty {
            return self.find(ty, unit, Some(around));
        }
        match variable.value.as_ref()? {
            Expr::Name { name: same, .. } if same == name => None,
            Expr::Call(function) => {
                self.result(function.as_deref()?, variable.result, unit, around, steps + 1)
            }
            value => self.type_of(Some(value), unit, around, steps + 1),
        }
    }

    /// The type of one of the results of a function.
    fn result(
        &self,
        function: &Expr,
        which: usize,
        unit: usize,
        around: &RawSymbol,
        steps: usize,
    ) -> Option<Place> {
        if let Expr::Member { of, name } = function
            && passes_through(name)
            && let Some(Place::Here(ty)) = self.type_of(of.as_deref(), unit, around, steps + 1)
            && (self.inheritance.method_of(ty, name, 0).is_none()
                || self.wrapped(of.as_deref(), unit, around, steps + 1) > 0)
        {
            return Some(Place::Here(ty));
        }
        match self.callee(function, unit, around, steps)? {
            // What `x.map(f)` of an `Option` returns is up to `f`.
            Place::Outside => match function {
                Expr::Member { of, .. } if self.wrapped(of.as_deref(), unit, around, steps + 1) > 0 => None,
                _ => Some(Place::Outside),
            },
            Place::Here(id) => {
                let symbol = self.index.symbols[id];
                if symbol.kind == SymbolKind::Type {
                    return Some(Place::Here(id));
                }
                self.find(symbol.returns.get(which)?.as_ref()?, self.index.unit_of[id], Some(symbol))
            }
        }
    }
}
