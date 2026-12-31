//! Finds out how often each function was changed, by following its lines back through the commits.

use std::borrow::Borrow;
use std::collections::HashMap;

use crate::diff::{self, Diff, Mark, Row};
use crate::file::File;
use crate::syntax::Rows;
use crate::text::{has_word, last_name};

/// What to ask `git` for: what isn't committed, and the commits, newest first. A merge is one change. Behind either
/// come [`PATCH`], what git should look at, `--`, and the [`patterns`](crate::patterns).
pub const UNCOMMITTED: &[&str] = &["diff"];
pub const COMMITTED: &[&str] = &["log", "--first-parent", "-m", "--format=%x00"];
/// Patches as [`changes`] reads them, whatever the user has set.
pub const PATCH: &[&str] = &[
    "--patch",
    "--unified=0",
    "--inter-hunk-context=0",
    "--histogram",
    "--find-renames",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// How often each function of `files` was changed since it was written, in the order of [`File::functions`].
/// `uncommitted` and `committed` are what git printed. Commits that change more files than `bulk` don't count: they
/// are about something else, such as a new formatting.
pub fn changes<F: Borrow<File>>(
    files: &[F],
    uncommitted: &str,
    committed: &str,
    bulk: usize,
) -> Vec<Vec<usize>> {
    let files: Vec<&File> = files.iter().map(Borrow::borrow).collect();
    let files = &files[..];
    let known = files.iter().enumerate().map(|(i, file)| (file.path.clone(), i)).collect();
    let alive = files.iter().map(|file| {
        let functions = file.functions.iter().enumerate();
        functions.map(|(i, function)| (i, (function.line - 1, function.end - 1))).collect()
    });
    let counts = files.iter().map(|file| vec![0; file.functions.len()]).collect();
    let mut walk = Walk { files, known, alive: alive.collect(), counts };
    walk.back(&diff::parse(uncommitted), false);
    // Files can have a zero byte, too, but every line of theirs begins with a sign.
    let commits = committed.strip_prefix('\0').map(|rest| rest.split("\n\0"));
    for patch in commits.into_iter().flatten() {
        let diffs = diff::parse(patch);
        walk.back(&diffs, diffs.len() <= bulk);
    }
    walk.counts
}

/// Goes back from the files as they are now, and moves the functions along with each change.
struct Walk<'a> {
    files: &'a [&'a File],
    /// By path at the time. A file leaves with the change that added it.
    known: HashMap<String, usize>,
    /// By file, the functions that were there already, and in which lines.
    alive: Vec<Vec<(usize, Rows)>>,
    counts: Vec<Vec<usize>>,
}

impl Walk<'_> {
    fn back(&mut self, diffs: &[Diff<'_>], counts: bool) {
        let mut moved = Vec::new();
        for diff in diffs {
            let Some(file) = self.known.remove(&diff.path).filter(|_| diff.stays) else { continue };
            moved.push((diff.from.clone(), file));
            let hunks = hunks(&diff.rows);
            self.alive[file].retain_mut(|(function, rows)| {
                let name = last_name(&self.files[file].functions[*function].name);
                let Some(before) = earlier(*rows, Some(name), &hunks) else { return false };
                self.counts[file][*function] +=
                    usize::from(counts && hunks.iter().any(|hunk| hunk.touches(*rows)));
                *rows = before;
                true
            });
        }
        self.known.extend(moved);
    }
}

/// Lines that took the place of others. Both can be empty.
#[derive(Debug, Default)]
struct Hunk<'a> {
    old: usize,
    gone: Vec<&'a str>,
    at: usize,
    lines: Vec<&'a str>,
}

impl Hunk<'_> {
    fn holds(&self, line: usize) -> bool {
        (self.at..self.at + self.lines.len()).contains(&line)
    }

    fn touches(&self, (start, end): Rows) -> bool {
        if self.lines.is_empty() {
            self.at > start && self.at <= end
        } else {
            self.at <= end && self.at + self.lines.len() > start
        }
    }
}

fn hunks<'a>(rows: &[Row<'a>]) -> Vec<Hunk<'a>> {
    let mut out: Vec<Hunk<'_>> = Vec::new();
    for row in rows {
        if !out
            .last()
            .is_some_and(|h| row.before == h.old + h.gone.len() && row.after == h.at + h.lines.len())
        {
            out.push(Hunk { old: row.before, at: row.after, ..Hunk::default() });
        }
        if let Some(hunk) = out.last_mut() {
            if row.mark == Mark::Removed { hunk.gone.push(row.text) } else { hunk.lines.push(row.text) }
        }
    }
    out
}

/// Where a line was before the change, if the change did not write it.
fn moved(line: usize, all: &[Hunk<'_>]) -> usize {
    let above = || all.iter().filter(|h| h.at + h.lines.len() <= line);
    (line + above().map(|h| h.gone.len()).sum::<usize>()).saturating_sub(above().map(|h| h.lines.len()).sum())
}

/// What a function is known by in its first line.
struct Opening<'a> {
    word: Option<&'a str>,
    name: Option<&'a str>,
}

impl<'a> Opening<'a> {
    fn new(line: &'a str, name: Option<&'a str>) -> Self {
        Opening { word: line.split_whitespace().next(), name }
    }

    fn has_word(&self, line: &str) -> bool {
        line.split_whitespace().next() == self.word
    }

    fn has_name(&self, line: &str) -> bool {
        self.name.is_some_and(|name| has_word(line, name))
    }

    /// Which of the lines that are gone starts the same function.
    fn same(&self, hunk: &Hunk<'_>) -> Option<usize> {
        hunk.gone.iter().position(|line| self.has_word(line) && self.has_name(line))
    }

