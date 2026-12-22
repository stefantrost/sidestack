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

/// The first `max` characters, marked when something was cut.
pub fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{} […]", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// The start and end of `text`, `max` characters in total. Agents ask their questions last.
pub fn clip_middle(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let half = max / 2;
    let at = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    format!("{}\n[…]\n{}", text[..at(half)].trim_end(), text[at(count - half)..].trim_start())
}
