//! The lines that a patch shows, by their numbers. GitHub only takes comments on these.

use std::collections::{BTreeMap, HashMap};

/// Lines of a file by their numbers.
type Lines<'a> = BTreeMap<u32, &'a str>;

/// Each file that is changed, by its path, or the one it had when it is gone.
#[derive(Default)]
pub struct Patch<'a>(HashMap<&'a str, File<'a>>);

#[derive(Default)]
pub struct File<'a> {
    pub before: Lines<'a>,
    pub after: Lines<'a>,
}

impl<'a> Patch<'a> {
    /// Reads what `git diff` prints, with the prefixes `a/` and `b/`.
    pub fn read(patch: &'a str) -> Patch<'a> {
        let mut files = HashMap::new();
        // Each begins with this line. In a file, all lines have a sign in front.
        for part in parts(patch) {
            let (head, body) = part.find("\n@@ ").map_or((part, ""), |at| part.split_at(at + 1));
            let named = |sign: &str| head.lines().find_map(|line| path(line.strip_prefix(sign)?));
            // One without lines has no names, or none that matter.
            if let Some(path) = named("+++ ").or_else(|| named("--- ")) {
                files.insert(path, File::read(body));
            }
        }
        Patch(files)
    }

    pub fn file(&self, path: &str) -> Option<&File<'a>> {
        self.0.get(path)
    }
}

/// The part for each file.
fn parts(patch: &str) -> impl Iterator<Item = &str> {
    const START: &str = "diff --git ";
    let starts = patch.match_indices(START).map(|(at, _)| at);
    let starts = starts.filter(|at| *at == 0 || patch.as_bytes()[at - 1] == b'\n');
    let starts: Vec<usize> = starts.chain([patch.len()]).collect();
    (1..starts.len()).map(move |i| &patch[starts[i - 1]..starts[i]])
}

/// A path without its prefix. `None` when there is no file.
fn path(name: &str) -> Option<&str> {
    // Quoted when it has unusual characters, and with a tab behind it when it has spaces.
    let name = name.trim_end_matches('\t').trim_matches('"');
    name.strip_prefix("b/").or_else(|| name.strip_prefix("a/"))
}

impl<'a> File<'a> {
    fn read(body: &'a str) -> File<'a> {
        let mut file = File::default();
        let (mut old, mut new) = (0, 0);
        for line in body.lines() {
            if let Some(starts) = line.strip_prefix("@@ -") {
                (old, new) = begins(starts).unwrap_or_default();
                continue;
            }
            let (sign, text) = line.split_at_checked(1).unwrap_or((" ", ""));
            if matches!(sign, " " | "-") {
                file.before.insert(old, text);
                old += 1;
            }
            if matches!(sign, " " | "+") {
                file.after.insert(new, text);
                new += 1;
            }
        }
        file
    }
}

/// The first lines of a part, from what is behind `@@ -`, such as `10,7 +10,9 @@`.
fn begins(starts: &str) -> Option<(u32, u32)> {
    let (old, new) = starts.split_once(" +")?;
    let first = |range: &str| range.split([',', ' ']).next()?.parse().ok();
    Some((first(old)?, first(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_have_the_numbers_that_they_have_in_their_files() {
        let patch = "diff --git a/a b.rs b/a b.rs\nindex 1..2 100644\n--- a/a b.rs\t\n+++ b/a b.rs\t\n\
                     @@ -3,3 +3,4 @@ fn a() {\n same\n--- gone\n+++ new\n+diff --git a/x b/x\n last\n\
                     @@ -20 +21 @@\n-x\n+y\n\\ No newline at end of file\n\
                     diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-all\n\
                     diff --git a/old.rs b/moved.rs\nsimilarity index 100%\nrename from old.rs\nrename to moved.rs\n";
        let patch = Patch::read(patch);
        let file = patch.file("a b.rs").unwrap();
        let lines = |lines: &Lines| lines.iter().map(|(at, line)| format!("{at} {line}")).collect::<Vec<_>>();
        assert_eq!(lines(&file.before), ["3 same", "4 -- gone", "5 last", "20 x"]);
        assert_eq!(lines(&file.after), ["3 same", "4 ++ new", "5 diff --git a/x b/x", "6 last", "21 y"]);
        let gone = patch.file("gone.rs").unwrap();
        assert_eq!((lines(&gone.before), gone.after.len()), (vec!["1 all".to_owned()], 0));
        assert!(patch.file("moved.rs").is_none() && patch.file("b.rs").is_none());
    }
}
