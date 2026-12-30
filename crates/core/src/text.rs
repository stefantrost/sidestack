use std::sync::LazyLock;

use regex::Regex;

static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z))",
        r"|\b(?:sk|pk|rk)[-_][A-Za-z0-9_-]{16,}",
        r"|\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bglpat-[A-Za-z0-9_-]{16,}",
        r"|\bxox[a-z]-[A-Za-z0-9-]{10,}|\bAKIA[A-Z0-9]{16}\b|\bAIza[A-Za-z0-9_-]{30,}",
        r"|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
    ))
    .expect("valid pattern")
});

/// `password=…`, `API_KEY: …` and the like, `Bearer …`, and `user:password@` in URLs.
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)((?:password|passwd|secret|token|api[_-]?key|access[_-]?key)["']?\s*[=:]\s*["']?)[^\s"',;]{6,}"#,
        r"|(\bbearer\s+)[A-Za-z0-9._~+/=-]{12,}",
        r"|(\b[a-z][a-z0-9+.-]*://[^\s/:@]+:)[^\s/@]+@",
    ))
    .expect("valid pattern")
});

/// Replaces what looks like a credential. A safety net, not a guarantee.
pub fn redact(text: &str) -> String {
    let text = SECRET.replace_all(text, "[redacted]");
    ASSIGNED
        .replace_all(&text, |c: &regex::Captures| {
            let at = if c.get(3).is_some() { "@" } else { "" };
            let kept = c.get(1).or(c.get(2)).or(c.get(3)).map_or("", |m| m.as_str());
            format!("{kept}[redacted]{at}")
        })
        .into_owned()
}

/// Drops control characters (terminal escapes) and private-use icons, keeping line breaks.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}'))
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

/// The words of some HTML, in one line.
pub fn unmarked(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("valid pattern"));
    let mut text = TAG.replace_all(html, " ").into_owned();
    // The last one, so that `&amp;lt;` doesn't become a sign.
    for (name, sign) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        text = text.replace(name, sign);
    }
    one_line(&text)
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first words of `text` for the name of a folder or branch, with fewer than `max` characters unless the first one
/// alone has more.
pub fn hyphenated(text: &str, max: usize) -> String {
    let mut name = String::new();
    let text = text.replace(['\'', '’'], "");
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
        if !name.is_empty() {
            if name.chars().count() + word.chars().count() >= max {
                break;
            }
            name.push('-');
        }
        name.push_str(&word.to_lowercase());
    }
    name
}

/// The question at the end of what an agent said, without what it said before. As Markdown.
pub fn last_question(text: &str) -> &str {
    let line = text.trim_end().lines().next_back().unwrap_or_default();
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || "-*>#".contains(c));
    let mut start = 0;
    for (i, sign) in line.char_indices().filter(|(_, c)| matches!(c, '.' | '!')) {
        let word = line[..i].rsplit(' ').next().unwrap_or_default();
        // Not the end of a sentence: `e.g.` and `1.`
        let is_short = word.contains('.') || word.chars().all(|c| c.is_ascii_digit());
        let rest = line[i + sign.len_utf8()..].trim_start_matches(['*', '_', '"', ')', '`']);
        let next = rest.strip_prefix(' ').and_then(|rest| rest.chars().next());
        if !is_short && next.is_some_and(|c| !c.is_lowercase()) {
            start = line.len() - rest.len() + 1;
        }
    }
    line[start..].trim_matches(['*', '_'])
}

/// The first paragraphs of some Markdown, enough to tell what it is about.
pub fn opening(markdown: &str) -> &str {
    const ENOUGH: usize = 300;
    let (mut end, mut fences) = (0, 0);
    for part in markdown.split_inclusive("\n\n") {
        end += part.len();
        fences += part.matches("```").count();
        // Code may have empty lines, and can't be cut there. Nor is it of use to end with what only
        // announces the next part.
        let announces = part.starts_with('#') || part.trim_end().ends_with(':');
        if end >= ENOUGH && fences % 2 == 0 && !announces {
            break;
        }
    }
    markdown[..end].trim_end()
}

/// The first `max` characters, marked when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{} […]", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{last_question, opening, unmarked};

    #[test]
    fn a_question_is_taken_without_what_was_said_before() {
        for (text, question) in [
            ("All done.\n\nShall I push?", "Shall I push?"),
            ("It works. **Tested it!** Shall I push, e.g. to `main`?", "Shall I push, e.g. to `main`?"),
            ("Two ways. Take A? Or B?", "Take A? Or B?"),
            ("- Version 2.1 Is out. **Update?**", "Update?"),
            ("Version 1. Or 2?", "Version 1. Or 2?"),
            ("Fertig. Über Nacht laufen lassen?\n", "Über Nacht laufen lassen?"),
        ] {
            assert_eq!(last_question(text), question, "{text}");
        }
        assert_eq!(unmarked("<p>A &lt;b&gt;\n <b>&amp;lt;</b></p>"), "A <b> &lt;");
    }

    #[test]
    fn an_excerpt_ends_with_a_whole_part_that_says_something() {
        let long = "Words. ".repeat(50).trim_end().to_owned();
        let kept = |text: &str| opening(&format!("{text}\n\nThe rest.")).to_owned();
        assert_eq!(kept(&long), long);
        for text in [
            format!("Short.\n\n```\n{long}\n\nb\n```"),
            format!("{long} Like this:\n\n- a\n- b"),
            format!("Short.\n\n{long}"),
        ] {
            assert_eq!(kept(&text), text);
        }
        assert_eq!(
            opening(&format!("# Title\n\n{long}\n\n## More\n\nThe rest.")),
            format!("# Title\n\n{long}")
        );
        assert_eq!(opening("Short.\n\nAll of it."), "Short.\n\nAll of it.");
        assert_eq!(opening(""), "");
    }
}
