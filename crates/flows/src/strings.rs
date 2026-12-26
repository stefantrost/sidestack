//! Finds the texts in quotes without a syntax tree, line by line.

use crate::text::regex;

/// Finds texts in quotes. Comments are matched as well, because quotes in them don't count.
fn texts_and_comments(lang: &str) -> &'static regex::Regex {
    match lang {
        "go" => regex!(r#"//.*|/\*(?s:.)*?\*/|"(?:\\.|[^"\\\n])*"|`[^`]*`|'(?:\\.|[^'\\\n])*'"#),
        "rust" => regex!(r##"//.*|/\*(?s:.)*?\*/|r#*"|"(?:\\(?s:.)|[^"\\])*"|'(?:\\.[^']*|[^'\\])'"##),
        "python" => regex!(r#"#.*|"""(?s:.)*?"""|'''(?s:.)*?'''|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'"#),
        _ => regex!(r#"//.*|/\*(?s:.)*?\*/|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\(?s:.)|[^\\`])*`"#),
    }
}

/// Where a text or comment ends. Nothing if it is none: a part of a word, or a raw text that is never closed.
fn end_of(found: &regex::Match<'_>, text: &str) -> Option<usize> {
    let inside_word =
        text[..found.start()].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    let raw = found.as_str().strip_prefix('r').and_then(|s| s.strip_suffix('"'));
    if inside_word && (raw.is_some() || found.as_str().starts_with('#')) {
        return None;
    }
    let Some(hashes) = raw else { return Some(found.end()) };
    let close = format!("\"{hashes}");
    Some(found.end() + text[found.end()..].find(&close)? + close.len())
}

/// Per line, what is in quotes, with the quotes. A text over several lines counts for each of them.
pub(crate) fn strings(text: &str, lang: &str) -> Vec<String> {
    let mut out = vec![String::new(); text.split('\n').count()];
    let pattern = texts_and_comments(lang);
    let (mut at, mut row, mut counted) = (0, 0, 0);
    while let Some(found) = pattern.find_at(text, at) {
        let start = found.start();
        let Some(end) = end_of(&found, text) else {
            at = start + 1;
            continue;
        };
        at = end;
        if found.as_str().starts_with(['/', '#']) {
            continue;
        }
        row += text[counted..start].matches('\n').count();
        counted = start;
        for (line, part) in out[row..].iter_mut().zip(text[start..end].split('\n')) {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(part);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_texts_but_no_comments() {
        assert_eq!(
            strings("a := \"x\" // \"no\"\nb := `one\ntwo` + 'c'", "go"),
            ["\"x\"", "`one", "two` 'c'"]
        );
        assert_eq!(strings("x = '#a' # 'b'\ny = \"\"\"c\nd\"\"\"", "python"), ["'#a'", "\"\"\"c", "d\"\"\""]);
    }

    #[test]
    fn finds_raw_texts_in_rust() {
        assert_eq!(
            strings("let a = r#\"say \"hi\"\"#; let b = \"x\"; 'a", "rust"),
            ["r#\"say \"hi\"\"# \"x\""]
        );
        assert_eq!(strings("r\"never closed", "rust"), [""]);
    }
}
