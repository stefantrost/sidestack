//! Finds code that is in several places, whatever its indentation.

use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::file::{File, Function, Spot};
use crate::similar::{Similar, similar};
use crate::text::regex;

/// From here on, the same lines are no coincidence. The number is from the Software Improvement Group.
const LEAST: usize = 6;

/// Code that is in several places: the same lines, or functions that are almost the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// Lines of code that the first two places have in common. Imports and lines with only brackets don't count.
    pub lines: usize,
    /// How many lines the longer one of them has. More than `lines` when they are only almost the same.
    pub of: usize,
    pub places: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// By its place in the list.
    pub file: usize,
    /// Where it begins, from 1.
    pub line: usize,
    /// The function it is in as a whole, by its place in the file.
    pub function: Option<usize>,
}

/// Brackets alone and imports are the same everywhere.
pub(crate) fn is_worth(line: &str) -> bool {
    line.contains(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && !regex!(r#"^(import\b|from .* import\b|(pub )?use |package |export \{|\} from |(\w+ )?"[^"]+"$)"#)
            .is_match(line)
}

/// Returns how many lines are the same somewhere else, and the copies, those that take the most lines first.
pub fn copies<F: Borrow<File>>(files: &[F]) -> (usize, Vec<Copied>) {
    let files: Vec<&File> = files.iter().map(Borrow::borrow).collect();
    let files = &files[..];
    let kept: Vec<Vec<&Spot>> =
        files.iter().map(|file| file.code.iter().filter(|line| is_worth(&line.text)).collect()).collect();
    let mut search = Search { kept: &kept, copied: HashSet::new(), done: HashSet::new() };
    let mut same: Vec<Same> = runs(&kept).iter().filter_map(|same| search.copy(same)).collect();
    let mut similar = similar(files);
    // A copied file has more to it than each of its functions, and a changed function more than what is still the
    // same in there.
    let rows = |(file, function): &(usize, usize)| {
        let File { functions, code, .. } = files[*file];
        let Function { line, end, .. } = functions[*function];
        // Without the brackets it ends with, because runs have none either.
        let code = &code[..code.partition_point(|spot| spot.line <= end)];
        let last = code.iter().rfind(|spot| is_worth(&spot.text)).map_or(end, |spot| spot.line);
        (*file, line, last)
    };
    similar.retain(|one| {
        let is_in = |same: &Same| one.functions.iter().map(rows).all(|at| is_in_any(at, &same.places));
        !same.iter().any(|same| same.lines > one.of && is_in(same))
    });
    let functions: Vec<Vec<Rows>> =
        similar.iter().map(|one| one.functions.iter().map(rows).collect()).collect();
    same.retain(|same| !functions.iter().any(|all| same.places.iter().all(|at| is_in_any(*at, all))));

    let mut found: Vec<Copied> = same.iter().map(|same| same.named(files)).collect();
    found.extend(similar.into_iter().map(|one| changed(one, files)));
    found.sort_by_key(|copy| Reverse(copy.lines * (copy.places.len() - 1)));
    (search.copied.len(), found)
}

/// A file by its place in the list, with a first and a last line, from 1.
type Rows = (usize, usize, usize);

fn is_in_any((file, first, last): Rows, all: &[Rows]) -> bool {
    all.iter().any(|(other, from, to)| file == *other && *from <= first && last <= *to)
}

/// Lines that are the same in several places.
struct Same {
    lines: usize,
    places: Vec<Rows>,
}

impl Same {
    fn named(&self, files: &[&File]) -> Copied {
        let place = |(file, line, last): &Rows| {
            // The innermost one begins last.
            let is_around = |function: &Function| function.line <= *line && *last <= function.end;
            Place { file: *file, line: *line, function: files[*file].functions.iter().rposition(is_around) }
        };
        Copied { lines: self.lines, of: self.lines, places: self.places.iter().map(place).collect() }
    }
}

fn changed(Similar { lines, of, functions }: Similar, files: &[&File]) -> Copied {
    let place = |(file, function): (usize, usize)| {
        let line = files[file].functions[function].line;
        Place { file, line, function: Some(function) }
    };
    Copied { lines, of, places: functions.into_iter().map(place).collect() }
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
    fn copy(&mut self, same: &[At]) -> Option<Same> {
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
        let rows = |(file, at): &At| {
            let kept = &self.kept[*file];
            (*file, kept[*at].line, kept[at + lines - 1].line)
        };
        Some(Same { lines, places: places.iter().map(rows).collect() })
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
        let places = [(0, 2), (1, 1)].map(|(file, line)| Place { file, line, function: None });
        assert_eq!((lines, found), (14, vec![Copied { lines: 7, of: 7, places: places.into() }]));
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
    fn a_changed_function_and_a_copied_file_are_one_copy() {
        let function = |name: &str, lines: &str| {
            let lines: String = lines.chars().map(|line| format!("    {name}_{line}();\n")).collect();
            format!("fn {name}() {{\n{lines}}}\n")
        };
        let file = |functions: &[String]| crate::read("a.rs", &functions.concat()).unwrap().unwrap();
        let found = |files: &[File]| {
            let place = |place: Place| (place.file, place.line, place.function);
            let copied = |copy: Copied| (copy.lines, copy.of, copy.places.into_iter().map(place).collect());
            copies(files).1.into_iter().map(copied).collect::<Vec<(_, _, Vec<_>)>>()
        };
        // Two runs of the same lines, with a new one between them.
        let [x, y] = ["abcdefghijkl", "abcdefNghijkl"].map(|lines| function("f", lines));
        assert_eq!(
            found(&[file(std::slice::from_ref(&x)), file(&[y])]),
            [(13, 14, vec![(0, 1, Some(0)), (1, 1, Some(0))])]
        );
        let whole = file(&[x, function("g", "abcdefgh")]);
        assert_eq!(found(&[whole.clone(), whole]), [(22, 22, vec![(0, 1, None), (1, 1, None)])]);
        // A part of two functions that are otherwise different.
        let part = |rest: &str| {
            file(&[function("f", rest)
                .replace("}\n", "    same();\n    a();\n    b();\n    c();\n    d();\n    e();\n}\n")])
        };
        assert_eq!(
            found(&[part("12345678"), part("abcdefgh")]),
            [(6, 6, vec![(0, 10, Some(0)), (1, 10, Some(0))])]
        );
    }

    #[test]
    fn imports_and_brackets_are_left_out() {
        for line in ["});", "use a::b;", "\"fmt\"", "import x from \"y\"", "from a import b"] {
            assert!(!is_worth(line), "{line}");
        }
        assert!(is_worth("a();"));
    }
}
