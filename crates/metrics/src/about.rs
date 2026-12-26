//! What a file says about itself in the comment at its top.

use crate::text::regex;

/// The first sentence of it. Empty when there is none. In Go, it is about the whole package.
pub(crate) fn about(language: &str, text: &str) -> String {
    let comment = match language {
        "Rust" => inner_doc(text),
        "Go" => above_package(text),
        "Python" => return docstring(text),
        "TypeScript" | "JavaScript" => at_top(text),
        _ => return String::new(),
    };
    first_sentence(&first_paragraph(&comment))
}

fn inner_doc(text: &str) -> Vec<&str> {
    let is_before = |line: &&str| {
        let line = line.trim_start();
        line.is_empty() || line.starts_with("#!") || line.starts_with("//") && !line.starts_with("//!")
    };
    text.lines().skip_while(is_before).take_while(|line| line.trim_start().starts_with("//!")).collect()
}

fn above_package(text: &str) -> Vec<&str> {
    let (mut comment, mut is_open) = (Vec::new(), false);
    for line in text.lines() {
        if !is_open && line.starts_with("package ") {
            return comment;
        }
        is_open |= line.starts_with("/*");
        if !is_open && !line.starts_with("//") {
            comment.clear();
        } else if !regex!(r"^//(go:|\s*\+build)").is_match(line) {
            comment.push(line);
        }
        is_open &= !line.contains("*/");
    }
    Vec::new()
}

fn docstring(text: &str) -> String {
    let start = regex!(r#"^(?:\s*(?:#[^\n]*)?\n)*[rRuU]?(?:"""((?s:.)*?)"""|'''((?s:.)*?)''')"#);
    let said = start.captures(text).and_then(|found| found.get(1).or(found.get(2)));
    let said: Vec<&str> = said.map(|said| said.as_str().lines().collect()).unwrap_or_default();
    first_sentence(&first_paragraph(&said))
}

/// TypeScript and JavaScript have no comment for a file. One right above some code describes that instead.
fn at_top(text: &str) -> Vec<&str> {
    let is_before = |line: &&str| line.trim().is_empty() || line.starts_with("#!");
    let mut lines = text.lines().skip_while(is_before).peekable();
    let mut comment = Vec::new();
    if lines.peek().is_some_and(|line| line.trim_start().starts_with("/*")) {
        for line in lines.by_ref() {
            comment.push(line);
            if line.contains("*/") {
                break;
            }
        }
    } else {
        while let Some(line) = lines.next_if(|line| line.trim_start().starts_with("//")) {
            comment.push(line);
        }
    }
    let describes_code = lines
        .next()
        .is_some_and(|line| !line.trim().is_empty() && !regex!(r#"^\s*(import\b|["']use )"#).is_match(line));
    let is_legal = regex!(r"(?i)copyright|licen[sc]e|SPDX|eslint|@ts-|-\*-");
    if describes_code || comment.iter().any(|line| is_legal.is_match(line)) { Vec::new() } else { comment }
}

/// Without the signs of the comment, headings, links and quotes of code.
fn first_paragraph(comment: &[&str]) -> String {
    let marks = regex!(r"^(//[/!]?|/\*[*!]?|\*/|\*)\s?");
    let bare = comment.iter().map(|line| {
        let line = marks.replace(line.trim(), "");
        line.strip_suffix("*/").unwrap_or(&line).trim().to_owned()
    });
    let paragraph = bare.skip_while(|line| line.is_empty() || line.starts_with('#'));
    let paragraph: Vec<String> = paragraph.take_while(|line| !line.is_empty()).collect();
    let text = paragraph.join(" ");
    regex!(r"\[([^\]]+)\](\([^)]*\))?").replace_all(&text, "$1").replace('`', "")
}

fn first_sentence(text: &str) -> String {
    // As the documentation of Go wants it to begin.
    let text = regex!(r"^(Package|Command) \S+ (is )?").replace(text, "");
    // One letter before the point is an initial or a part of "e.g.".
    let end = regex!(r#"[^.\s]{2}[.!?](\s+)[A-Z"'(]"#).captures(&text).and_then(|found| found.get(1));
    let text = &text[..end.map_or(text.len(), |space| space.start())];
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_language_has_its_place_for_it() {
        for (language, text, expected) in [
            (
                "Rust",
                "#![allow(x)]\n// Copyright\n\n//! # Title\n//!\n//! Reads [`Files`](a).\n//! And more.\nuse a;",
                "Reads Files.",
            ),
            ("Rust", "/// About f. Not about the file.\nfn f() {}", ""),
            (
                "Go",
                "// Copyright\n\n//go:build unix\n// Package cli reads commands,\n// e.g. This one. Then more.\npackage cli\n",
                "Reads commands, e.g. This one.",
            ),
            ("Go", "/*\nRuns the server.\n*/\npackage main\n// Not this.\n", "Runs the server."),
            ("Go", "// Alone.\n\npackage a\n", ""),
            ("Python", "#!/usr/bin/env python\n# -*- x -*-\n\n\"\"\"Counts. Twice.\"\"\"\n", "Counts."),
            ("Python", "import a\n\"\"\"No docstring.\"\"\"\n", ""),
            (
                "TypeScript",
                "/**\n * talks to the server.\n */\n\nimport a from 'a';\n",
                "Talks to the server.",
            ),
            ("TypeScript", "// Says hello.\nexport function hello() {}\n", ""),
            ("JavaScript", "// Two lines,\n// one sentence\nimport 'a';\n", "Two lines, one sentence"),
            ("JavaScript", "/* Licensed to nobody */\nimport 'a';\n", ""),
            ("JavaScript", "/* Never closed", "Never closed"),
            ("Shell", "# Builds it.\n", ""),
            ("Rust", "", ""),
        ] {
            assert_eq!(about(language, text), expected, "{language}: {text}");
        }
    }
}
