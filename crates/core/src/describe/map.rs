//! What the pictures of a project's code come to, in a sentence.

use super::insights::lines;
use super::{count, list};
use crate::map::{Map, Module, Part, Picture, Scope};

/// How many names tell what is in a part that doesn't say so itself.
const NAMES: usize = 3;

/// Why there is no picture.
pub const NOTHING: &str = "The map shows which part of the code uses which. That is known in Rust, Go, Python, TypeScript, \
                           JavaScript, Svelte and Vue, and there is no code here in any of them.";

/// What there is to see.
pub fn picture(map: &Map, scope: &Scope, picture: &Picture) -> String {
    if let Some(module) = map.module(scope) {
        let files = match module.files.len() {
            1 => String::new(),
            n => format!(" in {n} files"),
        };
        let own = picture.parts.iter().position(|part| part.scope == *scope);
        let modules = |part: usize| picture.parts[part].modules.len();
        let users = picture.arrows.iter().filter(|arrow| Some(arrow.to) == own);
        let users = users.map(|arrow| modules(arrow.from)).sum();
        let used = picture.arrows.iter().filter(|arrow| Some(arrow.from) == own);
        let used = used.map(|arrow| modules(arrow.to)).sum();
        let others = |n: usize| if n == 0 { "nothing".into() } else { count(n, "other") };
        let verb = if users > 1 { "use" } else { "uses" };
        let users = capital(&others(users));
        let own = lines(module.lines());
        return format!("{own} of code{files}. {users} {verb} it, and it uses {}.", others(used));
    }
    let kinds = [("package", 0), ("folder", 1), ("module", 2)].map(|(name, kind)| {
        let is_one = |part: &&Part| match part.scope {
            Scope::All | Scope::Package(_) => kind == 0,
            Scope::Folder(_) => kind == 1,
            Scope::Module(_) | Scope::File(_) => kind == 2,
        };
        (picture.parts.iter().filter(is_one).count(), name)
    });
    let kinds = kinds.into_iter().filter(|(n, _)| *n > 0).map(|(n, name)| count(n, name));
    let all = picture.parts.iter().map(|part| part.lines).sum();
    format!("{} with {} of code.", list(&kinds.collect::<Vec<_>>()), lines(all))
}

/// What the number behind a part around the picture counts.
pub fn things(things: usize) -> String {
    format!("{} taken from one to the other", count(things, "different thing"))
}

/// What the boxes in a frame have in common.
pub fn frame(boxes: usize, is_loop: bool) -> String {
    let what = if is_loop { "need each other" } else { "have the same links" };
    format!("These {boxes} {what}")
}

/// Links that a picture doesn't show.
pub fn hidden(implied: usize, too_many: bool) -> Option<String> {
    match (too_many, implied) {
        (true, _) => {
            Some("There are too many links to draw all of them. Point at a box to see its own.".into())
        }
        (_, 0) => None,
        (_, 1) => Some("1 link is left out, because a longer way over other boxes leads there, too.".into()),
        (_, n) => {
            Some(format!("{n} links are left out, because a longer way over other boxes leads there, too."))
        }
    }
}

/// Code that is in no picture. A few lines of a language aren't worth the words.
pub fn unknown(map: &Map) -> Option<String> {
    let known: usize = map.modules.iter().map(Module::lines).sum();
    let much = map.unknown.iter().filter(|(_, code)| code * 10 >= known);
    let names: Vec<String> = much.map(|(language, code)| format!("{} of {language}", lines(*code))).collect();
    let why = "because files there don't say what they use from each other";
    (!names.is_empty()).then(|| format!("Not in here: {}, {why}.", list(&names)))
}

