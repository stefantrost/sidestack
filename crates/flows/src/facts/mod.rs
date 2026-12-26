//! What one file says about itself, before names are resolved across files.

mod go;
mod python;
mod rust;
mod script;

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::language::Family;
use crate::symbols::SymbolKind;
use crate::syntax::{Lines, Node};

/// A type as written: `T`, or `q.T`. Pointers, slices and wrappers such as `Option` are stripped.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TypeRef {
    pub(crate) name: String,
    pub(crate) module: Option<String>,
    /// In Rust, how many `Option`, `Result` and lists are around it. A method called on those is never its own.
    pub(crate) wrapped: usize,
}

impl TypeRef {
    pub(crate) fn new(name: &str) -> Self {
        Self { name: name.to_owned(), module: None, wrapped: 0 }
    }

    fn within(module: Option<&str>, name: &str) -> Self {
        Self { name: name.to_owned(), module: module.map(str::to_owned), wrapped: 0 }
    }
}

/// Just enough of an expression to work out its type once every file is parsed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Name {
        name: String,
        /// Stands before `::`, so it cannot be a variable.
        path: bool,
    },
    /// `of.name`
    Member {
        of: Option<Box<Expr>>,
        name: String,
    },
    Call(Option<Box<Expr>>),
    /// A value of a type that is written there.
    New(TypeRef),
}

impl Expr {
    fn name(name: &str) -> Self {
        Self::Name { name: name.to_owned(), path: false }
    }

    fn member(of: Option<Self>, name: Option<&str>) -> Option<Self> {
        name.map(|name| Self::Member { of: of.map(Box::new), name: name.to_owned() })
    }

    fn call(function: Option<Self>) -> Self {
        Self::Call(function.map(Box::new))
    }

    /// Rust: how often something is taken out of a name before this is there. `None` when it doesn't come from there.
    fn taken_from(&self, name: &str) -> Option<usize> {
        match self {
            Self::Name { name: own, .. } => (own == name).then_some(0),
            Self::Member { of, name: method } => {
                let is_out = ["unwrap", "expect", "unwrap_or_default"].contains(&method.as_str());
                Some(of.as_ref()?.taken_from(name)? + usize::from(is_out))
            }
            Self::Call(function) => match function.as_deref()? {
                // A function with this name
                Self::Name { .. } => None,
                function => function.taken_from(name),
            },
            Self::New(_) => None,
        }
    }

    /// Rust: the same below names that hold what was inside of them by now, each there as often as that was done.
    fn with_taken(self, taken: &[String]) -> Self {
        let inner = |of: Box<Self>| Some(Box::new(of.with_taken(taken)));
        match self {
            Self::Name { ref name, path: false } => {
                let times = taken.iter().filter(|taken| *taken == name).count();
                (0..times).fold(self, |value, _| value.taken_out())
            }
            Self::Member { of: Some(of), name } => Self::Member { of: inner(of), name },
            Self::Call(Some(function)) if !matches!(*function, Self::Name { .. }) => {
                Self::Call(inner(function))
            }
            other => other,
        }
    }

    /// Rust: what is inside of an `Option`, a `Result` or a list, as in `x?`.
    fn taken_out(self) -> Self {
        Self::call(Self::member(Some(self), Some("unwrap")))
    }
}

/// What a local name holds: a declared type, or one of the results of an expression. With neither, only that it is
/// a local name is known.
#[derive(Clone, Debug, Default)]
pub(crate) struct Binding {
    pub(crate) ty: Option<TypeRef>,
    pub(crate) value: Option<Expr>,
    pub(crate) result: usize,
}

impl Binding {
    fn typed(ty: Option<TypeRef>) -> Self {
        Self { ty, ..Self::default() }
    }

