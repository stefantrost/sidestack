//! What the syntax tree says about ways into the code, before we know which names are functions.

use super::around::Around;
use crate::syntax::{Lines, Node};
use crate::text::{last_name, regex};

#[derive(Debug, Default)]
pub(super) struct Marks {
    pub(super) hands: Vec<Hand>,
    pub(super) sends: Vec<Sent>,
    pub(super) branches: Vec<Branch>,
    pub(super) forks: Vec<Fork>,
    /// Values of enums that are made, with the line.
    pub(super) made: Vec<(usize, Variant)>,
    /// Lines that only run after an error.
    pub(super) failed: Vec<Lines>,
    pub(super) around: Around,
}

/// A text next to a function that is handed over. Parts that are not in quotes stay as `\0name\0`.
#[derive(Clone, Debug)]
pub(super) struct Word {
    /// Which argument it is.
    pub(super) at: usize,
    pub(super) text: String,
}

#[derive(Clone, Debug)]
pub(super) enum Handed {
    Function(String),
    /// A function without a name.
    Lines(Lines),
}

/// A function handed over next to some words: `mux.HandleFunc("GET /x", h.show)`, `{Use: "run", RunE: run}`.
#[derive(Clone, Debug)]
pub(super) struct Hand {
    pub(super) line: usize,
    /// What it is handed to: a function, a type, or the name of a table. With `@` if it stands above the function.
    pub(super) to: String,
    pub(super) words: Vec<Word>,
    /// Field or argument name.
    pub(super) key: Option<String>,
    pub(super) what: Handed,
}

/// What looks like an HTTP request to somewhere: `do("POST", "/issues/"+id, body)`, `fetch("/issues")`.
#[derive(Clone, Debug)]
pub(super) struct Sent {
    pub(super) line: usize,
    pub(super) method: String,
    /// `\0name\0` stands for what is not in quotes.
    pub(super) path: String,
}

/// Lines that depend on the command word.
#[derive(Clone, Debug)]
pub(super) struct Branch {
    pub(super) lines: Lines,
    pub(super) words: Vec<String>,
    /// Runs for all but these words.
    pub(super) not: bool,
}

/// One of the values of an enum in Rust, such as `Request::Show`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Variant {
    pub(super) of: String,
    pub(super) name: String,
}

/// Lines that depend on which value of an enum it is. Many programs turn the command word into one, and only look at
/// that later.
#[derive(Clone, Debug)]
pub(super) struct Fork {
    pub(super) lines: Lines,
    /// All of the same enum, and at least one.
    pub(super) variants: Vec<Variant>,
    /// Runs for all but these.
    pub(super) not: bool,
    /// Whether what is compared goes by a name such as `command`.
    pub(super) is_typed: bool,
}

const STRINGS: [&str; 5] =
    ["interpreted_string_literal", "raw_string_literal", "string_literal", "string", "template_string"];

pub(super) fn is_string(n: Node<'_>) -> bool {
    STRINGS.contains(&n.kind())
}

fn is_name(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "identifier"
            | "selector_expression"
            | "member_expression"
            | "attribute"
            | "field_expression"
            | "scoped_identifier"
    )
}

fn is_closure(n: Node<'_>) -> bool {
    matches!(
        n.kind(),
        "func_literal" | "arrow_function" | "function_expression" | "lambda" | "closure_expression"
    )
}

pub(super) fn is_method(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
    )
}

fn is_upper(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_uppercase())
}

/// An expression that holds the word a user typed.
fn is_typed(text: &str) -> bool {
    regex!(r"(?i)args|argv|cmd|command|verb|\bsub\b|\bwords\b").is_match(text)
}

fn went_wrong(condition: &str) -> bool {
    regex!(r"(?i)\b\w*err\w*\s*!=\s*nil\b|\berrors\.(Is|As)\(|^\s*(let\s+)?Err\(").is_match(condition)
}

/// What is inside the quotes.
pub(super) fn literal<'t>(n: Node<'t>) -> &'t str {
    let text = n.text();
    let bare = text
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim_start_matches('#')
        .trim_end_matches('#');
    ["\"\"\"", "'''", "\"", "'", "`"]
        .iter()
        .find_map(|quote| bare.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text)
}

