//! What is in a file, by its path.

use crate::text::{file_name, regex};

/// Languages that can call each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Go,
    Rust,
    Python,
    /// TypeScript and JavaScript.
    Script,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Grammar {
    Go,
    Rust,
    Python,
    TypeScript,
    /// JavaScript too: this one knows all of it.
    Tsx,
}

impl Grammar {
    /// How to take a file apart, if we can.
    pub(crate) fn of(path: &str) -> Option<Self> {
        Some(match extension(path) {
            "go" => Self::Go,
            "rs" => Self::Rust,
            "py" => Self::Python,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" | "js" | "mjs" | "cjs" | "jsx" => Self::Tsx,
            _ => return None,
        })
    }

    pub(crate) fn family(self) -> Family {
        match self {
            Self::Go => Family::Go,
            Self::Rust => Family::Rust,
            Self::Python => Family::Python,
            Self::TypeScript | Self::Tsx => Family::Script,
        }
    }
}

fn extension(path: &str) -> &str {
    let name = file_name(path);
    match name.rfind('.') {
        Some(at) if at > 0 => &name[at + 1..],
        _ => "",
    }
}

/// Name of the language of code that is taken apart, "sql", or "" for others.
pub(crate) fn language_of(path: &str) -> &'static str {
    match extension(path) {
        "go" => "go",
        "rs" => "rust",
        "py" => "python",
        "ts" | "mts" | "cts" | "tsx" => "typescript",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "sql" => "sql",
        _ => "",
    }
}

pub(crate) fn is_test(path: &str) -> bool {
    regex!(r"(^|/)(tests?|__tests__|testdata|spec|e2e|fixtures)/|_test\.\w+$|\.(test|spec)\.\w+$|(^|/)(test_[^/]*|conftest)\.py$").is_match(path)
}

/// Whether a file with this path says what the code in its folder is called.
pub fn is_manifest(path: &str) -> bool {
    matches!(file_name(path), "go.mod" | "Cargo.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_languages_by_ending() {
        assert_eq!(language_of("a/b.d.ts"), "typescript");
        assert_eq!(language_of("a/.go"), "");
        assert_eq!(language_of("Makefile"), "");
        assert!(Grammar::of("schema.sql").is_none());
    }

    #[test]
    fn tells_tests_from_code() {
        for path in
            ["tests/a.rs", "a/__tests__/b.js", "a_test.go", "b.spec.ts", "pkg/test_x.py", "conftest.py"]
        {
            assert!(is_test(path), "{path}");
        }
        for path in ["src/latest/a.rs", "contest.py", "attest.go"] {
            assert!(!is_test(path), "{path}");
        }
    }
}