    fn value(value: Option<Expr>) -> Self {
        Self { value, ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Import {
    /// Module as written, with `::` in Rust.
    pub(crate) path: String,
    /// Imported name. Absent when the alias stands for the module itself.
    pub(crate) name: Option<String>,
}

#[derive(Debug)]
pub(crate) struct RawSymbol {
    pub(crate) name: String,
    pub(crate) owner: Option<String>,
    pub(crate) kind: SymbolKind,
    pub(crate) lines: Lines,
    pub(crate) test: bool,
    pub(crate) names: HashMap<String, Binding>,
    pub(crate) returns: Vec<Option<TypeRef>>,
    pub(crate) fields: HashMap<String, TypeRef>,
    /// Embedded structs, base classes, implemented traits.
    pub(crate) bases: Vec<TypeRef>,
    /// Go interface: satisfied by its methods, not by declaration.
    pub(crate) structural: bool,
    /// Method announced in an interface or trait, without code.
    pub(crate) bodiless: bool,
}

#[derive(Debug)]
pub(crate) enum Mention {
    Call(Expr),
    /// A function that may be handed over.
    Value(Expr),
    Type(TypeRef),
}

#[derive(Debug)]
pub(crate) struct RawLink {
    pub(crate) from: usize,
    pub(crate) line: usize,
    pub(crate) to: Mention,
}

/// Rust's `impl Trait for Type`. The type can live in another file.
#[derive(Debug)]
pub(crate) struct Impl {
    pub(crate) ty: TypeRef,
    pub(crate) of: TypeRef,
}

/// What surrounds the code being read.
#[derive(Clone)]
struct Place {
    symbol: usize,
    /// The type whose methods these are.
    owner: Option<Rc<str>>,
    test: bool,
}

impl Place {
    fn within(&self, symbol: usize) -> Self {
        Self { symbol, ..self.clone() }
    }

    fn owned(&self, symbol: usize, owner: &str) -> Self {
        Self { symbol, owner: Some(owner.into()), test: self.test }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// The first one stands for code outside of functions and types.
    pub(crate) symbols: Vec<RawSymbol>,
    pub(crate) links: Vec<RawLink>,
    pub(crate) imports: IndexMap<String, Import>,
    pub(crate) impls: Vec<Impl>,
    /// Rust: names that hold what was inside of them, as after `let x = x?;`, each as often as that was done. Only while
    /// reading, for the block that is being read.
    taken: Vec<String>,
}

impl Facts {
    pub(crate) fn read(root: Node<'_>, family: Family, name: &str, line_count: usize, test: bool) -> Self {
        let mut facts = Self::default();
        let place = Place { symbol: 0, owner: None, test };
        facts.define(&place, SymbolKind::File, name, (0, line_count - 1), None);
        match family {
            Family::Go => go::visit(root, &place, &mut facts),
            Family::Rust => rust::visit(root, &place, &mut facts),
            Family::Python => python::visit(root, &place, &mut facts),
            Family::Script => script::visit(root, &place, &mut facts),
        }
        facts
    }

    fn define(
        &mut self,
        place: &Place,
        kind: SymbolKind,
        name: &str,
        lines: Lines,
        owner: Option<&str>,
    ) -> usize {
        self.symbols.push(RawSymbol {
            name: name.to_owned(),
            owner: owner.map(str::to_owned),
            kind,
            lines,
            test: place.test,
            names: HashMap::new(),
            returns: Vec::new(),
            fields: HashMap::new(),
            bases: Vec::new(),
            structural: false,
            bodiless: false,
        });
        self.symbols.len() - 1
    }

    fn in_function(&self, place: &Place) -> bool {
        self.symbols[place.symbol].kind == SymbolKind::Function
    }

    fn at_top(&self, place: &Place) -> bool {
        self.symbols[place.symbol].kind == SymbolKind::File
    }

    /// The first binding of a name counts.
    fn bind(&mut self, place: &Place, name: &str, mut binding: Binding) {
        let names = &mut self.symbols[place.symbol].names;
        if name != "_" && !names.contains_key(name) {
            binding.value = binding.value.map(|value| value.with_taken(&self.taken));
            names.insert(name.to_owned(), binding);
        }
    }

    /// Rust: from here on, a name holds what was inside of it.
    fn take_out(&mut self, place: &Place, name: &str, times: usize) {
        self.bind(place, name, Binding::default());
        self.taken.extend(std::iter::repeat_n(name.to_owned(), times));
    }

    fn import(&mut self, alias: &str, path: impl Into<String>, name: Option<&str>) {
        self.imports.insert(alias.to_owned(), Import { path: path.into(), name: name.map(str::to_owned) });
    }

    fn call(&mut self, place: &Place, at: Node<'_>, to: Option<Expr>) {
        let to = self.held(to);
        self.link(place, at, to.map(Mention::Call));
    }

    fn value(&mut self, place: &Place, at: Node<'_>, to: Option<Expr>) {
        let to = self.held(to);
        self.link(place, at, to.map(Mention::Value));
    }

    /// A name alone stays: it may be a function.
    fn held(&self, to: Option<Expr>) -> Option<Expr> {
        to.map(|to| if matches!(to, Expr::Name { .. }) { to } else { to.with_taken(&self.taken) })
    }

    fn ty(&mut self, place: &Place, at: Node<'_>, to: Option<TypeRef>) {
        self.link(place, at, to.map(Mention::Type));
    }

    fn link(&mut self, place: &Place, at: Node<'_>, to: Option<Mention>) {
        self.links.extend(to.map(|to| RawLink { from: place.symbol, line: at.row(), to }));
    }

    /// The type with this name in the same file.
    fn type_named(&mut self, name: Option<&str>) -> Option<&mut RawSymbol> {
        self.symbols.iter_mut().find(|s| s.kind == SymbolKind::Type && Some(s.name.as_str()) == name)
    }
}