    /// The same for one with another name or another start, such as `pub fn`.
    fn similar(&self, hunk: &Hunk<'_>) -> Option<usize> {
        let named = hunk.gone.iter().position(|line| self.has_name(line));
        named.or_else(|| hunk.gone.iter().position(|line| self.has_word(line)))
    }
}

/// Where the lines were before the change, or nothing if it wrote them.
fn earlier((start, end): Rows, name: Option<&str>, all: &[Hunk<'_>]) -> Option<Rows> {
    let first = all.iter().position(|h| h.holds(start));
    let last = all.iter().position(|h| h.holds(end));
    let to = match last {
        Some(last) => (all[last].old + all[last].gone.len()).checked_sub(1)?,
        None => moved(end, all),
    };
    let Some(first) = first else {
        let from = moved(start, all);
        return (to >= from).then_some((from, to));
    };
    let hunk = &all[first];
    let opening = Opening::new(hunk.lines[start - hunk.at], name);
    // It can also have moved within the file.
    let source = std::iter::once(hunk).chain(all).find_map(|h| Some((h, opening.same(h)?)));
    let one_hunk = Some(first) == last;
    // A similar one only counts with the same code below.
    let similar = || opening.similar(hunk).filter(|_| !one_hunk).map(|line| (hunk, line));
    let (source, line) = source.or_else(similar)?;
    let from = source.old + line;
    let to = if one_hunk {
        let close = hunk.lines[end - hunk.at];
        let found = source.gone[line..].iter().position(|l| *l == close).map(|at| line + at);
        source.old + found.unwrap_or(source.gone.len() - 1)
    } else {
        to
    };
    (to >= from).then_some((from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where lines were, before a patch without the lines around it.
    fn before(rows: Rows, name: &str, patch: &str) -> Option<Rows> {
        let patch = format!("diff --git a/x b/x\n{patch}");
        earlier(rows, Some(name), &hunks(&diff::parse(&patch)[0].rows))
    }

    #[test]
    fn a_function_moves_along_with_the_lines_above() {
        assert_eq!(before((10, 12), "f", "@@ -0,0 +1,3 @@\n+a\n+b\n+c\n"), Some((7, 9)));
        assert_eq!(before((10, 12), "f", "@@ -1,2 +0,0 @@\n-a\n-b\n"), Some((12, 14)));
        assert_eq!(before((10, 12), "f", "@@ -30 +30 @@\n-a\n+b\n"), Some((10, 12)));
    }

    #[test]
    fn a_rewritten_function_stays_the_same_one() {
        let patch = "@@ -5,3 +5,3 @@\n-fn f() {\n-    old\n-}\n+fn f(a: u8) {\n+    new\n+}\n";
        assert_eq!(before((4, 6), "f", patch), Some((4, 6)));
    }

    #[test]
    fn a_new_function_was_not_there_before() {
        assert_eq!(before((4, 6), "g", "@@ -4,0 +5,3 @@\n+fn g() {\n+    new\n+}\n"), None);
        assert_eq!(
            before((4, 6), "g", "@@ -5,3 +5,3 @@\n-fn f() {\n-    old\n-}\n+fn g() {\n+    new\n+}\n"),
            None
        );
    }

    #[test]
    fn a_change_touches_only_its_lines() {
        let hunk = Hunk { old: 4, gone: vec!["a"], at: 4, lines: vec!["b"] };
        assert!(hunk.touches((4, 6)) && hunk.touches((2, 4)) && !hunk.touches((5, 6)));
        // Removed right in front of the function.
        let gone = Hunk { old: 4, gone: vec!["a"], at: 4, lines: vec![] };
        assert!(!gone.touches((4, 6)) && gone.touches((3, 6)));
    }

    #[test]
    fn a_function_counts_its_own_changes_through_moves_but_not_when_it_was_written() {
        let text = "fn a() {\n    1\n}\nfn b() {\n    2\n}\n";
        let files = [crate::read("src/new.rs", text).unwrap().unwrap()];
        // The first one has a zero byte in a file.
        let patch = |names: &str, rest: &str| format!("\0\n\ndiff --git {names}\n{rest}");
        let committed = [
            patch(
                "a/old.rs b/src/new.rs",
                "similarity index 90%\nrename from old.rs\nrename to src/new.rs\n@@ -5 +5 @@\n-    \0 9\n+    2\n",
            ),
            patch("a/old.rs b/old.rs", "@@ -2 +2 @@\n-    0\n+    1\n@@ -5 +5 @@\n-    8\n+    9\n"),
            // Together with too many other files.
            patch("a/old.rs b/old.rs", "@@ -2 +2 @@\n-  0\n+    0\n")
                + &"diff --git a/x b/x\nnew file mode 1\n".repeat(3),
            patch("a/old.rs b/old.rs", "@@ -3,0 +4,3 @@\n+fn b() {\n+    8\n+}\n"),
            patch("a/old.rs b/old.rs", "new file mode 100644\n@@ -0,0 +1,3 @@\n+fn a() {\n+  0\n+}\n"),
        ];
        let uncommitted = "diff --git a/src/new.rs b/src/new.rs\n@@ -2 +2 @@\n-    7\n+    1\n";
        assert_eq!(changes(&files, "", &committed.concat(), 3), [[1, 2]]);
        assert_eq!(changes(&files, uncommitted, &committed.concat(), 3), [[1, 2]], "that is no commit yet");
        assert_eq!(changes(&files, "", "", 3), [[0, 0]]);
    }
}
