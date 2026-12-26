//! A part of the syntax tree, with the text it comes from.

/// Lines, both from 0 and included.
pub(crate) type Rows = (usize, usize);

#[derive(Clone, Copy)]
pub(crate) struct Node<'t> {
    raw: tree_sitter::Node<'t>,
    source: &'t str,
}

impl<'t> Node<'t> {
    pub(crate) fn new(raw: tree_sitter::Node<'t>, source: &'t str) -> Self {
        Self { raw, source }
    }

    fn wrap(self, raw: tree_sitter::Node<'t>) -> Self {
        Self { raw, ..self }
    }

    pub(crate) fn kind(self) -> &'t str {
        self.raw.kind()
    }

    pub(crate) fn text(self) -> &'t str {
        self.source.get(self.raw.byte_range()).unwrap_or_default()
    }

    /// Where it begins in the text, in bytes.
    pub(crate) fn start(self) -> usize {
        self.raw.start_byte()
    }

    pub(crate) fn end(self) -> usize {
        self.raw.end_byte()
    }

    pub(crate) fn rows(self) -> Rows {
        (self.raw.start_position().row, self.raw.end_position().row)
    }

    pub(crate) fn before(self) -> Option<Self> {
        self.raw.prev_named_sibling().map(|raw| self.wrap(raw))
    }

    pub(crate) fn field(self, name: &str) -> Option<Self> {
        self.raw.child_by_field_name(name).map(|raw| self.wrap(raw))
    }

    /// Everything directly inside, except for signs and keywords.
    pub(crate) fn kids(self) -> Vec<Self> {
        self.raw.named_children(&mut self.raw.walk()).map(|raw| self.wrap(raw)).collect()
    }

    /// Like [`Node::kids`], with what each is to this one. Empty when the grammar doesn't say.
    pub(crate) fn fields(self) -> Vec<(Self, &'t str)> {
        let mut cursor = self.raw.walk();
        let mut kids = Vec::new();
        let mut more = cursor.goto_first_child();
        while more {
            if cursor.node().is_named() {
                kids.push((self.wrap(cursor.node()), cursor.field_name().unwrap_or_default()));
            }
            more = cursor.goto_next_sibling();
        }
        kids
    }

    /// With signs and keywords.
    pub(crate) fn child(self, at: u32) -> Option<Self> {
        self.raw.child(at).map(|raw| self.wrap(raw))
    }

    /// All of these kinds, itself included, in the order of the code.
    pub(crate) fn find_all(self, kinds: &[&str]) -> Vec<Self> {
        let mut found = Vec::new();
        let mut cursor = self.raw.walk();
        loop {
            let raw = cursor.node();
            if kinds.contains(&raw.kind()) {
                found.push(self.wrap(raw));
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return found;
                }
            }
        }
    }
}
