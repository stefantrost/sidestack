//! Reads the patches that git prints.

use crate::text::regex;

/// What happened to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Added,
    Removed,
    Same,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row<'a> {
    pub(crate) mark: Mark,
    /// Place in the old and in the new file, from 0.
    pub(crate) before: usize,
    pub(crate) after: usize,
    pub(crate) text: &'a str,
}

/// What a commit did to a file.
#[derive(Debug)]
pub(crate) struct Diff<'a> {
    pub(crate) path: String,
    /// Its path before, which is another one when it was moved.
    pub(crate) from: String,
    /// Whether it was there before and after.
    pub(crate) stays: bool,
    pub(crate) rows: Vec<Row<'a>>,
}

pub(crate) fn parse(patch: &str) -> Vec<Diff<'_>> {
    let mut reader = Reader::default();
    patch.split('\n').for_each(|line| reader.read(line));
    reader.leave();
    reader.files
}

#[derive(Default)]
struct Reader<'a> {
    files: Vec<Diff<'a>>,
    /// Whether only the name of the last file was there so far. One that was written again with the same content
    /// has nothing more.
    is_bare: bool,
    /// Where the next line is in the old and in the new file. `None` above the first part: only inside of one,
    /// `--- x` is a line `-- x` that was removed.
    at: Option<(usize, usize)>,
}

impl<'a> Reader<'a> {
    /// Forgets the last file when nothing happened to it.
    fn leave(&mut self) {
        if std::mem::take(&mut self.is_bare) {
            self.files.pop();
        }
    }

    fn read(&mut self, line: &'a str) {
        if let Some(names) = line.strip_prefix("diff --git ") {
            self.leave();
            // `a/PATH b/PATH`. Read when both are the same: a move says so below.
            let path = unquote(names.get(names.len().div_ceil(2)..).unwrap_or_default());
            let path = path.get(2..).unwrap_or_default().to_owned();
            self.files.push(Diff { from: path.clone(), path, stays: true, rows: Vec::new() });
            (self.is_bare, self.at) = (true, None);
            return;
        }
        self.is_bare &= line.is_empty();
        if line.starts_with("@@ ")
            && let Some(head) = regex!(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@").captures(line)
        {
            let place = |start: usize, count: usize| place(&head[start], head.get(count).map(|n| n.as_str()));
            self.at = Some((place(1, 2), place(3, 4)));
        } else if self.at.is_some() {
            self.row(line);
        } else {
            self.about(line);
        }
    }

    fn row(&mut self, line: &'a str) {
        let mark = match line.as_bytes().first() {
            Some(b'+') => Mark::Added,
            Some(b'-') => Mark::Removed,
            Some(b' ') => Mark::Same,
            _ => return,
        };
        let (Some((before, after)), Some(file)) = (&mut self.at, self.files.last_mut()) else { return };
        let text = &line[1..];
        let text = text.strip_suffix('\r').unwrap_or(text);
        file.rows.push(Row { mark, before: *before, after: *after, text });
        *before += usize::from(mark != Mark::Added);
        *after += usize::from(mark != Mark::Removed);
    }

    /// Reads what is above the first part of a file.
    fn about(&mut self, line: &str) {
        let Some(file) = self.files.last_mut() else { return };
        if line.starts_with("new file") || line.starts_with("deleted file") {
            file.stays = false;
        } else if let Some(from) = line.strip_prefix("rename from ") {
            file.from = unquote(from);
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.path = unquote(to);
        }
    }
}

/// First line of one side of `@@ -1,2 +3 @@`, from 0.
fn place(start: &str, count: Option<&str>) -> usize {
    let start: usize = start.parse().unwrap_or(0);
    // An empty side has the line before it.
    if count == Some("0") { start } else { start.saturating_sub(1) }
}

/// Git puts names with quotes, backslashes or control characters in quotes.
fn unquote(name: &str) -> String {
    let Some(inside) = name.strip_prefix('"').and_then(|name| name.strip_suffix('"')) else {
        return name.to_owned();
    };
    let (mut out, mut bytes) = (Vec::new(), inside.bytes());
    while let Some(byte) = bytes.next() {
        out.push(if byte == b'\\' { escaped(&mut bytes) } else { byte });
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the characters behind a backslash stand for.
fn escaped(bytes: &mut impl Iterator<Item = u8>) -> u8 {
    const LETTERS: [(u8, u8); 7] =
        [(b't', b'\t'), (b'n', b'\n'), (b'r', b'\r'), (b'a', 7), (b'b', 8), (b'f', 12), (b'v', 11)];
    let Some(first) = bytes.next() else { return b'\\' };
    if (b'0'..=b'3').contains(&first) {
        // Three digits of a byte.
        return bytes.take(2).fold(first - b'0', |byte, digit| (byte << 3) | (digit & 7));
    }
    LETTERS.iter().find(|(letter, _)| *letter == first).map_or(first, |(_, byte)| *byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_has_rows_and_moves() {
        let patch = "diff --git a/a.go b/a.go\n--- a/a.go\n+++ b/a.go\n@@ -2,2 +2 @@ func\n--- x\n-b\r\n+c\n\\ No newline at end of file\n\
                     diff --git a/old b/new\nsimilarity index 100%\nrename from old\nrename to new\n\
                     diff --git a/x b/x\nnew file mode 100644\nBinary files /dev/null and b/x differ\n";
        let files = parse(patch);
        let rows: Vec<_> = files[0].rows.iter().map(|r| (r.mark, r.before, r.after, r.text)).collect();
        assert_eq!(
            rows,
            [(Mark::Removed, 1, 1, "-- x"), (Mark::Removed, 2, 1, "b"), (Mark::Added, 3, 1, "c")]
        );
        assert_eq!((&*files[1].from, &*files[1].path, files[1].stays), ("old", "new", true));
        assert!(!files[2].stays && files[2].rows.is_empty());
    }

    #[test]
    fn files_that_were_only_touched_are_left_out() {
        let patch = "diff --git a/x b/x\ndiff --git a/run b/run\nold mode 100644\nnew mode 100755\ndiff --git a/y b/y\n";
        assert_eq!(parse(patch).iter().map(|file| &*file.path).collect::<Vec<_>>(), ["run"]);
    }

    #[test]
    fn names_can_be_in_quotes() {
        assert_eq!(unquote(r#""a\tb\303\274\"""#), "a\tbü\"");
        assert_eq!(parse("diff --git \"a/x\\ty\" \"b/x\\ty\"\nnew file mode 100644\n")[0].path, "x\ty");
    }
}
