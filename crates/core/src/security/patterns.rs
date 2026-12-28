//! What keys and tokens look like. Nearly all are told by their form alone, because nobody reads a list with many false
//! alarms for long.

use std::fmt::Write;
use std::ops::Range;
use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder};
use sha2::{Digest, Sha256};

/// Each begins with something that is hardly ever there by chance. Transcripts have megabytes of base64, in which any
/// short text turns up. None of them may have a group of its own.
const KINDS: [(&str, &str); 18] = [
    ("Claude login token", r"sk-ant-o[ar]t\d\d-[\w-]{80,}"),
    ("Anthropic key", r"sk-ant-[a-z]+\d\d-[\w-]{80,}"),
    ("OpenAI key", r"sk-(?:proj|svcacct|admin)-[\w-]{40,}|sk-[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}"),
    ("OpenRouter key", r"sk-or-v1-[0-9a-f]{64}"),
    ("Stripe key", r"[rs]k_live_[A-Za-z0-9]{20,}"),
    ("GitHub token", r"gh[pousr]_[A-Za-z0-9]{36,}|github_pat_\w{60,}"),
    ("GitLab token", r"glpat-[\w-]{20,}"),
    ("Slack token", r"xox[abeprs]-[A-Za-z0-9-]{24,}"),
    ("Slack webhook", r"hooks\.slack\.com/services/T\w{6,}/B\w{6,}/\w{20,}"),
    ("AWS key", r"A[KS]IA[A-Z2-7]{16}\b"),
    ("Google key", r"AIza[\w-]{35}"),
    ("Google client secret", r"GOCSPX-[\w-]{28}"),
    ("npm token", r"npm_[A-Za-z0-9]{36}"),
    ("PyPI token", r"pypi-AgEIcHlwaS5vcmc[\w-]{50,}"),
    ("Hugging Face token", r"hf_[A-Za-z0-9]{34}"),
    ("SendGrid key", r"SG\.[\w-]{22}\.[\w-]{43}"),
    ("DigitalOcean token", r"do[opr]_v1_[a-f0-9]{64}"),
    ("Private key", r"-----BEGIN (?:[A-Z]+ )*PRIVATE KEY-----(?:[A-Za-z0-9+/=\s]|\\+[nr]){100,}"),
];

/// Passwords have no form, only words around them. Good enough for the settings of agents, where a command that was
/// allowed once stays with all that was typed in it. Elsewhere, these mostly match documentation and tests.
const PASSWORDS: [&str; 5] = [
    r#"(?:PGPASSWORD|MYSQL_PWD|REDISCLI_AUTH)=(VALUE)"#,
    r#"\bsshpass\s+-p\s*(VALUE)"#,
    r#"\bmysql(?:dump|admin)?\s[^"\n]*?-p(VALUE)"#,
    r#"\bbearer\s+(VALUE)"#,
    r#"(?:password|passwd|secret|token|api[_-]?key)(?:\\?["'])?\s*[=:]\s*(?:\\?["'])?(VALUE)"#,
];
/// Not one that the shell or the agent fills in.
const VALUE: &str = r#"[^\s"'\\$<>{}()*`,;]{6,}"#;
/// A password in an address, and the computer it is for.
const ADDRESS: &str = r#"\b[a-z][a-z0-9+.-]*://[^\s/:@"'$]*:([^\s/@"'$<{]{3,})@([\w.-]+)"#;

static KEYS: LazyLock<Regex> = LazyLock::new(|| {
    let kinds: Vec<String> = KINDS.iter().map(|(_, pattern)| format!("({pattern})")).collect();
    compiled(&kinds.join("|"), false)
});
static PASSWORD: LazyLock<Vec<Regex>> =
    LazyLock::new(|| PASSWORDS.iter().map(|p| compiled(&p.replace("VALUE", VALUE), true)).collect());
static LOGIN: LazyLock<Regex> = LazyLock::new(|| compiled(ADDRESS, true));
/// Line breaks, also as they are written in JSON.
static BREAKS: LazyLock<Regex> = LazyLock::new(|| compiled(r"\\+[nr]|\s", false));

fn compiled(pattern: &str, any_case: bool) -> Regex {
    // Nothing here goes beyond ASCII, and files needn't be UTF-8.
    let mut pattern = RegexBuilder::new(pattern);
    pattern.unicode(false).case_insensitive(any_case).build().expect("valid pattern")
}

/// Something that looks like a secret. Never the secret itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub kind: &'static str,
    pub at: Range<usize>,
    /// The same for the same secret elsewhere. It doesn't lead back to it.
    pub mark: String,
}

