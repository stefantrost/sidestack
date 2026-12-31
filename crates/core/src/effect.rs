//! What a pull request does to the insights: the code before and after it, measured the same way. Nothing is checked out
//! for that. Why it works this way is in `docs/decisions.md`, number 85.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::ptr;

use anyhow::Result;
use code_metrics::File;

use crate::architecture::{Architecture, Before, Breach, Link, Module, Modules, Shape};
use crate::blobs::{self, Blobs};
use crate::docs;
use crate::facts::Facts;
use crate::git;
use crate::github::{GitHub, Need};
use crate::insights::{self, BULK, Copied, Function, Place, Spot};
use crate::reviewing;
use crate::scope::{COGNITIVE, COMPLEXITIES, LENGTHS, class, since};
use crate::trend::{Change, Measure, Numbers};

/// Which commits are compared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commits {
    /// Of the pull request.
    pub number: u64,
    /// The branch that it is for, and a commit there. What both sides have in common is before the changes.
    pub branch: String,
    pub base: String,
    /// The last one with changes.
    pub last: String,
}

/// Pairs are always how it is before and after.
#[derive(Debug, Clone, Default)]
pub struct Effect {
    pub has_code: bool,
    pub code: [Numbers; 2],
    /// Lines of tests.
    pub tests: [usize; 2],
    /// Files with more or fewer lines of code, those with the largest difference first.
    pub files: Vec<(String, [usize; 2])>,
    /// Functions that measure something else now, or were changed once more.
    pub functions: Vec<Changed>,
    pub copies: Turnover<Copied>,
    /// Where an error is ignored, with the file.
    pub ignored: Turnover<(String, Spot)>,
    /// Both with the rules as they are after it.
    pub architecture: [Architecture; 2],
    /// These three are places in one of them, those that are gone in the first.
    pub loops: Turnover<Vec<usize>>,
    pub breaches: Turnover<Breach>,
    pub links: Turnover<Link>,
    /// Modules from which a change can go further than before, or less far, and how many it reaches. `None` for one that
    /// is new. Those with the largest difference first.
    pub reaches: Vec<(Module, [Option<usize>; 2])>,
}

/// What is there on one side only.
#[derive(Debug, Clone, PartialEq)]
pub struct Turnover<T> {
    pub new: Vec<T>,
    pub gone: Vec<T>,
}

impl<T> Default for Turnover<T> {
    fn default() -> Turnover<T> {
        Turnover { new: Vec::new(), gone: Vec::new() }
    }
}

/// A function, and how often it was changed since it was written. One that was moved or got another name is the same.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    /// `None` when it is new.
    pub before: Option<(Place, usize)>,
    /// `None` when it is gone.
    pub after: Option<(Place, usize)>,
}

/// Something that is measured of each function, with the most of each class but the last.
#[derive(Debug, Clone, Copy)]
pub struct Scale {
    pub measure: Measure,
    pub of: fn(&Function) -> usize,
    pub limits: [usize; 3],
}

pub const LENGTH: Scale = Scale { measure: Measure::Long, of: |f| f.lines, limits: LENGTHS };
pub const COMPLEXITY: Scale = Scale { measure: Measure::Complex, of: |f| f.complexity, limits: COMPLEXITIES };
pub const HARDNESS: Scale = Scale { measure: Measure::Hard, of: |f| f.cognitive, limits: COGNITIVE };

impl<T> Turnover<T> {
    pub fn is_empty(&self) -> bool {
        self.new.is_empty() && self.gone.is_empty()
    }
}

impl Changed {
    /// `None` where it isn't there.
    pub fn sizes(&self, of: fn(&Function) -> usize) -> [Option<usize>; 2] {
        [&self.before, &self.after].map(|side| side.as_ref().map(|(place, _)| of(&place.function)))
    }

    /// How hard it is to follow, times how often one had to.
    pub fn costs(&self) -> [usize; 2] {
        [&self.before, &self.after]
            .map(|side| side.as_ref().map_or(0, |(place, changes)| place.function.cognitive * changes))
    }

    fn is_hot(&self) -> bool {
        let is_hot = |(place, changes): &(Place, usize)| insights::is_hot(&place.function, *changes);
        self.before.iter().chain(&self.after).any(is_hot)
    }

