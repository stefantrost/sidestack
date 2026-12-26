//! Finds the same lines of code in several places, whatever their indentation.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::file::{File, Spot};
use crate::text::regex;

/// From here on, the same lines are no coincidence. The number is from the Software Improvement Group.
const LEAST: usize = 6;

/// Lines that are the same in several places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// Lines of code in one of them. Imports and lines with only brackets don't count.
    pub lines: usize,
    /// The file, by its place in the list, and the line where it begins, from 1.
    pub places: Vec<(usize, usize)>,
}

/// Brackets alone and imports are the same everywhere.
fn is_worth(line: &str) -> bool {
    line.contains(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && !regex!(r#"^(import\b|from .* import\b|(pub )?use |package |export \{|\} from |(\w+ )?"[^"]+"$)"#)
            .is_match(line)
}

/// Returns how many lines are somewhere else as well, and the copies, those that take the most lines first.
pub fn copies(files: &[File]) -> (usize, Vec<Copied>) {
    let kept: Vec<Vec<&Spot>> =
        files.iter().map(|file| file.code.iter().filter(|line| is_worth(&line.text)).collect()).collect();
    let mut search = Search { kept: &kept, copied: HashSet::new(), done: HashSet::new() };
    let mut found: Vec<Copied> = runs(&kept).iter().filter_map(|same| search.copy(same)).collect();
    found.sort_by_key(|copy| Reverse(copy.lines * (copy.places.len() - 1)));
    (search.copied.len(), found)
}

/// A file by its place in the list, and a line by its place in what is kept of the file.
type At = (usize, usize);

/// Where each run of [`LEAST`] lines is, if that is more than one place. In the order of the first ones.
fn runs(kept: &[Vec<&Spot>]) -> Vec<Vec<At>> {
    let mut runs: Vec<Vec<At>> = Vec::new();
    let mut known: HashMap<Vec<&str>, usize> = HashMap::new();
    for (file, lines) in kept.iter().enumerate() {
        for (at, run) in lines.windows(LEAST).enumerate() {
            let number = *known.entry(run.iter().map(|line| &*line.text).collect()).or_insert(runs.len());
            if number == runs.len() {
                runs.push(Vec::new());
            }
            runs[number].push((file, at));
        }
    }
    runs.retain(|places| places.len() > 1);
    runs
}

struct Search<'a> {
    kept: &'a [Vec<&'a Spot>],
    /// Lines that are in a copy.
    copied: HashSet<At>,
    /// Places that a copy found before includes.
    done: HashSet<At>,
}

impl Search<'_> {
    /// The copy that begins with this run, as long as it goes on in all places.
    fn copy(&mut self, same: &[At]) -> Option<Copied> {
        // Lines that repeat right after each other are one place.
        let repeats = |i: usize| i > 0 && same[i - 1].0 == same[i].0 && same[i].1 - same[i - 1].1 < LEAST;
        let places: Vec<At> = (0..same.len()).filter(|i| !repeats(*i)).map(|i| same[i]).collect();
        if places.len() < 2 {
            return None;
        }
        self.copied.extend(same.iter().flat_map(|(file, at)| (0..LEAST).map(move |i| (*file, at + i))));
        if places.iter().all(|place| self.done.contains(place)) {
            return None;
        }
        let line = |(file, at): At, further: usize| self.kept[file].get(at + further).map(|line| &*line.text);
        let goes_on = |lines: &usize| {
            let first = line(places[0], *lines);
            first.is_some() && places.iter().all(|place| line(*place, *lines) == first)
        };
        let lines = LEAST + (LEAST..).take_while(goes_on).count();
        let runs = |(file, at): At| (0..=lines - LEAST).map(move |i| (file, at + i));
        self.done.extend(places.iter().flat_map(|place| runs(*place)));
        let places = places.iter().map(|(file, at)| (*file, self.kept[*file][*at].line)).collect();
        Some(Copied { lines, places })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with a line of code for each word.
    fn file(words: &str) -> File {
        let code = words.split(' ').enumerate().map(|(i, text)| Spot { line: i + 1, text: text.into() });
        File { code: code.collect(), ..File::default() }
    }

    #[test]
    fn a_copy_is_as_long_as_it_goes_on() {
        let (lines, found) = copies(&[file("x a b c d e f g y"), file("a b c d e f g")]);
        assert_eq!((lines, found), (14, vec![Copied { lines: 7, places: vec![(0, 2), (1, 1)] }]));
    }

    #[test]
    fn what_takes_the_most_lines_comes_first() {
        let (_, found) = copies(&[
            file("a b c d e f 1 h i j k l m n"),
            file("a b c d e f 2 h i j k l m n"),
            file("a b c d e f 3"),
        ]);
        let found: Vec<_> = found.iter().map(|copy| (copy.lines, copy.places.len())).collect();
        assert_eq!(found, [(6, 3), (7, 2)]);
    }

    #[test]
    fn lines_that_repeat_and_short_runs_are_no_copies() {
        assert_eq!(copies(&[file("a a a a a a a a a")]), (0, vec![]));
        assert_eq!(copies(&[file("a b c d e"), file("a b c d e")]), (0, vec![]));
    }

    #[test]
    fn imports_and_brackets_are_left_out() {
        for line in ["});", "use a::b;", "\"fmt\"", "import x from \"y\"", "from a import b"] {
            assert!(!is_worth(line), "{line}");
        }
        assert!(is_worth("a();"));
    }
}
