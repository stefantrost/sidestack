//! What the code says about itself in comments.

use crate::text::{capitalized, regex};

/// Text of a comment block without its markers, links and code quotes. Only the first paragraph.
fn plain(lines: &[&str]) -> String {
    let marker = regex!(r"^(//[/!]?|/\*\*?|\*/|\*|--|#)\s?");
    let bare = lines.iter().map(|line| {
        let text = marker.replace(line.trim(), "");
        text.strip_suffix("*/").unwrap_or(&text).trim().to_owned()
    });
    let paragraph: Vec<String> =
        bare.skip_while(String::is_empty).take_while(|line| !line.is_empty()).collect();
    let text = regex!(r"\[`([^`]+)`\](\([^)]*\))?").replace_all(&paragraph.join(" "), "$1").replace('`', "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    ["//", "/*", "*", "--"].iter().any(|mark| line.starts_with(mark))
        || (line.starts_with('#') && !line.starts_with("#[") && !line.starts_with("#!"))
}

/// Can stand between a comment and what it describes.
fn is_attribute(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("#[") || line.starts_with('@')
}

/// What the comment right above a line says.
pub(crate) fn comment_above(lines: &[&str], line: usize) -> String {
    let mut end = line;
    while end > 0 && is_attribute(lines[end - 1]) {
        end -= 1;
    }
    let mut start = end;
    while start > 0
        && is_comment(lines[start - 1])
        && !regex!(r"^\s*//(go:|\s*\+build)").is_match(lines[start - 1])
    {
        start -= 1;
    }
    plain(&lines[start..end])
}

/// The text at the start of a Python function or class, or of a file if `head` is empty.
fn docstring(text: &str, head: &'static regex::Regex) -> Option<(usize, String)> {
    let found = head.captures(text)?;
    let inside = found.get(1).or_else(|| found.get(2))?;
    Some((inside.start(), plain(&inside.as_str().split('\n').collect::<Vec<_>>())))
}

/// What the code says about a function or type: the comment above, or Python's docstring.
pub(crate) fn describe(lines: &[&str], start: usize, lang: &str, name: &str) -> String {
    let mut text = comment_above(lines, start);
    if text.is_empty() && lang == "python" {
        let body = lines[start..lines.len().min(start + 40)].join("\n");
        let head = regex!(
            r#"^(?:@.*\n|\s*#.*\n)*\s*(?:async\s+)?(?:def|class)\s(?s:.)*?:\s*(?:#.*)?\n\s*[rRuU]?(?:"""((?s:.)*?)"""|'''((?s:.)*?)''')"#
        );
        // A later text belongs to something inside.
        if let Some((at, said)) = docstring(&body, head)
            && !regex!(r"\n\s*(return|if|for|def|class|self)\b").is_match(&body[..at])
        {
            text = said;
        }
    }
    first_sentence(&text, name)
}

/// What a file says about itself at its top. In Go that describes the whole package.
pub(crate) fn file_comment(lines: &[&str], lang: &str) -> String {
    match lang {
        "go" => lines
            .iter()
            .position(|l| regex!(r"^package \w+").is_match(l))
            .map_or_else(String::new, |at| comment_above(lines, at)),
        "rust" => {
            let text = lines
                .iter()
                .copied()
                .skip_while(|l| l.trim().is_empty())
                .take_while(|l| l.trim_start().starts_with("//!"));
            plain(&text.collect::<Vec<_>>())
        }
        "python" => file_docstring(lines),
        _ => head_comment(lines),
    }
}

fn file_docstring(lines: &[&str]) -> String {
    let start = lines.iter().take_while(|l| l.trim().is_empty() || l.starts_with('#')).count();
    let lines = &lines[start..];
    let text = lines[..lines.len().min(60)].join("\n");
    docstring(&text, regex!(r#"^[rRuU]?(?:"""((?s:.)*?)"""|'''((?s:.)*?)''')"#))
        .map_or_else(String::new, |(_, said)| said)
}

/// The first comment of a file, if it is about the file: not about the function below it, and not a license.
fn head_comment(lines: &[&str]) -> String {
    let start = lines.iter().take_while(|l| l.trim().is_empty() || l.starts_with("#!")).count();
    let lines = &lines[start..];
    let end = if lines.first().is_some_and(|l| l.trim_start().starts_with("/*")) {
        lines.iter().position(|l| l.contains("*/")).map_or(lines.len(), |at| at + 1)
    } else {
        lines.iter().take_while(|l| l.trim_start().starts_with("//")).count()
    };
    // Right above a function, it describes that function.
    let describes_code = lines
        .get(end)
        .is_some_and(|l| !l.trim().is_empty() && !regex!(r#"^\s*(import|["']use )"#).is_match(l));
    if describes_code {
        return String::new();
    }
    let text = plain(&lines[..end]);
    let is_formal = regex!(r"(?i)copyright|licen[sc]e|SPDX|eslint|generated|-\*-").is_match(&text);
    if is_formal { String::new() } else { text }
}

/// The first sentence, without the name in front: "Foo opens x. It ..." becomes "Opens x."
pub(crate) fn first_sentence(text: &str, name: &str) -> String {
    let text = regex!(r"^(Package|Command) \S+ (is )?").replace(text, "");
    // References to other documents don't help in one line.
    let mut text = regex!(r"\s*\((SPEC|see|docs/|AGENTS)[^)]*\)").replace_all(&text, "").into_owned();
    let said = regex!(r#"^"(\w+)""#).replace(&text, "$1").into_owned();
    if let Some(rest) = said
        .strip_prefix(name)
        .filter(|rest| !name.is_empty() && rest.starts_with(|c: char| c.is_whitespace() || c == ':'))
    {
        text = regex!(r"^\s*:?\s*(is |are )?").replace(rest, "").into_owned();
    }
    let end = regex!(r#"[^.\s]{2}[.!?](\s+)[A-Z"'(]"#)
        .captures(&text)
        .and_then(|m| m.get(1))
        .map_or(text.len(), |space| space.start());
    capitalized(&text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_first_sentence_without_the_name() {
        assert_eq!(first_sentence("Foo opens files. It then waits.", "Foo"), "Opens files.");
        // A single letter is an initial, not the end of a sentence.
        assert_eq!(first_sentence("Foo is by J. Doe.", "Foo"), "By J. Doe.");
        assert_eq!(first_sentence("Foot is no Foo, e.g. this. More.", "Foo"), "Foot is no Foo, e.g. this.");
        assert_eq!(first_sentence("Package cli reads commands (see docs/x.md). Yes.", ""), "Reads commands.");
    }

    #[test]
    fn reads_the_comment_above() {
        let lines = ["/** Opens [`it`](x).", " * Really.", " *", " * Later. */", "#[inline]", "fn open() {}"];
        assert_eq!(describe(&lines, 5, "rust", "open"), "Opens it.");
        assert_eq!(comment_above(&["//go:build linux", "func a() {}"], 1), "");
        assert_eq!(comment_above(&["fn a() {}"], 0), "");
    }

    #[test]
    fn reads_docstrings() {
        let lines = ["def run(a: int) -> None:", "    '''Runs it. Twice.'''", "    return"];
        assert_eq!(describe(&lines, 0, "python", "run"), "Runs it.");
        let other = ["def run():", "    return x(", "        \"\"\"Not about run.\"\"\")"];
        assert_eq!(describe(&other, 0, "python", "run"), "");
    }

    #[test]
    fn reads_what_a_file_says_about_itself() {
        assert_eq!(file_comment(&["", "//! Reads.", "", "use a;"], "rust"), "Reads.");
        assert_eq!(file_comment(&["// Copyright 2020", "", "import x"], "typescript"), "");
        assert_eq!(file_comment(&["/* Talks.", " */", "import x"], "typescript"), "Talks.");
        assert_eq!(file_comment(&["// Says hello.", "function hello() {}"], "javascript"), "");
        assert_eq!(file_comment(&["#!/usr/bin/env python", "\"\"\"Counts.\"\"\""], "python"), "Counts.");
        assert_eq!(file_comment(&["/* never closed"], "typescript"), "never closed");
    }
}
