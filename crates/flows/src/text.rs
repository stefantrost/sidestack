//! Small helpers for text, patterns and paths.

use regex::Regex;

/// A pattern that is compiled once. `\w`, `\d` and `\b` only know ASCII, see [`pattern`].
macro_rules! regex {
    ($pattern:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| crate::text::pattern($pattern).expect("the pattern is valid"));
        &*PATTERN
    }};
}
pub(crate) use regex;

/// Compiles a pattern in which `\w`, `\d` and `\b` only know ASCII. That is what most languages allow in names, and
/// a lot faster.
pub(crate) fn pattern(text: &str) -> Result<Regex, regex::Error> {
    let mut out = String::with_capacity(text.len() * 2);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('w') => out.push_str("[0-9A-Za-z_]"),
            Some('W') => out.push_str("[^0-9A-Za-z_]"),
            Some('d') => out.push_str("[0-9]"),
            Some('b') => out.push_str(r"(?-u:\b)"),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    Regex::new(&out)
}

pub(crate) fn lines(text: &str) -> Vec<&str> {
    text.split('\n').collect()
}

/// Line ends as on Unix, and none at the end, so that the last line has text.
pub(crate) fn clean(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
    match text.strip_suffix('\n') {
        Some(short) => short.to_owned(),
        None => text,
    }
}

pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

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

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder a file is in, "" for the top.
pub(crate) fn folder(path: &str) -> &str {
    path.rfind('/').map_or("", |at| &path[..at])
}

/// The folder a file is in, "." for the top. Goes on from there: the folder of "." is "." again.
pub(crate) fn dirname(path: &str) -> &str {
    path.rfind('/').map_or(".", |at| &path[..at])
}

/// Puts a path after a folder and works out `.` and `..`. The result for the top is ".".
pub(crate) fn join(folder: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() { ".".to_owned() } else { parts.join("/") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pattern is only compiled when it is first used. A broken one would end the program of whoever gets there first.
    #[test]
    fn all_patterns_are_valid() {
        let mut open = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let uses = Regex::new(r##"(?s)regex!\(\s*r(?:"([^"]*)"|#"(.*?)"#)"##).unwrap();
        let mut count = 0;
        while let Some(path) = open.pop() {
            if path.is_dir() {
                open.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for found in uses.captures_iter(&text) {
                    let used = found.get(1).or(found.get(2)).unwrap().as_str();
                    assert!(pattern(used).is_ok(), "{}: {used}", path.display());
                    count += 1;
                }
            }
        }
        assert!(count > 50, "only found {count}");
    }

    #[test]
    fn joins_paths() {
        assert_eq!(join("a/b", "../c"), "a/c");
        assert_eq!(join(".", ""), ".");
        assert_eq!(join("a", "../.."), "..");
        assert_eq!(join("a", "./b/"), "a/b");
    }

    #[test]
    fn folders_of_paths() {
        assert_eq!((folder("a/b.rs"), folder("b.rs")), ("a", ""));
        assert_eq!((dirname("a/b.rs"), dirname("b.rs"), dirname(".")), ("a", ".", "."));
    }

    #[test]
    fn word_patterns_only_know_ascii() {
        let word = pattern(r"\b\w+\b").unwrap();
        assert_eq!(word.find("größe").unwrap().as_str(), "gr");
        assert!(pattern(r"[\w.]+\\w").unwrap().is_match(r"a.b\w"));
    }

    #[test]
    fn takes_the_last_part_of_a_name() {
        assert_eq!(
            ["a.b", "a::b", "a.b::c", "a::b.c", "a", ""].map(last_name),
            ["b", "b", "c", "c", "a", ""]
        );
        // A single colon is no part of a name.
        assert_eq!(last_name("write!(\"{:x}\")"), "write!(\"{:x}\")");
    }

    #[test]
    fn finds_whole_names() {
        assert!(has_word("a.run(x)", "run") && has_word("run", "run"));
        assert!(!has_word("rerun $run runs", "run") && !has_word("x", ""));
    }

    #[test]
    fn cleans_line_ends() {
        assert_eq!(clean("\u{feff}a\r\nb\r\n"), "a\nb");
        assert_eq!(clean("a\n\n"), "a\n");
    }
}
