//! Small helpers for text and patterns.

/// A pattern that is compiled once.
macro_rules! regex {
    ($pattern:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("valid pattern"));
        &*PATTERN
    }};
}
pub(crate) use regex;

/// Whether a name stands somewhere in a text, not just as part of a longer one.
pub(crate) fn has_word(text: &str, name: &str) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    !name.is_empty()
        && text
            .match_indices(name)
            .any(|(at, _)| !text[..at].ends_with(is_name) && !text[at + name.len()..].starts_with(is_name))
}

/// The last part of a name like `a.b` or `a::b`.
pub(crate) fn last_name(name: &str) -> &str {
    let name = name.rsplit("::").next().unwrap_or(name);
    name.rsplit('.').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_as_a_whole() {
        assert!(has_word("a.run(x)", "run") && has_word("run", "run"));
        assert!(!has_word("rerun $run runs", "run") && !has_word("x", ""));
        assert_eq!(["a.b", "a::b", "a.b::c", "a", ""].map(last_name), ["b", "b", "c", "a", ""]);
    }
}