    fn is_same(&self) -> bool {
        let measured = |side: &Option<(Place, usize)>| {
            side.as_ref().map(|(place, changes)| (measures(&place.function), *changes))
        };
        measured(&self.before) == measured(&self.after)
    }
}

fn measures(function: &Function) -> [usize; 3] {
    [function.lines, function.complexity, function.cognitive]
}

impl Effect {
    /// Functions that get larger or smaller and aren't small on both sides. What gets worse comes first, and the worst
    /// of that.
    pub fn changed(&self, scale: &Scale) -> Vec<&Changed> {
        let sizes = |changed: &Changed| changed.sizes(scale.of).map(Option::unwrap_or_default);
        let is_large = |size: usize| class(size, scale.limits) > 0;
        let is_shown = |changed: &&Changed| {
            let [before, after] = sizes(changed);
            before != after && (is_large(before) || is_large(after))
        };
        let mut all: Vec<&Changed> = self.functions.iter().filter(is_shown).collect();
        all.sort_by_key(|changed| {
            let [before, after] = sizes(changed);
            (after < before, Reverse((class(before.max(after), scale.limits), before.abs_diff(after))))
        });
        all
    }

    /// Functions that it changes and that are hotspots, before or after. Those that get worse most come first.
    pub fn hotspots(&self) -> Vec<&Changed> {
        let mut hot: Vec<&Changed> = self.functions.iter().filter(|changed| changed.is_hot()).collect();
        hot.sort_by_key(|changed| {
            let [before, after] = changed.costs();
            (after < before, Reverse(before.abs_diff(after)))
        });
        hot
    }

    /// Whether the code as a whole gets better, by more than by chance.
    pub fn change(&self, measure: Measure) -> Change {
        match self.code.each_ref().map(|numbers| numbers.get(measure)) {
            [Some(before), Some(after)] => measure.change(before, after),
            _ => Change::Neither,
        }
    }
}

/// Measures both sides.
pub(crate) fn read(github: &GitHub, facts: &Facts, commits: &Commits) -> Result<Effect> {
    let dir = &facts.project.path;
    get(github, facts, commits)?;
    let after = &*commits.last;
    let before = &*git::shared(dir, &commits.base, after)?;
    let trees = [git::tree(dir, before)?, git::tree(dir, after)?];
    let docs = docs::main_docs_of(dir, &trees[1])?;
    let trees = trees.map(blobs::with_tests);
    let code = Blobs::of(&trees).read(dir)?;
    let [(old, old_manifests), (new, manifests)] = trees.each_ref().map(|tree| code.of(tree));

    let now = Architecture::new(&new, &manifests, &docs);
    let then = Architecture::with(&old, &old_manifests, now.rules.clone());
    let [old_changes, changes] = changes(facts, [before, after], [&old, &new])?;
    let sides = [Side::new(old, then, old_changes), Side::new(new, now, changes)];
    Ok(compare(sides, &git::moved(dir, before, after)?))
}

/// Gets the commits from GitHub, unless they are here, as those of agents are. No branch leads to them, so git deletes them
/// again after a while.
fn get(github: &GitHub, facts: &Facts, commits: &Commits) -> Result<()> {
    let dir = &facts.project.path;
    if git::has(dir, &commits.base) && git::has(dir, &commits.last) {
        return Ok(());
    }
    let at = reviewing::repository(facts)?;
    let bot = github.bot(&at, Need::Comment)?;
    let what = [format!("refs/pull/{}/head", commits.number), format!("refs/heads/{}", commits.branch)];
    git::fetch(dir, &bot.address(), &bot.login(), &what.each_ref().map(String::as_str))
}

/// How often each function was changed. The pull request counts as one change, as it does once it is merged.
fn changes(
    facts: &Facts,
    [before, after]: [&str; 2],
    [old, new]: [&[&File]; 2],
) -> Result<[Vec<Vec<usize>>; 2]> {
    let dir = &facts.project.path;
    let past = since(facts)?.map(|since| git::past(dir, since, before)).transpose()?.unwrap_or_default();
    // As git prints a commit.
    let now = format!("\0\n{}{past}", git::patch(dir, &[before, after])?);
    Ok([code_metrics::changes(old, "", &past, BULK), code_metrics::changes(new, "", &now, BULK)])
}