/// What a part is for. When it doesn't say so, what is in there tells the most.
pub fn part(map: &Map, part: &Part) -> String {
    if !part.about.is_empty() {
        return part.about.clone();
    }
    if !matches!(part.scope, Scope::Module(_)) {
        return named("module", part.modules.iter().map(|at| &*map.modules[*at].name));
    }
    let functions = part.modules.iter().flat_map(|at| &map.modules[*at].functions);
    let mut functions: Vec<_> = functions.map(|(place, _)| &place.function).collect();
    functions.sort_by_key(|function| std::cmp::Reverse(function.lines));
    named("function", functions.iter().map(|function| &*function.name))
}

/// The hotspots of a part, for its box.
pub fn hotspots(map: &Map, part: &Part) -> String {
    let mut hot: Vec<_> = part.modules.iter().flat_map(|at| map.modules[*at].hotspots()).collect();
    hot.sort_by_key(|(place, changes)| std::cmp::Reverse(place.function.cognitive * changes));
    match hot.is_empty() {
        true => "No hotspots".into(),
        false => named("hotspot", hot.iter().map(|(place, _)| &*place.function.name)),
    }
}

/// Where work piles up in a picture.
pub fn heat(map: &Map, picture: &Picture) -> String {
    let with = |shade: usize| {
        let parts = picture.parts.iter().filter(move |part| map.shade(part) == shade);
        parts.map(|part| &*part.name).collect::<Vec<_>>()
    };
    let found = (1..=3).rev().map(with).find(|names| !names.is_empty());
    match found {
        Some(names) => {
            format!("Work on code that is hard to follow piles up in {}.", named("", names.into_iter()))
        }
        None => {
            "There are no hotspots here: nothing that is hard to follow was changed again and again.".into()
        }
    }
}

/// The first few names, and how many more there are of `what`.
pub(super) fn named<'a>(what: &str, all: impl ExactSizeIterator<Item = &'a str>) -> String {
    let more = all.len().saturating_sub(NAMES);
    let mut names: Vec<String> = all.take(NAMES).map(str::to_owned).collect();
    if more > 0 {
        names.push(if what.is_empty() {
            format!("{more} more")
        } else {
            count(more, &format!("more {what}"))
        });
    }
    list(&names)
}

pub(super) fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::{Function, Place};

    fn module(name: &str, lines: usize, functions: &[(&str, usize)]) -> Module {
        let function = |(name, lines): &(&str, usize)| {
            let function = Function { name: (*name).into(), lines: *lines, ..Function::default() };
            (Place { path: "a.ts".into(), function }, 0)
        };
        Module {
            name: name.into(),
            path: format!("{name}.ts"),
            files: vec![(format!("{name}.ts"), lines)],
            functions: functions.iter().map(function).collect(),
            ..Module::default()
        }
    }

    #[test]
    fn a_picture_says_what_is_in_it() {
        let functions = [("a", 1), ("b", 9), ("c", 3), ("d", 2), ("e", 0)];
        let modules = vec![module("x", 1200, &functions), module("y", 1, &[("run", 1)]), module("z", 0, &[])];
        let mut map = Map::default();
        (map.modules, map.unknown) = (modules, vec![("Swift", 700), ("Shell", 9)]);
        let all = map.picture(&Scope::All);
        assert_eq!(picture(&map, &Scope::All, &all), "3 modules with 1,201 lines of code.");
        let parts: Vec<String> = all.parts.iter().map(|one| part(&map, one)).collect();
        assert_eq!(parts, ["b, c, d and 2 more functions", "run", ""]);
        let scope = Scope::Module("y.ts".into());
        let one = map.picture(&scope);
        let expected = "1 line of code. Nothing uses it, and it uses nothing.";
        assert_eq!(picture(&map, &scope, &one), expected);
        let expected =
            "Not in here: 700 lines of Swift, because files there don't say what they use from each other.";
        assert_eq!((unknown(&map).as_deref(), unknown(&Map::default())), (Some(expected), None));
        assert!(heat(&map, &all).starts_with("There are no hotspots here"));
        assert_eq!((hidden(0, false), hidden(0, true).is_some()), (None, true));
        assert!(hidden(1, false).is_some_and(|said| said.starts_with("1 link is left out")));
    }
}