/// The keys and tokens in a text.
pub(crate) fn keys(text: &[u8]) -> Vec<Found> {
    let found = KEYS.captures_iter(text).filter_map(|found| {
        let (kind, value) =
            KINDS.iter().enumerate().find_map(|(i, (kind, _))| Some((*kind, found.get(i + 1)?)))?;
        (begins(text, value.start()) && !is_made_up(value.as_bytes())).then(|| Found {
            kind,
            at: value.range(),
            mark: mark(value.as_bytes()),
        })
    });
    found.collect()
}

/// The same, and what the words around it make a password.
pub(crate) fn keys_and_passwords(text: &[u8]) -> Vec<Found> {
    let mut all = keys(text);
    let named =
        PASSWORD.iter().flat_map(|pattern| pattern.captures_iter(text)).filter_map(|found| found.get(1));
    // One for a program on the same computer opens nothing to others.
    let is_elsewhere = |host: &[u8]| !matches!(host, b"localhost" | b"127.0.0.1" | b"0.0.0.0");
    let logins =
        LOGIN.captures_iter(text).filter(|found| found.get(2).is_some_and(|h| is_elsewhere(h.as_bytes())));
    for value in
        named.filter(|value| is_mixed(value.as_bytes())).chain(logins.filter_map(|found| found.get(1)))
    {
        let is_known = all.iter().any(|known| known.at.start < value.end() && value.start() < known.at.end);
        if !is_known && !is_made_up(value.as_bytes()) {
            all.push(Found { kind: "Password", at: value.range(), mark: mark(value.as_bytes()) });
        }
    }
    all.sort_by_key(|found| found.at.start);
    all
}

/// Whether what is at `start` isn't the end of a longer word. In transcripts, a line break is written as `\n`, and what
/// programs print in color comes behind an `m`.
fn begins(text: &[u8], start: usize) -> bool {
    let before = &text[start.saturating_sub(8)..start];
    match before {
        [.., b'\\', b'n' | b'r' | b't'] => true,
        [.., last] if !last.is_ascii_alphanumeric() && *last != b'_' => true,
        [codes @ .., b'm'] => {
            let codes = codes.rsplit(|c| *c == b'[').next().filter(|codes| codes.len() < before.len() - 1);
            codes.is_some_and(|codes| codes.iter().all(|c| c.is_ascii_digit() || *c == b';'))
        }
        [] => true,
        _ => false,
    }
}

/// Whether a text has more than one kind of characters. `optional` and `required` are no passwords.
fn is_mixed(value: &[u8]) -> bool {
    let kinds: [fn(&u8) -> bool; 3] = [u8::is_ascii_lowercase, u8::is_ascii_uppercase, u8::is_ascii_digit];
    kinds.iter().filter(|is_kind| value.iter().any(*is_kind)).count() > 1
}

/// Whether somebody typed it as an example: with words such as "fake", few different characters, or most of them in
/// the order of the alphabet.
fn is_made_up(value: &[u8]) -> bool {
    const WORDS: [&str; 8] =
        ["example", "xxxx", "fake", "dummy", "placeholder", "redacted", "your_", "your-"];
    // A word can be in a long private key by chance.
    let start = &value[..value.len().min(120)];
    let words = String::from_utf8_lossy(start).to_lowercase();
    let mut different = start.to_vec();
    different.sort_unstable();
    different.dedup();
    let in_order = start.windows(2).filter(|pair| pair[1] == pair[0].wrapping_add(1)).count();
    WORDS.iter().any(|word| words.contains(word))
        || different.len() * 3 < start.len().min(30)
        || in_order * 3 > start.len()
}