/// A file, and how often each of its functions was changed.
type Own<'a> = (&'a File, &'a [usize]);

/// The code before or after.
struct Side<'a> {
    files: Vec<&'a File>,
    /// How often each function was changed, by file and in its order.
    changes: Vec<Vec<usize>>,
    architecture: Architecture,
    numbers: Numbers,
    copies: Vec<Copied>,
}

impl<'a> Side<'a> {
    fn new(files: Vec<&'a File>, architecture: Architecture, changes: Vec<Vec<usize>>) -> Side<'a> {
        let (copied, copies) = insights::copies(&files);
        let shape = Shape::new(&architecture.modules);
        let numbers = Numbers { shape, ..Numbers::new(files.iter().copied(), copied) };
        Side { files, changes, architecture, numbers, copies }
    }

    /// The files that aren't the same on the other side.
    fn own(&self, other: &Side) -> Vec<Own<'_>> {
        // What is the same was only read once.
        let theirs: HashSet<*const File> = other.files.iter().map(|file| ptr::from_ref(*file)).collect();
        let all = self.files.iter().zip(&self.changes).map(|(file, changes)| (*file, &**changes));
        all.filter(|(file, _)| !theirs.contains(&ptr::from_ref(*file))).collect()
    }
}

/// `moved` has the new path of each file that was moved. What is gone is named by those, as the changes name it.
fn compare([mut before, after]: [Side; 2], moved: &HashMap<String, String>) -> Effect {
    let now = |path: &str| moved.get(path).map_or(path, String::as_str).to_owned();
    before.copies.iter_mut().flat_map(|copy| &mut copy.places).for_each(|at| at.path = now(&at.path));
    let (old, new) = (before.own(&after), after.own(&before));
    let [then, today] = [&before, &after].map(|side| &side.architecture);
    let [was, is] = [then, today].map(Before::of);
    Effect {
        has_code: !(before.files.is_empty() && after.files.is_empty()),
        tests: [&before, &after].map(|side| side.files.iter().map(|file| file.tests).sum()),
        files: sizes(&old, &new, now),
        functions: pair(functions(&old, now), functions(&new, str::to_owned)),
        ignored: turnover(ignored(&before, now), ignored(&after, str::to_owned), |(path, spot)| {
            (path.clone(), spot.text.clone())
        }),
        loops: Turnover { new: today.new_loops(&was), gone: then.new_loops(&is) },
        breaches: Turnover { new: today.new_breaches(&was), gone: then.new_breaches(&is) },
        links: links(&then.modules, &today.modules, now),
        reaches: reaches(then, today, now),
        copies: copies(before.copies, after.copies),
        code: [before.numbers, after.numbers],
        architecture: [before.architecture, after.architecture],
    }
}

fn functions(files: &[Own], now: impl Fn(&str) -> String) -> Vec<(Place, usize)> {
    let mut all = Vec::new();
    for (file, changes) in files {
        let place = |function: &Function| Place { path: now(&file.path), function: function.clone() };
        all.extend(file.functions.iter().map(place).zip(changes.iter().copied()));
    }
    all
}

/// See [`Effect::ignored`].
fn ignored(side: &Side, now: impl Fn(&str) -> String) -> Vec<(String, Spot)> {
    let all = insights::ignored(&side.files).unwrap_or_default();
    all.into_iter().map(|(path, spot)| (now(&path), spot)).collect()
}

/// See [`Effect::files`].
fn sizes(old: &[Own], new: &[Own], now: impl Fn(&str) -> String) -> Vec<(String, [usize; 2])> {
    let mut files: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    old.iter().for_each(|(file, _)| files.entry(now(&file.path)).or_default()[0] = file.lines);
    new.iter().for_each(|(file, _)| files.entry(file.path.clone()).or_default()[1] = file.lines);
    let mut files: Vec<_> = files.into_iter().filter(|(_, [before, after])| before != after).collect();
    files.sort_by_key(|(_, [before, after])| Reverse(before.abs_diff(*after)));
    files
}

