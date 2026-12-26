//! Finds functions that are almost the same, such as a copy that was changed later in only one of its places.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use crate::copies::is_worth;
use crate::file::File;

/// Fewer lines in common are no coincidence worth a look.
const LEAST: usize = 8;
/// Lines that are in more functions than this are how one writes in that language, such as `return nil, err`.
const COMMON: usize = 10;
/// How many of the lines in common have to be others than those.
const OWN: usize = 5;

/// Functions of which any has most lines in common with another one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Similar {
    /// Lines that the first two have in common, in the same order. Those are the two with the most.
    pub(crate) lines: usize,
    /// How many lines the longer one of them has. Brackets alone and imports don't count for either.
    pub(crate) of: usize,
    /// The file, by its place in the list, and the function, by its place in the file.
    pub(crate) functions: Vec<(usize, usize)>,
}

/// The code of a function.
struct Body {
    /// See [`Similar::functions`].
    at: (usize, usize),
    /// Its first and last line in the file.
    rows: (usize, usize),
    /// Each line by a number that stands for its text.
    lines: Vec<usize>,
}

/// Those with the most lines in common first.
pub(crate) fn similar(files: &[&File]) -> Vec<Similar> {
    let (bodies, users) = bodies(files);
    let mut pairs = Vec::new();
    for (one, body) in bodies.iter().enumerate() {
        // How many lines of their own the functions behind it share with it.
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for users in distinct(&body.lines).map(|line| &users[line]).filter(|users| users.len() <= COMMON) {
            for other in users.iter().filter(|other| **other > one) {
                *shared.entry(*other).or_default() += 1;
            }
        }
        let others = shared.into_iter().filter(|(_, own)| *own >= OWN);
        let others =
            others.map(|(other, _)| (other, &bodies[other])).filter(|(_, other)| !body.overlaps(other));
        pairs.extend(others.filter_map(|(other, code)| {
            let (lines, of) = (in_common(&body.lines, &code.lines), body.lines.len().max(code.lines.len()));
            (lines >= LEAST && lines * 2 >= of).then_some((lines, of, one, other))
        }));
    }
    pairs.sort_by_key(|(lines, of, one, other)| (Reverse(*lines), *of, *one, *other));
    group(&pairs, &bodies)
}

/// All functions that are long enough, and for each line, by its number, the functions it is in.
fn bodies(files: &[&File]) -> (Vec<Body>, Vec<Vec<usize>>) {
    let mut known: HashMap<&str, usize> = HashMap::new();
    let (mut bodies, mut users) = (Vec::new(), Vec::new());
    for (i, file) in files.iter().enumerate() {
        for (j, function) in file.functions.iter().enumerate() {
            let from = file.code.partition_point(|spot| spot.line < function.line);
            let code = file.code[from..].iter().take_while(|spot| spot.line <= function.end);
            let code: Vec<&str> = code.map(|spot| &*spot.text).filter(|line| is_worth(line)).collect();
            if code.len() < LEAST {
                continue;
            }
            let number = |line| {
                let next = known.len();
                *known.entry(line).or_insert(next)
            };
            let lines: Vec<usize> = code.into_iter().map(number).collect();
            users.resize(known.len(), Vec::new());
            distinct(&lines).for_each(|line| users[line].push(bodies.len()));
            bodies.push(Body { at: (i, j), rows: (function.line, function.end), lines });
        }
    }
    (bodies, users)
}

impl Body {
    /// Whether one is inside of the other.
    fn overlaps(&self, other: &Body) -> bool {
        self.at.0 == other.at.0 && self.rows.0 <= other.rows.1 && other.rows.0 <= self.rows.1
    }
}

fn distinct(lines: &[usize]) -> impl Iterator<Item = usize> {
    lines.iter().copied().collect::<BTreeSet<usize>>().into_iter()
}

/// How many lines both have in the same order.
fn in_common(one: &[usize], other: &[usize]) -> usize {
    // The most in common of what was read of `one` with each beginning of `other`.
    let mut most = vec![0; other.len() + 1];
    for line in one {
        let mut before = 0;
        for (i, other) in other.iter().enumerate() {
            let now = if line == other { before + 1 } else { most[i + 1].max(most[i]) };
            before = std::mem::replace(&mut most[i + 1], now);
        }
    }
    most[other.len()]
}

/// Puts together what is similar to the same function. `pairs` begin with the ones that have the most in common.
fn group(pairs: &[(usize, usize, usize, usize)], bodies: &[Body]) -> Vec<Similar> {
    let mut groups: Vec<Similar> = Vec::new();
    let mut known: HashMap<usize, usize> = HashMap::new();
    for (lines, of, one, other) in pairs {
        let (group, new) = match (known.get(one), known.get(other)) {
            (None, None) => {
                groups.push(Similar { lines: *lines, of: *of, functions: Vec::new() });
                (groups.len() - 1, vec![*one, *other])
            }
            (Some(group), None) => (*group, vec![*other]),
            (None, Some(group)) => (*group, vec![*one]),
            (Some(_), Some(_)) => continue,
        };
        groups[group].functions.extend(new.iter().map(|body| bodies[*body].at));
        known.extend(new.into_iter().map(|body| (body, group)));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with a function for each of these, a line of code for each word.
    fn file(functions: &[&str]) -> File {
        let text: String = functions
            .iter()
            .map(|words| format!("fn f() {{\n{}\n}}\n", words.replace(' ', "();\n") + "();"))
            .collect();
        crate::read("a.rs", &text).unwrap().unwrap()
    }

    type Found = (usize, usize, Vec<(usize, usize)>);

    fn found(files: &[File]) -> Vec<Found> {
        similar(&files.iter().collect::<Vec<_>>())
            .into_iter()
            .map(|same| (same.lines, same.of, same.functions))
            .collect()
    }

    #[test]
    fn a_copy_that_was_changed_is_still_one() {
        // One line more, one less and one that is different. `fn f() {` is a line, too.
        let files = [file(&["x y", "a b c d e f g h i"]), file(&["a b new c d E f g h"])];
        assert_eq!(found(&files), [(8, 10, vec![(0, 1), (1, 0)])]);
        // The same lines in another order are other code.
        assert_eq!(found(&[file(&["a b c d e f g h i"]), file(&["i h g f e d c b a"])]), []);
        // Half of the longer one is needed.
        let long =
            "a b c d e f g h ".to_owned() + &(0..9).map(|i| format!("x{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(found(&[file(&["a b c d e f g h"]), file(&[&long])]), [(9, 18, vec![(0, 0), (1, 0)])]);
        assert_eq!(found(&[file(&["a b c d e f g h"]), file(&[&(long + " y")])]), []);
    }

    #[test]
    fn what_is_similar_to_the_same_function_is_together() {
        let files = file(&["a b c d e f g h", "k l m n o p q r", "a b c d e f g h i", "a b c d e f g h i j"]);
        assert_eq!(found(&[files]), [(10, 11, vec![(0, 2), (0, 3), (0, 0)])]);
    }

    #[test]
    fn what_is_written_everywhere_and_inner_functions_do_not_count() {
        let same = ["a b c d e f g h"; COMMON + 1];
        assert_eq!(found(&[file(&same[..COMMON])])[0].2.len(), COMMON);
        assert_eq!(found(&[file(&same)]), []);
        let inner = "fn a() {\n  fn b() {\n    a();\n    b();\n    c();\n    d();\n    e();\n    f();\n    g();\n    h();\n  }\n}\n";
        assert_eq!(found(&[crate::read("a.rs", inner).unwrap().unwrap()]), []);
    }
}
