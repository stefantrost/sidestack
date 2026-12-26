//! What there is in the code, and what leads from one of it to another.

/// What a [`Symbol`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SymbolKind {
    /// A function or method.
    Function,
    /// A struct, class, interface, enum and so on.
    Type,
    /// The code outside of any function or type.
    File,
}

/// A function, a type, or the rest of a file.
#[derive(Clone, Debug)]
pub struct Symbol {
    /// As written, without the type it belongs to.
    pub name: String,
    /// The type a method belongs to.
    pub owner: Option<String>,
    pub kind: SymbolKind,
    /// Place in [`Code::files`](crate::Code::files).
    pub file: usize,
    /// First line, from 0.
    pub start: usize,
    /// Last line, from 0.
    pub end: usize,
    /// Whether it is part of a test.
    pub test: bool,
    /// Only announced here, as in an interface. The code is elsewhere.
    pub bodiless: bool,
}

impl Symbol {
    /// Its name for people, with the type it belongs to.
    pub fn label(&self) -> String {
        match (&self.owner, self.kind) {
            (_, SymbolKind::File) => format!("{}, top level", self.name),
            (Some(owner), _) => format!("{owner}.{}", self.name),
            (None, _) => self.name.clone(),
        }
    }

    pub(crate) fn has_line(&self, line: usize) -> bool {
        (self.start..=self.end).contains(&line)
    }
}

/// How one symbol leads to another, the most certain first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkKind {
    /// A call, or a type that is named.
    Direct,
    /// A function handed over as a value: a handler, a callback.
    Value,
    /// From a method of an interface or base class to the code that runs in its place.
    Dispatch,
    /// The type it is called on is not known, but only one method in the project has that name.
    Guess,
}

/// One symbol using another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Link {
    /// Place in [`Code::symbols`](crate::Code::symbols).
    pub from: usize,
    /// Place in [`Code::symbols`](crate::Code::symbols).
    pub to: usize,
    /// Where it happens, from 0, in the file of `from`. A call over several lines counts where it begins.
    pub line: usize,
    pub kind: LinkKind,
}

/// How many calls could be linked, and why the others could not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallStats {
    /// Certain.
    pub resolved: usize,
    /// Linked because only one method has that name, see [`LinkKind::Guess`].
    pub guessed: usize,
    /// Several places in the project are possible, so none was picked.
    pub ambiguous: usize,
    /// Leads to a library, something built in or a local function value. Also when that is only likely, because the
    /// project calls a method with this name on something of a library, too.
    pub external: usize,
}