fn mark(value: &[u8]) -> String {
    let hash = Sha256::digest(BREAKS.replace_all(value, b"".as_slice()));
    hash.iter().take(8).fold(String::new(), |mut mark, byte| {
        let _ = write!(mark, "{byte:02x}");
        mark
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `length` characters without any order. No key is written out here, or this file would be in the list, too.
    pub(crate) fn noise(length: usize, letters: &str) -> String {
        let letters: Vec<char> = letters.chars().collect();
        let mut seed = 7_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            letters[(seed >> 33) as usize % letters.len()]
        };
        (0..length).map(|_| next()).collect()
    }

    pub(crate) const ANY: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

    fn kinds(text: &str) -> Vec<&'static str> {
        keys(text.as_bytes()).into_iter().map(|found| found.kind).collect()
    }

    #[test]
    fn keys_are_told_by_their_form() {
        let any = |length| noise(length, ANY);
        let hex = noise(64, "0123456789abcdef");
        for (kind, key) in [
            ("Claude login token", format!("sk-ant-oat01-{}", any(95))),
            ("Anthropic key", format!("sk-ant-api03-{}", any(95))),
            ("OpenAI key", format!("sk-proj-{}", any(120))),
            ("OpenAI key", format!("sk-{}T3BlbkFJ{}", any(20), any(20))),
            ("OpenRouter key", format!("sk-or-v1-{hex}")),
            ("Stripe key", format!("rk_live_{}", any(24))),
            ("GitHub token", format!("gho_{}", any(36))),
            ("GitHub token", format!("github_pat_{}", any(82))),
            ("GitLab token", format!("glpat-{}", any(20))),
            ("Slack token", format!("xoxb-{}", any(40))),
            ("Slack webhook", format!("hooks.slack.com/services/T{}/B{}/{}", any(9), any(9), any(24))),
            ("AWS key", format!("AKIA{}", noise(16, "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"))),
            ("Google key", format!("AIza{}", any(35))),
            ("Google client secret", format!("GOCSPX-{}", any(28))),
            ("npm token", format!("npm_{}", any(36))),
            ("PyPI token", format!("pypi-AgEIcHlwaS5vcmc{}", any(60))),
            ("Hugging Face token", format!("hf_{}", any(34))),
            ("SendGrid key", format!("SG.{}.{}", any(22), any(43))),
            ("DigitalOcean token", format!("dop_v1_{hex}")),
        ] {
            for text in [
                format!("a = \"{key}\""),
                key.clone(),
                format!(r"env\n{key}\n"),
                format!(r"\u001b[1;32m{key}"),
            ] {
                assert_eq!(kinds(&text), [kind], "{text}");
            }
            assert_eq!(kinds(&format!("x{key}")), [""; 0], "inside of a word: {key}");
        }
    }

    #[test]
    fn a_private_key_is_the_same_in_a_file_and_in_a_transcript() {
        let lines = [noise(64, ANY), noise(64, "abcXYZ789+/")];
        let key = |line_break: &str| {
            let begin = ["-----BEGIN", "PRIVATE KEY-----"].join(" ");
            format!("{begin}{line_break}{}{line_break}-----END", lines.join(line_break))
        };
        let marks: Vec<String> =
            ["\n", r"\n", r"\\n"].iter().map(|b| keys(key(b).as_bytes()).remove(0).mark).collect();
        assert!(marks.iter().all(|mark| *mark == marks[0] && mark.len() == 16), "{marks:?}");
        let locked = key("\n").replace("KEY-----\n", "KEY-----\nProc-Type: 4,ENCRYPTED\n\n");
        assert_eq!(kinds(&locked), [""; 0], "one with a password opens nothing");
    }

    #[test]
    fn examples_are_no_keys() {
        for text in [
            format!("ghp_{}", "x".repeat(36)),
            "ghp_0123456789abcdefghijklmnopqrstuvwxyz".into(),
            format!("AKIAIOSFODNN7{}", "EXAMPLE"),
            format!("sk_test_{}", noise(24, ANY)),
            format!("sk-ant-api03-your-key-{}", noise(80, ANY)),
            "sk-ant-api03-…".into(),
        ] {
            assert_eq!(kinds(&text), [""; 0], "{text}");
        }
    }

    #[test]
    fn passwords_count_only_by_the_words_around_them() {
        let found = |text: &str| -> Vec<String> {
            keys_and_passwords(text.as_bytes()).into_iter().map(|found| text[found.at].to_owned()).collect()
        };
        for text in [
            "Bash(PGPASSWORD=Hx7rrQ2 psql -h db.dev)",
            "sshpass -p Hx7rrQ2 ssh root@a.dev",
            "mysql -u root -pHx7rrQ2 shop",
            r#"curl -H \"Authorization: Bearer Hx7rrQ2\""#,
            "psql postgres://me:Hx7rrQ2@db.dev/shop",
            r#"{"api_key": "Hx7rrQ2"}"#,
        ] {
            assert_eq!(found(text), ["Hx7rrQ2"], "{text}");
            assert_eq!(kinds(text), [""; 0], "no key by its form");
        }
        for text in [
            "PGPASSWORD=$PASSWORD psql",
            "Bearer ${TOKEN}",
            r#""token": "optional""#,
            "postgres://me:Hx7rrQ2@localhost/shop",
            "Bash(mysql -p *)",
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
        let token = format!("Bearer ghp_{}", noise(36, ANY));
        let all = keys_and_passwords(token.as_bytes());
        assert_eq!((all.len(), all[0].kind), (1, "GitHub token"), "not also a password");
    }
}
