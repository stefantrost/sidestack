//! Syntax trees, with the text they come from.

use crate::language::Grammar;

/// Code nested deeper than this was written by a program. Reading it could use up the stack, which would end the
/// whole program this library is used in.
pub(crate) const MAX_DEPTH: u32 = 1000;

/// First and last line, both from 0 and included.
pub(crate) type Lines = (usize, usize);

/// A part of the code.
#[derive(Clone, Copy)]
pub(crate) struct Node<'t> {
    raw: tree_sitter::Node<'t>,
    source: &'t str,
    /// What kind of node it was reached from. Asking the tree for a parent starts at the top every time.
    above: &'t str,
}

/// Hands the syntax tree of a text to `read`. `None` if it is nested too deeply.
pub(crate) fn parse<T>(grammar: Grammar, text: &str, read: impl FnOnce(Node<'_>) -> T) -> Option<T> {
    let language = match grammar {
        Grammar::Go => tree_sitter_go::LANGUAGE,
        Grammar::Rust => tree_sitter_rust::LANGUAGE,
        Grammar::Python => tree_sitter_python::LANGUAGE,
        Grammar::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Grammar::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
    };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language.into()).expect("the grammar fits the parser");
    let tree = parser.parse(text, None)?;
    let root = Node { raw: tree.root_node(), source: text, above: "" };
    (!too_deep(root.raw)).then(|| read(root))
}

fn too_deep(root: tree_sitter::Node<'_>) -> bool {
    let mut cursor = root.walk();
    loop {
        if cursor.depth() > MAX_DEPTH {
            return true;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

impl<'t> Node<'t> {
    fn wrap(self, raw: tree_sitter::Node<'t>) -> Self {
        Self { raw, source: self.source, above: self.raw.kind() }
    }

    pub(crate) fn kind(self) -> &'t str {
        self.raw.kind()
    }

    /// Kind of the node this one was reached from.
    pub(crate) fn above(self) -> &'t str {
        self.above
    }

    pub(crate) fn id(self) -> usize {
        self.raw.id()
    }

    pub(crate) fn text(self) -> &'t str {
        self.source.get(self.raw.byte_range()).unwrap_or_default()
    }

    pub(crate) fn start(self) -> usize {
        self.raw.start_byte()
    }

    pub(crate) fn end(self) -> usize {
        self.raw.end_byte()
    }

    /// Line it starts in, from 0.
    pub(crate) fn row(self) -> usize {
        self.raw.start_position().row
    }

    pub(crate) fn rows(self) -> Lines {
        (self.row(), self.raw.end_position().row)
    }

    pub(crate) fn parent(self) -> Option<Self> {
        self.raw.parent().map(|raw| Self { raw, source: self.source, above: "" })
    }

    pub(crate) fn field(self, name: &str) -> Option<Self> {
        self.raw.child_by_field_name(name).map(|raw| self.wrap(raw))
    }

    /// All with this field name, such as `a, b` in `a, b int`.
    pub(crate) fn fields(self, name: &str) -> Vec<Self> {
        self.raw
            .children_by_field_name(name, &mut self.raw.walk())
            .filter(|raw| raw.is_named())
            .map(|raw| self.wrap(raw))
            .collect()
    }

    /// Everything directly inside, except for signs and keywords.
    pub(crate) fn kids(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator {
        let list: Vec<Self> =
            self.raw.named_children(&mut self.raw.walk()).map(|raw| self.wrap(raw)).collect();
        list.into_iter()
    }

    /// Like `kids`, with the field name of each, or its kind if it has none.
    pub(crate) fn named_kids(self) -> Vec<(Self, &'t str)> {
        let mut cursor = self.raw.walk();
        let mut out = Vec::new();
        let mut more = cursor.goto_first_child();
        while more {
            let raw = cursor.node();
            if raw.is_named() {
                out.push((self.wrap(raw), cursor.field_name().unwrap_or(raw.kind())));
            }
            more = cursor.goto_next_sibling();
        }
        out
    }

    /// Everything directly inside, with signs and keywords.
    pub(crate) fn all_kids(self) -> Vec<Self> {
        self.raw.children(&mut self.raw.walk()).map(|raw| self.wrap(raw)).collect()
    }

    pub(crate) fn kid(self, i: u32) -> Option<Self> {
        self.raw.named_child(i).map(|raw| self.wrap(raw))
    }

    pub(crate) fn last_kid(self) -> Option<Self> {
        self.kid(u32::try_from(self.raw.named_child_count()).ok()?.checked_sub(1)?)
    }

    /// All of these kinds, itself included, in the order of the code.
    pub(crate) fn find_all(self, kinds: &[&str]) -> Vec<Self> {
        let mut out = Vec::new();
        let mut cursor = self.raw.walk();
        loop {
            let raw = cursor.node();
            if kinds.contains(&raw.kind()) {
                out.push(Self { raw, source: self.source, above: "" });
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return out;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_code_that_is_nested_too_deeply() {
        let deep = format!("package a\nvar x = {}1{}\n", "(".repeat(5000), ")".repeat(5000));
        assert!(parse(Grammar::Go, &deep, |_| ()).is_none());
        assert!(parse(Grammar::Go, "package a\nvar x = ((1))\n", |_| ()).is_some());
    }

    #[test]
    fn finds_itself_and_what_is_inside() {
        let found = parse(Grammar::Python, "f(g(1))\n", |root| {
            let calls = root.find_all(&["call"]);
            let inner = calls[0].find_all(&["call"]).len();
            (calls.iter().map(|c| c.text().to_owned()).collect::<Vec<_>>(), inner)
        });
        assert_eq!(found, Some((vec!["f(g(1))".to_owned(), "g(1)".to_owned()], 2)));
    }
}
