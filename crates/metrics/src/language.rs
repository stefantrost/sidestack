//! The languages that are known, and what to look for in their syntax trees.

use crate::ignored::{self, Check};
use crate::uses::{self, Reader};

pub(crate) struct Language {
    pub(crate) name: &'static str,
    endings: &'static [&'static str],
    /// `None` when only its lines are counted, with comments.
    pub(crate) syntax: Option<Syntax>,
    /// The language of the scripts in between, if it is one for pages. They say what a page uses.
    pub(crate) scripts: Option<Syntax>,
}

/// What to look for in the syntax tree, by kind of node.
pub(crate) struct Syntax {
    pub(crate) grammar: fn() -> tree_sitter::Language,
    pub(crate) functions: &'static [&'static str],
    /// What a function can belong to.
    pub(crate) types: &'static [&'static str],
    /// What stands between a type and its function in a name.
    pub(crate) joint: &'static str,
    /// Each of these is another way through a function.
    pub(crate) decisions: &'static [&'static str],
    /// Those of which one case is always taken, so that it is no decision.
    pub(crate) exhaustive: &'static [&'static str],
    /// Whether a string that stands alone is a comment.
    pub(crate) has_docstrings: bool,
    /// Loops, and branches other than `if`. For the cognitive complexity, which counts a whole `match` once.
    pub(crate) forks: &'static [&'static str],
    /// Which code drops an error without a word.
    pub(crate) checks: &'static [Check],
    /// Finds what a file takes from others. `None` when that can't be told from one file alone.
    pub(crate) uses: Option<Reader>,
}

const RUST: Syntax = Syntax {
    grammar: || tree_sitter_rust::LANGUAGE.into(),
    functions: &["function_item"],
    types: &["impl_item", "trait_item"],
    joint: "::",
    // Not `?`: like an exception, it only passes on what went wrong.
    decisions: &[
        "if_expression",
        "while_expression",
        "for_expression",
        "loop_expression",
        "match_arm",
        "&&",
        "||",
    ],
    exhaustive: &["match_expression"],
    has_docstrings: false,
    forks: &["while_expression", "for_expression", "loop_expression", "match_expression"],
    checks: ignored::RUST,
    uses: Some(uses::rust),
};