/// Finds out which function is which on the other side. Returns those that aren't as they were.
fn pair(mut old: Vec<(Place, usize)>, mut new: Vec<(Place, usize)>) -> Vec<Changed> {
    let is_here = |one: &Place, other: &Place| (&one.path, name(one)) == (&other.path, name(other));
    let is_as_long = |one: &Place, other: &Place| measures(&one.function) == measures(&other.function);
    // Some languages allow several with the same name in a file. The others were moved, or got another name.
    let is_same = |way: usize, one: &Place, other: &Place| match way {
        0 => is_here(one, other) && is_as_long(one, other),
        1 => is_here(one, other),
        2 => name(one) == name(other),
        _ => is_as_long(one, other),
    };
    let mut all = Vec::new();
    for way in 0..4 {
        for after in std::mem::take(&mut new) {
            match old.iter().position(|before| is_same(way, &before.0, &after.0)) {
                Some(at) => all.push(Changed { before: Some(old.remove(at)), after: Some(after) }),
                None => new.push(after),
            }
        }
    }
    all.retain(|changed| !changed.is_same());
    all.extend(new.into_iter().map(|after| Changed { before: None, after: Some(after) }));
    all.extend(old.into_iter().map(|before| Changed { before: Some(before), after: None }));
    all
}

fn name(place: &Place) -> &str {
    &place.function.name
}

/// Those on one side only, by what `key` says they are. Several can be the same.
fn turnover<T, K: Eq + Hash>(old: Vec<T>, new: Vec<T>, key: impl Fn(&T) -> K) -> Turnover<T> {
    let mut left: HashMap<K, usize> = HashMap::new();
    old.iter().for_each(|one| *left.entry(key(one)).or_default() += 1);
    let mut take = |one: &T| match left.get_mut(&key(one)) {
        Some(count) if *count > 0 => {
            *count -= 1;
            true
        }
        _ => false,
    };
    let new = new.into_iter().filter(|one| !take(one)).collect();
    Turnover { new, gone: old.into_iter().filter(|one| take(one)).collect() }
}

fn copies(old: Vec<Copied>, new: Vec<Copied>) -> Turnover<Copied> {
    let places = |copy: &Copied| {
        let mut places: Vec<_> =
            copy.places.iter().map(|at| (at.path.clone(), at.function.clone())).collect();
        places.sort();
        places
    };
    let mut copies = turnover(old, new, places);
    // One that has got another place, or lost one of several, is still there.
    let is_part = |one: &Copied, all: &[Copied]| {
        let one = places(one);
        all.iter().any(|other| {
            let other = places(other);
            one.iter().all(|place| other.contains(place))
        })
    };
    copies.gone.retain(|copy| !is_part(copy, &copies.new));
    copies.new.retain(|copy| !is_part(copy, &copies.gone));
    copies
}

fn links(old: &Modules, new: &Modules, now: impl Fn(&str) -> String) -> Turnover<Link> {
    let named = |modules: &Modules, path: &dyn Fn(&str) -> String| {
        let ends = |link: &Link| [link.from, link.to].map(|at| path(&modules.all[at].path));
        let links = modules.links.iter();
        links.map(|link| (ends(link), Link { file: path(&link.file), ..link.clone() })).collect::<Vec<_>>()
    };
    let links = turnover(named(old, &now), named(new, &str::to_owned), |(ends, _)| ends.clone());
    let plain = |links: Vec<(_, Link)>| links.into_iter().map(|(_, link)| link).collect();
    Turnover { new: plain(links.new), gone: plain(links.gone) }
}