/// Text of a string. In `prefix + "/x"` other parts stay as `\0prefix\0`.
fn words_in(n: Node<'_>) -> Option<String> {
    if n.kind() == "template_string" {
        return Some(regex!(r"\$\{([^}]*)\}").replace_all(literal(n), "\0$1\0").into_owned());
    }
    if is_string(n) {
        return Some(literal(n).to_owned());
    }
    if n.kind() != "binary_expression" || !n.text().contains('+') {
        return None;
    }
    let part = |p: Node<'_>| words_in(p).unwrap_or_else(|| format!("\0{}\0", p.text()));
    Some(part(n.field("left")?) + &part(n.field("right")?))
}

fn handed(value: Node<'_>) -> Option<Handed> {
    if is_name(value) {
        Some(Handed::Function(last_name(value.text()).to_owned()))
    } else if is_closure(value) {
        Some(Handed::Lines(value.rows()))
    } else {
        None
    }
}

/// Functions handed to a call that is itself handed to `to`. Each with its line and what it counts as handed to.
fn handed_inside<'t>(value: Node<'t>, to: &'t str) -> Vec<(usize, &'t str, Handed)> {
    let mut out = Vec::new();
    for call in value.find_all(&["call_expression"]) {
        // axum: .route("/x", get(show).post(create)), otherwise a wrapper: login(show)
        let to = call
            .field("function")
            .map(|f| last_name(f.text()).trim())
            .filter(|m| is_method(m) && m.bytes().all(|b| b.is_ascii_lowercase()))
            .unwrap_or(to);
        let functions = call.field("arguments").unwrap_or(call).kids().filter(|f| is_name(*f));
        out.extend(functions.map(|f| (f.row(), to, Handed::Function(last_name(f.text()).to_owned()))));
    }
    out
}

/// An argument, or a field of a value, with the name in front of it.
type Given<'t> = (Option<&'t str>, Node<'t>);

impl Marks {
    pub(super) fn read(root: Node<'_>) -> Self {
        let mut marks = Self::default();
        for n in root.find_all(&["argument_list", "arguments", "literal_value", "pair"]) {
            let Some(parent) = n.parent() else { continue };
            if n.kind() == "pair" {
                marks.add_pair(n, parent);
                continue;
            }
            let to = parent.field("function").or_else(|| parent.field("type")).map_or("", Node::text);
            let given: Vec<_> = n.kids().filter_map(given).collect();
            marks.add(to, &given);
        }
        for n in root.find_all(&["decorated_definition"]) {
            marks.add_decorated(n);
        }
        marks.add_switches(root);
        marks.add_ifs(root);
        marks.add_let_else(root);
        if root.text().contains("::") {
            marks.add_made(root);
        }
        marks.failed.extend(root.find_all(&["except_clause", "catch_clause"]).into_iter().map(Node::rows));
        marks.around = Around::read(root);
        marks
    }

