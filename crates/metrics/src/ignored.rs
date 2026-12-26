//! Places where something can go wrong and the code goes on without telling anyone. Cleaning up, such as closing
//! a file, doesn't count, nor do questions where "no" is an answer.

use crate::syntax::Node;
use crate::text::{has_word, last_name, regex};

pub(crate) const GO: &[Check] =
    &[(&["if_statement"], go_ignores), (&["assignment_statement", "short_var_declaration"], go_throws_away)];
pub(crate) const PYTHON: &[Check] = &[(&["except_clause"], python_passes), (&["call"], python_suppresses)];
pub(crate) const RUST: &[Check] = &[
    (&["let_declaration"], rust_throws_away),
    (&["expression_statement"], rust_ends_with_ok),
    (&["match_arm"], rust_skips_err),
    (&["if_expression"], rust_only_wants_ok),
];
/// TypeScript and JavaScript.
pub(crate) const SCRIPT: &[Check] =
    &[(&["catch_clause"], script_catches), (&["call_expression"], script_catches_nothing)];

/// All places in the order of the code.
pub(crate) fn ignored<'t>(root: Node<'t>, checks: &[Check]) -> Vec<Node<'t>> {
    let of = |(kinds, is_ignored): &Check| {
        root.find_all(kinds).into_iter().filter(|node| is_ignored(*node) == Some(true)).collect::<Vec<_>>()
    };
    let mut found: Vec<Node<'t>> = checks.iter().flat_map(of).collect();
    found.sort_by_key(|node| node.start());
    found
}

/// What is inside when that is a single part.
fn only(node: Node<'_>) -> Option<Node<'_>> {
    let kids = node.kids();
    if let [kid] = kids[..] { Some(kid) } else { None }
}

/// Calls whose failure nobody can do anything about.
fn is_cleanup(call: Option<Node<'_>>) -> bool {
    let name = call.map_or("", |n| last_name(n.field("function").unwrap_or(n).text()));
    let name = name.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("");
    regex!(r"(?i)^(close|fprint\w*|print\w*|write\w*|remove\w*|flush|sync|kill|wait|shutdown|rollback|release|cancel|send|join|set\w*)$").is_match(name)
}

/// Does nothing that would tell anyone: no call, no error of its own, no `false` or exit code.
fn is_silent(n: Option<Node<'_>>, error: Option<&str>) -> bool {
    let Some(n) = n else { return true };
    let telling = [
        "call_expression",
        "call",
        "macro_invocation",
        "new_expression",
        "throw_statement",
        "raise_statement",
    ];
    n.find_all(&telling).is_empty()
        && !regex!(r"\bErr\b|\b[eE]rr[A-Z]\w*|\bfalse\b|\bFalse\b|\breturn [1-9]").is_match(n.text())
        && !error.is_some_and(|error| has_word(n.text(), error))
}

/// Whether some code of these kinds drops an error. Nothing if it is about something else.
pub(crate) type Check = (&'static [&'static str], fn(Node<'_>) -> Option<bool>);

/// `x, err := f()` in front of a check for `err`.
fn declares(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && text[at + name.len()..].trim_start().starts_with(":=")
    })
}

/// `if err != nil { return nil }`
fn go_ignores(n: Node<'_>) -> Option<bool> {
    let check = regex!(r"^(\w*[eE]rr\w*)\s*([!=]=)\s*nil$").captures(n.field("condition")?.text())?;
    let error = &check[1];
    let first = n.field("initializer");
    // Asking whether something is there or fits a format. No is an answer, not a problem.
    let asks = regex!(
        r"\b(strconv\.\w+|\w*\.?(L?[sS]tat|LookPath|Parse\w*|DecodeString)|json\.Marshal\w*|filepath\.(Abs|Rel|Glob|Match)|\w+\.MatchString)\("
    );
    if first.or_else(|| n.before()).is_some_and(|b| asks.is_match(b.text())) {
        return Some(false);
    }
    let then = n.field("consequence");
    if &check[2] == "!=" {
        return Some(is_silent(then, Some(error)));
    }
    // if x, err := f(); err == nil {...}, and nothing otherwise
    Some(n.field("alternative").is_none() && declares(first?.text(), error) && !has_word(then?.text(), error))
}

