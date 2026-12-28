//! Which of two versions is newer: semantic ones, as Rust, npm and Go have them, and those of Python.

/// Fields in the order in which they count.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version {
    /// Without zeros at the end: `1.0` is `1`.
    release: Vec<u64>,
    stage: Stage,
    /// What tells several of the same stage apart.
    rest: Vec<Part>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// Such as `-beta.1` or `rc1`.
    Before,
    Released,
    /// `.post1`, only in Python.
    After,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Text(String),
}

impl Version {
    pub(crate) fn new(text: &str) -> Version {
        let text = text.trim().trim_start_matches(['v', '=']);
        // What is behind a plus says how it was built.
        let text = text.split('+').next().unwrap_or_default().to_lowercase();
        let end = release_end(&text);
        let mut release: Vec<u64> = text[..end].split('.').map(|part| part.parse().unwrap_or(0)).collect();
        while release.last() == Some(&0) {
            release.pop();
        }
        let rest = &text[end..];
        let name = rest.trim_start_matches(['.', '-', '_']);
        let stage = match rest {
            "" => Stage::Released,
            _ if name.starts_with("post") => Stage::After,
            _ => Stage::Before,
        };
        let rest = match rest.strip_prefix('-') {
            Some(rest) => rest.split('.').map(Part::new).collect(),
            None => python_parts(name),
        };
        Version { release, stage, rest }
    }
}

impl Part {
    fn new(text: &str) -> Part {
        text.parse().map_or_else(|_| Part::Text(text.into()), Part::Number)
    }
}

/// Where the numbers with dots between them end.
fn release_end(text: &str) -> usize {
    let bytes = text.as_bytes();
    let is_digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    (0..bytes.len())
        .find(|at| !is_digit(*at) && !(bytes[*at] == b'.' && is_digit(at + 1)))
        .unwrap_or(bytes.len())
}

/// `rc1` as a word and a number. What is still in development comes before all others.
fn python_parts(text: &str) -> Vec<Part> {
    let text = text.strip_prefix("dev").map_or_else(|| text.to_owned(), |number| format!("0{number:0>9}"));
    let is_other = |a: char, b: char| a.is_ascii_digit() != b.is_ascii_digit();
    let mut parts = vec![String::new()];
    let mut before = None;
    for letter in text.chars().filter(|c| c.is_ascii_alphanumeric()) {
        if before.is_some_and(|before| is_other(before, letter)) {
            parts.push(String::new());
        }
        parts.last_mut().expect("never empty").push(letter);
        before = Some(letter);
    }
    parts.iter().filter(|part| !part.is_empty()).map(|part| Part::new(part)).collect()
}

#[cfg(test)]
mod tests {
    use super::Version;

    #[test]
    fn versions_are_in_the_order_they_came_out() {
        for (what, order) in [
            (
                "semantic",
                "1.0.0-alpha 1.0.0-alpha.1 1.0.0-alpha.beta 1.0.0-beta.2 1.0.0-beta.11 1.0.0-rc.1 1.0.0",
            ),
            ("numbers", "0.9 1.2.9 1.2.10 1.10.0 2 10.0.0"),
            ("Go", "0.0.0-20200101000000-abc 0.0.0-20210101000000-abc 1.26.4 1.26.12 1.27.0-rc.1 1.27.0"),
            ("Python", "1.0.dev1 1.0.dev2 1.0.dev10 1.0a1 1.0b1 1.0rc1 1.0rc2 1.0 1.0.post1 1.0.1"),
        ] {
            let all: Vec<&str> = order.split(' ').collect();
            for pair in all.windows(2) {
                assert!(
                    Version::new(pair[0]) < Version::new(pair[1]),
                    "{what}: {} is older than {}",
                    pair[0],
                    pair[1]
                );
            }
        }
        for (one, same) in
            [("1.0", "1.0.0"), ("v1.2.3", "1.2.3"), ("1.2.3+build.5", "1.2.3"), ("1.0-RC.1", "1.0.0-rc.1")]
        {
            assert_eq!(Version::new(one), Version::new(same));
        }
    }
}