const GO: Syntax = Syntax {
    grammar: || tree_sitter_go::LANGUAGE.into(),
    functions: &["function_declaration", "method_declaration"],
    types: &[],
    joint: ".",
    decisions: &[
        "if_statement",
        "for_statement",
        "expression_case",
        "type_case",
        "communication_case",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
    forks: &["for_statement", "expression_switch_statement", "type_switch_statement", "select_statement"],
    checks: ignored::GO,
    uses: Some(uses::go),
};

const PYTHON: Syntax = Syntax {
    grammar: || tree_sitter_python::LANGUAGE.into(),
    functions: &["function_definition"],
    types: &["class_definition"],
    joint: ".",
    decisions: &[
        "if_statement",
        "elif_clause",
        "for_statement",
        "while_statement",
        "except_clause",
        "case_clause",
        "conditional_expression",
        "for_in_clause",
        "if_clause",
        "boolean_operator",
    ],
    exhaustive: &[],
    has_docstrings: true,
    forks: &[
        "for_statement",
        "while_statement",
        "match_statement",
        "except_clause",
        "except_group_clause",
        "conditional_expression",
    ],
    checks: ignored::PYTHON,
    uses: Some(uses::python),
};

const SWIFT: Syntax = Syntax {
    grammar: || tree_sitter_swift::LANGUAGE.into(),
    functions: &["function_declaration", "init_declaration", "property_declaration"],
    types: &["class_declaration", "protocol_declaration"],
    joint: ".",
    decisions: &[
        "if_statement",
        "guard_statement",
        "for_statement",
        "while_statement",
        "repeat_while_statement",
        "switch_entry",
        "catch_block",
        "ternary_expression",
        "&&",
        "||",
    ],
    exhaustive: &["switch_statement"],
    has_docstrings: false,
    forks: &[
        "guard_statement",
        "for_statement",
        "while_statement",
        "repeat_while_statement",
        "switch_statement",
        "catch_block",
        "ternary_expression",
    ],
    checks: &[],
    // Files of the same target see each other without a word.
    uses: None,
};

/// JavaScript too: this grammar knows all of it.
const TSX: Syntax = Syntax {
    grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    functions: &[
        "function_declaration",
        "generator_function_declaration",
        "method_definition",
        "variable_declarator",
        "public_field_definition",
        "pair",
    ],
    types: &["class_declaration", "abstract_class_declaration"],
    joint: ".",
    decisions: &[
        "if_statement",
        "for_statement",
        "for_in_statement",
        "while_statement",
        "do_statement",
        "switch_case",
        "catch_clause",
        "ternary_expression",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
    forks: &[
        "for_statement",
        "for_in_statement",
        "while_statement",
        "do_statement",
        "switch_statement",
        "catch_clause",
        "ternary_expression",
    ],
    checks: ignored::SCRIPT,
    uses: Some(uses::script),
};

const TYPESCRIPT: Syntax = Syntax { grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), ..TSX };

const SHELL: Syntax = Syntax {
    grammar: || tree_sitter_bash::LANGUAGE.into(),
    functions: &["function_definition"],
    types: &[],
    joint: ".",
    decisions: &[
        "if_statement",
        "elif_clause",
        "for_statement",
        "c_style_for_statement",
        "while_statement",
        "case_item",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
    forks: &["for_statement", "c_style_for_statement", "while_statement", "case_statement"],
    checks: &[],
    uses: None,
};

const fn read_in_full(name: &'static str, endings: &'static [&'static str], syntax: Syntax) -> Language {
    Language { name, endings, syntax: Some(syntax), scripts: None }
}

const fn only_counted(name: &'static str, endings: &'static [&'static str]) -> Language {
    Language { name, endings, syntax: None, scripts: None }
}

const fn with_scripts(name: &'static str, endings: &'static [&'static str]) -> Language {
    Language { name, endings, syntax: None, scripts: Some(TYPESCRIPT) }
}

static LANGUAGES: [Language; 31] = [
    read_in_full("Rust", &["rs"], RUST),
    read_in_full("Go", &["go"], GO),
    read_in_full("Python", &["py"], PYTHON),
    read_in_full("Swift", &["swift"], SWIFT),
    read_in_full("TypeScript", &["ts", "mts", "cts"], TYPESCRIPT),
    read_in_full("TypeScript", &["tsx"], TSX),
    read_in_full("JavaScript", &["js", "jsx", "mjs", "cjs"], TSX),
    read_in_full("Shell", &["sh", "bash"], SHELL),
    only_counted("Zsh", &["zsh"]),
    with_scripts("Svelte", &["svelte"]),
    with_scripts("Vue", &["vue"]),
    only_counted("HTML", &["html", "htm"]),
    only_counted("CSS", &["css", "scss", "sass", "less"]),
    only_counted("SQL", &["sql"]),
    only_counted("C", &["c", "h"]),
    only_counted("C++", &["cc", "cpp", "cxx", "hpp", "hh"]),
    only_counted("C#", &["cs"]),
    only_counted("Objective-C", &["m", "mm"]),
    only_counted("Java", &["java"]),
    only_counted("Kotlin", &["kt", "kts"]),
    only_counted("Scala", &["scala"]),
    only_counted("Dart", &["dart"]),
    only_counted("Ruby", &["rb"]),
    only_counted("PHP", &["php"]),
    only_counted("Lua", &["lua"]),
    only_counted("Zig", &["zig"]),
    only_counted("Elixir", &["ex", "exs"]),
    only_counted("Clojure", &["clj", "cljs"]),
    only_counted("Haskell", &["hs"]),
    only_counted("OCaml", &["ml", "mli"]),
    only_counted("R", &["r"]),
];

pub(crate) fn language(path: &str) -> Option<&'static Language> {
    let (_, ending) = path.rsplit('/').next()?.rsplit_once('.')?;
    LANGUAGES.iter().find(|language| language.endings.iter().any(|e| e.eq_ignore_ascii_case(ending)))
}

/// Whether a file with this path has code in a language that is known here.
pub fn is_code(path: &str) -> bool {
    language(path).is_some() && !path.contains(".min.")
}

/// Which files [`changes`](crate::changes) is about, as git takes them behind `--`.
pub fn patterns() -> impl Iterator<Item = String> {
    let parsed = LANGUAGES.iter().filter(|language| language.syntax.is_some());
    parsed.flat_map(|language| language.endings.iter().map(|ending| format!("*.{ending}")))
}

/// Whether a file with this path only has tests, by the names that are usual for them.
pub fn is_test(path: &str) -> bool {
    const FOLDERS: [&str; 7] = ["test", "tests", "__tests__", "spec", "specs", "testdata", "fixtures"];
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", path));
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    folders.split('/').any(|f| FOLDERS.contains(&&*f.to_lowercase()) || f.ends_with("Tests"))
        || ["test", "tests", "conftest"].contains(&name)
        || name.starts_with("test_")
        || ["_test", "_tests", ".test", ".spec", "Test", "Tests"].iter().any(|end| name.ends_with(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_are_told_by_their_path() {
        for path in [
            "crates/core/tests/traces.rs",
            "src/tests.rs",
            "a_test.go",
            "test_a.py",
            "src/a.test.ts",
            "a.spec.js",
            "AppTests/Model.swift",
            "ModelTests.swift",
            "conftest.py",
        ] {
            assert!(is_code(path) && is_test(path), "{path}");
        }
        for path in ["src/latest.rs", "src/contest.py", "attest/a.go", "src/testing.rs"] {
            assert!(is_code(path) && !is_test(path), "{path}");
        }
        for path in ["README.md", "Makefile", "a.min.js", "rs"] {
            assert!(!is_code(path), "{path}");
        }
        assert!(patterns().any(|pattern| pattern == "*.rs") && patterns().all(|pattern| pattern != "*.css"));
    }
}