/// `x, _ := f()`
fn go_throws_away(n: Node<'_>) -> Option<bool> {
    let (left, right) = (n.field("left")?, n.field("right")?);
    let call = only(right).filter(|call| call.kind() == "call_expression")?;
    let left = left.kids();
    if left.last()?.text() != "_" {
        return Some(false);
    }
    if left.len() == 1 {
        return Some(!is_cleanup(Some(call)));
    }
    // Functions of the library that end with an error worth knowing about.
    let fails =
        regex!(r"^(json\.Unmarshal|os\.(ReadFile|Getwd|UserHomeDir|Open|ReadDir|Executable)|io\.ReadAll)$");
    Some(fails.is_match(call.field("function")?.text()))
}

/// `except Exception: pass`
fn python_passes(n: Node<'_>) -> Option<bool> {
    let what = n.kids().into_iter().find(|k| !matches!(k.kind(), "block" | "comment"));
    let body = n.kids().into_iter().find(|k| k.kind() == "block");
    let Some(what) = what else { return Some(is_silent(body, None)) };
    let named = regex!(r"^([\w.]+)(?:\s+as\s+(\w+))?$").captures(what.text());
    if let Some(named) = named.filter(|m| matches!(&m[1], "Exception" | "BaseException")) {
        return Some(is_silent(body, named.get(2).map(|m| m.as_str())));
    }
    let expected = regex!(r"KeyError|IndexError|StopIteration|ImportError|ModuleNotFound|AttributeError");
    Some(body?.kids().iter().all(|k| k.kind() == "pass_statement") && !expected.is_match(what.text()))
}

/// `with suppress(Exception):`
fn python_suppresses(n: Node<'_>) -> Option<bool> {
    let name = n.field("function")?.text();
    Some(
        (name == "suppress" || name.ends_with(".suppress"))
            && regex!(r"\b(Base)?Exception\b").is_match(n.field("arguments")?.text()),
    )
}

/// `let _ = f();` or `let Ok(x) = f() else { return };`
fn rust_throws_away(n: Node<'_>) -> Option<bool> {
    let pattern = n.field("pattern")?.text();
    if pattern == "_" {
        return Some(n.field("value")?.kind() == "call_expression" && !is_cleanup(n.field("value")));
    }
    Some(pattern.starts_with("Ok(") && is_silent(Some(n.field("alternative")?), None))
}

/// `f().ok();`
fn rust_ends_with_ok(n: Node<'_>) -> Option<bool> {
    let call =
        only(n).filter(|c| c.kind() == "call_expression" && regex!(r"\.ok\(\)\s*;$").is_match(n.text()))?;
    Some(!is_cleanup(call.field("function")?.field("value")))
}

/// `Err(_) => {}`
fn rust_skips_err(n: Node<'_>) -> Option<bool> {
    Some(matches!(n.field("pattern")?.text(), "Err(_)" | "Err(..)") && is_silent(n.field("value"), None))
}

/// `if let Ok(x) = f() { ... }` without an `else`
fn rust_only_wants_ok(n: Node<'_>) -> Option<bool> {
    let condition = n.field("condition").filter(|c| c.kind() == "let_condition")?;
    Some(
        condition.field("pattern")?.text().starts_with("Ok(")
            && condition.field("value")?.kind() == "call_expression"
            && n.field("alternative").is_none(),
    )
}

/// `catch (e) {}`
fn script_catches(n: Node<'_>) -> Option<bool> {
    Some(is_silent(n.field("body"), n.field("parameter").map(Node::text)))
}

/// `.catch(() => {})`
fn script_catches_nothing(n: Node<'_>) -> Option<bool> {
    let arguments = n.field("arguments")?;
    let nothing = regex!(r"^\(\w*\)\s*=>\s*(\{\s*\}|undefined|null|void 0)$");
    Some(n.field("function")?.text().ends_with(".catch") && nothing.is_match(only(arguments)?.text()))
}
