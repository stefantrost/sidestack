//! Cognitive complexity, as SonarSource defines it: a point for each branch, loop and jump to a label, one more
//! for each level it is nested in, and one for each run of the same `&&` or `||`. A `match` counts once, however
//! many cases it has. Only that a function calls itself isn't noticed.

use crate::syntax::Node;

/// Code that takes points, by where it begins.
pub(crate) struct Cost {
    pub(crate) at: usize,
    pub(crate) points: usize,
}

/// A function inside another one is a level of its own.
const FUNCTIONS: [&str; 14] = [
    "function_declaration",
    "method_declaration",
    "func_literal",
    "function_item",
    "closure_expression",
    "function_definition",
    "lambda",
    "arrow_function",
    "function_expression",
    "generator_function",
    "generator_function_declaration",
    "method_definition",
    "lambda_literal",
    "init_declaration",
];
const IFS: [&str; 2] = ["if_statement", "if_expression"];
const JUMPS: [&str; 5] =
    ["break_statement", "continue_statement", "goto_statement", "break_expression", "continue_expression"];
const LABELS: [&str; 3] = ["label_name", "label", "statement_identifier"];
/// What a branch or loop decides by. That isn't inside of it.
const HEADS: [&str; 13] = [
    "condition",
    "initializer",
    "increment",
    "value",
    "subject",
    "left",
    "right",
    "pattern",
    "for_clause",
    "range_clause",
    "expr",
    "bound_identifier",
    "variable",
];

enum Step<'t> {
    /// Any code. It is in `depth` branches, loops and inner functions, or in no function at all. `joined` says
    /// that the `&&` and `||` around it were counted.
    Walk { node: Node<'t>, depth: Option<usize>, joined: bool },
    /// An `else` or `else if` to a branch at this level.
    Otherwise { node: Node<'t>, level: usize },
}

/// `forks` are the loops, and the branches other than `if`.
pub(crate) fn costs(root: Node<'_>, forks: &[&str]) -> Vec<Cost> {
    // What is left to do, instead of a function that calls itself: code can be nested too deeply for that.
    let mut costs = Costs { forks, found: Vec::new(), open: Vec::new() };
    costs.walk_all(root, None, false);
    while let Some(step) = costs.open.pop() {
        match step {
            Step::Walk { node, depth, joined } => costs.walk(node, depth, joined),
            Step::Otherwise { node, level } => costs.otherwise(node, level),
        }
    }
    costs.found
}

struct Costs<'t, 'f> {
    forks: &'f [&'f str],
    found: Vec<Cost>,
    open: Vec<Step<'t>>,
}

impl<'t> Costs<'t, '_> {
    fn add(&mut self, node: Node<'_>, points: usize) {
        self.found.push(Cost { at: node.start(), points });
    }

    fn walk_all(&mut self, node: Node<'t>, depth: Option<usize>, joined: bool) {
        self.open.extend(node.kids().into_iter().map(|node| Step::Walk { node, depth, joined }));
    }

    fn walk(&mut self, node: Node<'t>, depth: Option<usize>, joined: bool) {
        let level = depth.unwrap_or(0);
        let kind = node.kind();
        let is_if = IFS.contains(&kind);
        if FUNCTIONS.contains(&kind) {
            // The outermost one doesn't count as nesting.
            self.walk_all(node, Some(depth.map_or(0, |depth| depth + 1)), false);
        } else if is_if || self.forks.contains(&kind) {
            self.add(node, 1 + level);
            self.inside(node, level, is_if);
        } else if kind == "else_clause" {
            // Of something that isn't a branch itself, such as `try`.
            self.otherwise(node, level);
        } else if kind == "let_declaration" {
            self.declaration(node, depth);
        } else {
            self.other(node, depth, joined);
        }
    }

    /// The parts of a branch or loop: what it decides by at the level around it, the rest one deeper.
    fn inside(&mut self, node: Node<'t>, level: usize, is_if: bool) {
        // Swift's grammar only has the word.
        let mut after_else = false;
        for (kid, field) in node.fields() {
            let is_clause = matches!(kid.kind(), "else_clause" | "elif_clause");
            if is_clause || is_if && (after_else || field == "alternative") {
                self.open.push(Step::Otherwise { node: kid, level });
            } else {
                let depth = if HEADS.contains(&field) { level } else { level + 1 };
                self.open.push(Step::Walk { node: kid, depth: Some(depth), joined: false });
            }
            after_else |= kid.kind() == "else";
        }
    }

    /// `else` and `else if` take no points for nesting: one has already read the `if`.
    fn otherwise(&mut self, node: Node<'t>, level: usize) {
        self.add(node, 1);
        let is_if = |node: &Node<'_>| IFS.contains(&node.kind());
        let is_clause = node.kind() == "else_clause";
        let next = match node.kind() {
            "elif_clause" => Some(node),
            "else_clause" => node.kids().into_iter().find(is_if),
            _ => Some(node).filter(is_if),
        };
        match next {
            Some(next) => self.inside(next, level, true),
            None if is_clause => self.walk_all(node, Some(level + 1), false),
            None => self.open.push(Step::Walk { node, depth: Some(level + 1), joined: false }),
        }
    }

    /// `let ... else` in Rust is a branch.
    fn declaration(&mut self, node: Node<'t>, depth: Option<usize>) {
        let level = depth.unwrap_or(0);
        for (kid, field) in node.fields() {
            let is_else = field == "alternative";
            if is_else {
                self.add(kid, 1 + level);
            }
            let depth = if is_else { Some(level + 1) } else { depth };
            self.open.push(Step::Walk { node: kid, depth, joined: false });
        }
    }

    fn other(&mut self, node: Node<'t>, depth: Option<usize>, joined: bool) {
        let is_label = |kid: &Node<'_>| LABELS.contains(&kid.kind());
        if JUMPS.contains(&node.kind()) && node.kids().iter().any(is_label) {
            self.add(node, 1);
        }
        let joins = joint(node).is_some();
        if joins && !joined {
            self.add(node, runs(node));
        }
        self.walk_all(node, depth, joins || joined && node.kind() == "parenthesized_expression");
    }
}

/// `&&` or `||`, if that is what the node joins its sides with.
fn joint(node: Node<'_>) -> Option<&'static str> {
    let sign = match node.kind() {
        "let_chain" | "conjunction_expression" => "&&",
        "disjunction_expression" => "||",
        "binary_expression" | "boolean_operator" => node.field("operator")?.kind(),
        // In a shell.
        "list" => node.child(1)?.kind(),
        _ => return None,
    };
    match sign {
        "&&" | "and" => Some("&&"),
        "||" | "or" => Some("||"),
        _ => None,
    }
}

/// How many runs of the same `&&` or `||` a condition has.
fn runs(condition: Node<'_>) -> usize {
    let mut signs = Vec::new();
    // What is left of it, the next on top: a part, or a sign between two.
    let mut open = vec![Ok(condition)];
    while let Some(next) = open.pop() {
        let node = match next {
            Ok(node) => node,
            Err(sign) => {
                signs.push(sign);
                continue;
            }
        };
        if node.kind() == "parenthesized_expression" {
            open.extend(node.kids().into_iter().take(1).map(Ok));
        } else if let Some(sign) = joint(node) {
            let parts = node.kids().into_iter().enumerate();
            let parts = parts.flat_map(|(i, kid)| [(i > 0).then_some(Err(sign)), Some(Ok(kid))]).flatten();
            let parts: Vec<_> = parts.collect();
            open.extend(parts.into_iter().rev());
        }
    }
    signs.dedup();
    signs.len()
}