/// See [`Effect::reaches`].
fn reaches(
    old: &Architecture,
    new: &Architecture,
    now: impl Fn(&str) -> String,
) -> Vec<(Module, [Option<usize>; 2])> {
    let before: HashMap<String, usize> =
        old.furthest().into_iter().map(|module| (now(&module.path), module.reach)).collect();
    let all = new.furthest().into_iter().map(|module| (module, before.get(&module.path).copied()));
    // One that only reaches itself says nothing.
    let is_other = |(module, before): &(&Module, Option<usize>)| before.unwrap_or(1) != module.reach;
    let mut all: Vec<_> = all.filter(is_other).collect();
    all.sort_by_key(|(module, before)| Reverse(module.reach.abs_diff(before.unwrap_or(1))));
    all.into_iter().map(|(module, before)| (module.clone(), [before, Some(module.reach)])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(path: &str, name: &str, sizes: [usize; 3]) -> (Place, usize) {
        let [lines, complexity, cognitive] = sizes;
        let function = Function { name: name.into(), lines, complexity, cognitive, ..Function::default() };
        (Place { path: path.into(), function }, 0)
    }

    #[test]
    fn a_function_is_the_same_after_it_was_moved_or_got_another_name() {
        let old = vec![
            function("a.rs", "stays", [40, 9, 9]),
            function("a.rs", "grows", [10, 2, 2]),
            function("a.rs", "moves", [20, 3, 3]),
            function("a.rs", "old_name", [33, 5, 7]),
            function("a.rs", "goes", [50, 1, 1]),
            // Two of the same name, such as a getter and a setter.
            function("b.ts", "size", [5, 1, 0]),
            function("b.ts", "size", [8, 2, 1]),
        ];
        let new = vec![
            function("a.rs", "stays", [40, 9, 9]),
            function("a.rs", "grows", [31, 2, 2]),
            function("c.rs", "moves", [21, 3, 3]),
            function("a.rs", "new_name", [33, 5, 7]),
            function("a.rs", "comes", [60, 1, 1]),
            function("b.ts", "size", [8, 2, 1]),
            function("b.ts", "size", [6, 1, 0]),
        ];
        let name = |side: &Option<(Place, usize)>| {
            side.as_ref().map(|(place, _)| format!("{} {}", place.function.name, place.function.lines))
        };
        let pairs: Vec<_> = pair(old, new).iter().map(|one| [&one.before, &one.after].map(name)).collect();
        let named = |before: &str, after: &str| [before, after].map(|one| Some(one.to_owned()));
        let expected = [
            named("grows 10", "grows 31"),
            named("size 5", "size 6"),
            named("moves 20", "moves 21"),
            [None, Some("comes 60".into())],
            [Some("goes 50".into()), None],
        ];
        assert_eq!(pairs, expected);
    }

    #[test]
    fn only_what_differs_in_number_comes_or_goes() {
        let found = turnover(vec!["a", "b", "b", "c"], vec!["b", "a", "d", "a"], |one| *one);
        assert_eq!(found, Turnover { new: vec!["d", "a"], gone: vec!["b", "c"] });
    }

    #[test]
    fn a_copy_with_one_place_more_is_not_a_new_one() {
        let copied = |functions: &[&str]| {
            let place = |name: &&str| insights::CopyPlace {
                path: "a.rs".into(),
                line: 1,
                function: Some((*name).into()),
            };
            Copied { lines: 9, of: 9, places: functions.iter().map(place).collect() }
        };
        let (two, three) = (copied(&["a", "b"]), copied(&["a", "b", "c"]));
        let more = copies(vec![two.clone()], vec![three.clone()]);
        assert_eq!((more.new.len(), more.gone.len()), (1, 0));
        let fewer = copies(vec![three], vec![two.clone()]);
        assert_eq!((fewer.new.len(), fewer.gone.len()), (0, 1));
        assert!(copies(vec![two.clone()], vec![two]).is_empty());
    }

    #[test]
    fn functions_that_get_worse_come_first() {
        let change = |name: &str, before: usize, after: usize| Changed {
            before: Some(function("a.rs", name, [before, 1, 0])),
            after: Some(function("a.rs", name, [after, 1, 0])),
        };
        let functions = vec![
            change("small", 3, 9),
            change("shorter", 90, 20),
            change("longer", 16, 28),
            change("too long", 29, 31),
            change("same", 40, 40),
        ];
        let effect = Effect { functions, ..Effect::default() };
        let names =
            effect.changed(&LENGTH).into_iter().map(|one| &*one.after.as_ref().unwrap().0.function.name);
        assert_eq!(names.collect::<Vec<_>>(), ["too long", "longer", "shorter"]);
    }
}