    fn add(&mut self, to: &str, given: &[Given<'_>]) {
        let words: Vec<Word> = given
            .iter()
            .enumerate()
            .filter_map(|(at, (_, value))| Some(Word { at, text: words_in(*value)? }))
            .collect();
        if words.is_empty() {
            return;
        }
        self.add_request(to, given, &words);
        for (key, value) in given {
            let functions = match handed(*value) {
                Some(what) => vec![(value.row(), to, what)],
                None if value.kind() == "call_expression" => handed_inside(*value, to),
                None => Vec::new(),
            };
            self.hands.extend(functions.into_iter().map(|(line, to, what)| Hand {
                line,
                to: to.to_owned(),
                words: words.clone(),
                key: key.map(str::to_owned),
                what,
            }));
        }
    }

    /// A call that looks like it sends an HTTP request.
    fn add_request(&mut self, to: &str, given: &[Given<'_>], words: &[Word]) {
        let called = last_name(to);
        let Some(path) = words.iter().find(|w| regex!(r"^/|^\x00\w+\x00([?/]|$)").is_match(&w.text)) else {
            return;
        };
        if !is_method(called)
            && !matches!(
                called.to_ascii_lowercase().as_str(),
                "fetch" | "request" | "do" | "call" | "send" | "api"
            )
        {
            return;
        }
        let option = || {
            given.iter().find_map(|(_, value)| {
                Some(regex!(r#"\bmethod:\s*["'](\w+)["']"#).captures(value.text())?[1].to_owned())
            })
        };
        let method = match words.iter().find(|w| is_upper(&w.text) && is_method(&w.text)) {
            Some(word) => word.text.clone(),
            None if is_method(called) => called.to_owned(),
            None => option().unwrap_or_else(|| "GET".to_owned()),
        };
        self.sends.push(Sent {
            line: given[path.at].1.row(),
            method: method.to_uppercase(),
            path: path.text.clone(),
        });
    }

    /// `commands = {"run": cmd_run}`
    fn add_pair(&mut self, n: Node<'_>, parent: Node<'_>) {
        let (Some(key), Some(value)) = (n.field("key"), n.field("value")) else { return };
        let mut table = parent.parent();
        while let Some(t) = table.filter(|t| {
            matches!(t.kind(), "as_expression" | "satisfies_expression" | "parenthesized_expression")
        }) {
            table = t.parent();
        }
        let to = table.and_then(|t| t.field("left").or_else(|| t.field("name")));
        if let (Some(to), Some(what)) = (to, handed(value)) {
            let text = if is_string(key) { literal(key) } else { key.text() };
            self.hands.push(Hand {
                line: value.row(),
                to: to.text().to_owned(),
                words: vec![Word { at: 0, text: text.to_owned() }],
                key: None,
                what,
            });
        }
    }

    /// Python: `@app.get("/x")` above a function
    fn add_decorated(&mut self, n: Node<'_>) {
        let Some(name) = n.field("definition").and_then(|d| d.field("name")) else { return };
        for call in n.kids().filter(|d| d.kind() == "decorator").filter_map(|d| d.kid(0)) {
            let is_call = call.kind() == "call";
            let to = if is_call { call.field("function").unwrap_or(call) } else { call };
            let arguments =
                call.field("arguments").filter(|_| is_call).into_iter().flat_map(Node::kids).enumerate();
            let words = arguments
                .filter(|(_, a)| is_string(*a))
                .map(|(at, a)| Word { at, text: literal(a).to_owned() });
            self.hands.push(Hand {
                line: name.row(),
                to: format!("@{}", to.text()),
                words: words.collect(),
                key: None,
                what: Handed::Function(name.text().to_owned()),
            });
        }
    }

    fn add_switches(&mut self, root: Node<'_>) {
        const SWITCHES: [&str; 4] =
            ["expression_switch_statement", "switch_statement", "match_expression", "match_statement"];
        for n in root.find_all(&SWITCHES) {
            let value = n.field("value").or_else(|| n.field("subject")).map_or("", Node::text);
            let cases = n.kids().chain(n.field("body").into_iter().flat_map(Node::kids));
            let cases: Vec<Case<'_>> = cases.filter_map(case).collect();
            let failed = cases.iter().filter(|(when, _)| when.is_some_and(|w| went_wrong(w.text())));
            self.failed.extend(failed.map(|(_, lines)| *lines));
            let has_words = is_typed(value) && self.choose(&cases);
            if !has_words {
                self.fork(&cases, is_typed(value));
            }
        }
    }

    /// All cases of one switch: what the command word is compared to, or nothing for the rest, and what then runs.
    /// False when it isn't compared to texts.
    fn choose(&mut self, cases: &[Case<'_>]) -> bool {
        let named: Vec<_> =
            cases.iter().map(|(when, lines)| (when.map_or_else(Vec::new, strings_in), *lines)).collect();
        let all: Vec<String> = named.iter().flat_map(|(words, _)| words.clone()).collect();
        if all.is_empty() {
            return false;
        }
        self.branches.extend(named.into_iter().map(|(words, lines)| {
            let not = words.is_empty();
            Branch { lines, words: if not { all.clone() } else { words }, not }
        }));
        true
    }

    /// The same for the values of an enum.
    fn fork(&mut self, cases: &[Case<'_>], is_typed: bool) {
        let named: Vec<_> =
            cases.iter().map(|(when, lines)| (when.map_or_else(Vec::new, variants_in), *lines)).collect();
        let all: Vec<Variant> = named.iter().flat_map(|(variants, _)| variants.clone()).collect();
        if all.first().is_none_or(|first| all.iter().any(|variant| variant.of != first.of)) {
            return;
        }
        self.forks.extend(named.into_iter().map(|(variants, lines)| {
            let not = variants.is_empty();
            Fork { lines, variants: if not { all.clone() } else { variants }, not, is_typed }
        }));
    }

    fn add_ifs(&mut self, root: Node<'_>) {
        for n in root.find_all(&["if_statement", "if_expression", "elif_clause"]) {
            let (Some(condition), Some(then)) = (n.field("condition"), n.field("consequence")) else {
                continue;
            };
            if went_wrong(condition.text()) {
                self.failed.push((then.row() + 1, then.rows().1));
            }
            let others: Vec<Lines> = n.fields("alternative").into_iter().map(Node::rows).collect();
            self.add_if_equal(condition, then.rows(), &others);
            self.add_if_let(condition, then.rows(), &others);
        }
    }

    /// `if command == "run"`
    fn add_if_equal(&mut self, condition: Node<'_>, then: Lines, others: &[Lines]) {
        let equal = regex!(r#"^\(?\s*([\w.\[\]()]+)\s*(===?|!==?)\s*["'](.+?)["']\s*\)?$"#)
            .captures(condition.text());
        let Some(equal) = equal.filter(|m| is_typed(&m[1])) else { return };
        let (not, words) = (equal[2].starts_with('!'), vec![equal[3].to_owned()]);
        self.branches.push(Branch { lines: then, words: words.clone(), not });
        let others = others.iter().map(|lines| Branch { lines: *lines, words: words.clone(), not: !not });
        self.branches.extend(others);
    }

    /// Rust: `if let Request::Show { name } = request`
    fn add_if_let(&mut self, condition: Node<'_>, then: Lines, others: &[Lines]) {
        if condition.kind() != "let_condition" {
            return;
        }
        let variants = condition.field("pattern").map_or_else(Vec::new, variants_in);
        if variants.is_empty() {
            return;
        }
        let fork = |(lines, not)| Fork { lines, variants: variants.clone(), not, is_typed: false };
        let all = std::iter::once((then, false)).chain(others.iter().map(|lines| (*lines, true)));
        self.forks.extend(all.map(fork));
    }

    /// Values of enums, wherever they aren't compared with something.
    fn add_made(&mut self, n: Node<'_>) {
        match n.kind() {
            "scoped_identifier" | "scoped_type_identifier" => {
                self.made.extend(variant(n).map(|variant| (n.row(), variant)));
                return;
            }
            "match_pattern" | "tuple_struct_pattern" | "struct_pattern" | "or_pattern" => return,
            _ => {}
        }
        let is_compared = |(kid, name): &(Node<'_>, &str)| match n.kind() {
            "let_condition" | "let_declaration" => *name == "pattern",
            "binary_expression" => variant(*kid).is_some(),
            _ => false,
        };
        for (kid, _) in n.named_kids().into_iter().filter(|kid| !is_compared(kid)) {
            self.add_made(kid);
        }
    }

    /// Rust: `let ["show", name] = words[..] else { ... };`
    fn add_let_else(&mut self, root: Node<'_>) {
        for n in root.find_all(&["let_declaration"]) {
            let (Some(other), Some(pattern)) = (n.field("alternative"), n.field("pattern")) else { continue };
            let words = strings_in(pattern);
            if words.is_empty() || !n.field("value").is_some_and(|v| is_typed(v.text())) {
                continue;
            }
            let mut block = n.parent();
            while let Some(b) = block.filter(|b| b.kind() != "block") {
                block = b.parent();
            }
            self.branches.push(Branch { lines: other.rows(), words: words.clone(), not: true });
            if let Some(block) = block {
                self.branches.push(Branch { lines: (n.rows().1 + 1, block.rows().1), words, not: false });
            }
        }
    }
}

fn given(n: Node<'_>) -> Option<Given<'_>> {
    match n.kind() {
        "literal_element" => Some((None, n.kid(0)?)),
        "keyed_element" => Some((Some(n.kid(0)?.text()), n.kid(1)?.kid(0)?)),
        "keyword_argument" => Some((Some(n.field("name")?.text()), n.field("value")?)),
        _ => Some((None, n)),
    }
}

fn strings_in(n: Node<'_>) -> Vec<String> {
    let found = if is_string(n) { vec![n] } else { n.find_all(&STRINGS) };
    found.into_iter().map(|s| literal(s).to_owned()).collect()
}

/// What a case compares with, or nothing for the rest, and its lines.
type Case<'t> = (Option<Node<'t>>, Lines);

fn case(n: Node<'_>) -> Option<Case<'_>> {
    let when = match n.kind() {
        "default_case" | "switch_default" => None,
        "expression_case" | "switch_case" | "case_clause" => {
            n.field("value").or_else(|| n.field("pattern")).or_else(|| n.kid(0))
        }
        "match_arm" => n.field("pattern").or_else(|| n.kid(0)),
        _ => return None,
    };
    Some((when, n.rows()))
}

/// Rust: `Request::Show`, also with a module in front. Types and their values have a capital letter.
fn variant(n: Node<'_>) -> Option<Variant> {
    let found = regex!(r"^(?:\w+::)*([A-Z]\w*)::([A-Z]\w*)$").captures(n.text())?;
    let is_constant = found[2].len() > 1 && found[2].bytes().all(|b| !b.is_ascii_lowercase());
    (!is_constant).then(|| Variant { of: found[1].to_owned(), name: found[2].to_owned() })
}

/// Those that a pattern compares with. Of `Event::Key(Key::Up)`, only the outer one.
fn variants_in(pattern: Node<'_>) -> Vec<Variant> {
    let guard = pattern.field("condition").map_or(usize::MAX, Node::start);
    let found = pattern.find_all(&["scoped_identifier", "scoped_type_identifier"]).into_iter();
    let mut variants: Vec<Variant> = found.filter(|n| n.start() < guard).filter_map(variant).collect();
    let first = variants.first().map(|variant| variant.of.clone());
    variants.retain(|variant| Some(&variant.of) == first.as_ref());
    variants
}

/// `ShowAll` as `show-all`
pub(super) fn in_kebab_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    let mut after_lower = false;
    for c in name.chars() {
        if after_lower && c.is_ascii_uppercase() {
            out.push('-');
        }
        after_lower = c.is_ascii_lowercase();
        out.push(c.to_ascii_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Grammar;
    use crate::syntax::parse;

    fn read(grammar: Grammar, text: &str) -> Marks {
        parse(grammar, text, Marks::read).unwrap()
    }

    #[test]
    fn takes_texts_out_of_quotes() {
        let of = |text: &str| {
            parse(Grammar::Rust, text, |root| {
                root.find_all(&STRINGS).into_iter().map(|n| literal(n).to_owned()).collect::<Vec<_>>()
            })
            .unwrap()
        };
        assert_eq!(of(r##"f("a", r#"b "c""#, b"d", "")"##), ["a", "b \"c\"", "d", ""]);
    }

    #[test]
    fn finds_routes_and_requests() {
        let marks = read(
            Grammar::Go,
            "package a\nfunc f() {\n\tmux.HandleFunc(\"GET /x\", h.show)\n\tdo(\"POST\", \"/x/\"+id, body)\n}\n",
        );
        assert_eq!(
            (marks.hands[0].to.as_str(), marks.hands[0].words[0].text.as_str()),
            ("mux.HandleFunc", "GET /x")
        );
        assert!(matches!(&marks.hands[0].what, Handed::Function(name) if name == "show"));
        assert_eq!((marks.sends[0].method.as_str(), marks.sends[0].path.as_str()), ("POST", "/x/\0id\0"));
        let axum = read(Grammar::Rust, "fn f() { Router::new().route(\"/x\", get(show).post(create)); }");
        assert_eq!(axum.hands.iter().map(|h| h.to.as_str()).collect::<Vec<_>>(), ["post", "get"]);
    }

    #[test]
    fn finds_what_a_command_word_decides() {
        let marks = read(Grammar::Python, "if sys.argv[1] == \"run\":\n    a()\nelse:\n    b()\n");
        assert_eq!(
            marks.branches.iter().map(|b| (b.lines, b.not)).collect::<Vec<_>>(),
            [((1, 1), false), ((2, 3), true)]
        );
    }

    #[test]
    fn finds_values_of_enums_and_what_they_decide() {
        let marks = read(
            Grammar::Rust,
            "fn f() -> Is {\n    match is {\n        a::Is::Up(Key::Down) | Is::Down => g(Is::Left { x }),\n        _ if x == Is::Same => {}\n    }\n    if let Is::Up = is {\n        Is::Right(1)\n    } else {\n        Is::MAX\n    }\n}\n",
        );
        let forks: Vec<_> = marks
            .forks
            .iter()
            .map(|f| (f.lines, f.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), f.not))
            .collect();
        let both = vec!["Up", "Down"];
        assert_eq!(
            forks,
            [
                ((2, 2), both.clone(), false),
                ((3, 3), both, true),
                ((5, 7), vec!["Up"], false),
                ((7, 9), vec!["Up"], true)
            ]
        );
        let made: Vec<_> = marks.made.iter().map(|(line, v)| (*line, v.name.as_str())).collect();
        assert_eq!(made, [(2, "Left"), (6, "Right")]);
    }

    #[test]
    fn finds_what_runs_after_an_error() {
        assert_eq!(
            read(Grammar::Go, "package a\nfunc f() {\n\tif err != nil {\n\t\tlog()\n\t}\n}\n").failed,
            [(3, 4)]
        );
        assert_eq!(
            read(
                Grammar::Rust,
                "fn f() {\n    match g() {\n        Ok(_) => a(),\n        Err(e) => b(),\n    }\n}\n"
            )
            .failed,
            [(3, 3)]
        );
    }
}
