//! What the code of a project and its history say about where work is hard. Why it is measured this way is
//! in `docs/decisions.md`, number 49.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::ErrorKind;
use std::sync::LazyLock;
use std::{fs, io, thread};

use anyhow::{Context, Result, anyhow};
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use regex::Regex;

use crate::architecture::{Architecture, Before, Breach, Modules, Shape};
use crate::facts::Facts;
use crate::git::{self, Commit, Fate, Touched};
use crate::parallel;
use crate::scope::{CHANGES, COGNITIVE, COMPLEXITIES, LARGE, LENGTHS, is_code, is_manifest, since};
use crate::trend::{self, Earlier, Measure, Numbers, Trend};

use code_metrics::Manifest;
pub use code_metrics::{File, Function, Spot};

/// The most lines and the highest complexities that pass the [`gate`]. Above them, a function gets yellow.
pub const MAX_LINES: usize = LENGTHS[1];
pub const MAX_COMPLEXITY: usize = COMPLEXITIES[1];
pub const MAX_COGNITIVE: usize = COGNITIVE[1];
/// A commit that changes more files is about something else, such as a new formatting.
pub const BULK: usize = 30;
/// How often two files or modules have to change together, compared to how often they change.
const COUPLED: f32 = 0.3;
/// How many functions and files are worth a list.
pub const MOST: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct Insights {
    /// How many files have code or tests.
    pub files: usize,
    pub tests: usize,
    pub now: Numbers,
    pub earlier: Earlier,
    /// The one with the most code first.
    pub languages: Vec<Language>,
    /// The [`MOST`] largest files with their lines of code, the largest first.
    pub largest: Vec<(String, usize)>,
    /// The [`MOST`] longest and most complex functions, and those hardest to follow, the worst first.
    pub longest: Vec<Place>,
    pub most_complex: Vec<Place>,
    pub hardest: Vec<Place>,
    /// Those that take the most lines first.
    pub copies: Vec<Copied>,
    /// Where an error is ignored, with the file. `None` when that isn't known for any of the languages.
    pub ignored: Option<Vec<(String, Spot)>>,
    pub architecture: Architecture,
    /// `None` without commits.
    pub history: Option<History>,
}

impl Insights {
    /// `None` when there is too little to compare with.
    pub fn trend(&self, measure: Measure) -> Option<Trend> {
        self.earlier.trend(&self.now, measure)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub lines: usize,
    /// Whether its functions are known. If not, its comments count as code.
    pub is_parsed: bool,
}

/// A function and its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: String,
    pub function: Function,
}

/// Code that is in several places: the same lines, or functions that are almost the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// Lines that the first two places have in common.
    pub lines: usize,
    /// How many lines the longer one of them has.
    pub of: usize,
    pub places: Vec<CopyPlace>,
}

impl Copied {
    /// Whether it is only almost the same.
    pub fn differs(&self) -> bool {
        self.of > self.lines
    }
}

/// One of the places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyPlace {
    pub path: String,
    pub line: usize,
    /// The function it is in as a whole.
    pub function: Option<String>,
}

/// What the commits of the last year say about the files that are there now, without tests.
#[derive(Debug, Clone)]
pub struct History {
    pub from: Timestamp,
    pub to: Timestamp,
    /// Those that change code and aren't [`BULK`].
    pub commits: usize,
    /// The [`MOST`] worst functions that are hard to follow and were changed again and again, with how often that
    /// was since they were written.
    pub hotspots: Vec<(Place, usize)>,
    /// Files that change often, those rewritten most for their size first.
    pub rewritten: Vec<Rewritten>,
    /// Commits that fix a bug, by what their subject says.
    pub fixes: usize,
    /// Files with more than one of those, newest first. Those with the most first.
    pub fixed: Vec<(String, Vec<Commit>)>,
    /// Files that often change together, the closest first.
    pub coupled: Vec<Coupled>,
    /// Modules that often change together, those with the most commits first. `None` when each of them is only a
    /// file, because then `coupled` says the same.
    pub pairs: Option<Vec<Pair>>,
    pub step: Step,
    /// All of the time from the first to the last commit, oldest first.
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rewritten {
    pub path: String,
    pub changes: usize,
    /// Lines that something else took the place of. What a file only grew or shrank by doesn't count.
    pub replaced: usize,
    /// All lines of the file now. Among those replaced are comments, too.
    pub length: usize,
}

impl Rewritten {
    /// How many times its size was replaced.
    pub fn share(&self) -> f32 {
        self.replaced as f32 / self.length.max(1) as f32
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Coupled {
    pub paths: [String; 2],
    /// Commits that changed both.
    pub together: usize,
    /// Those compared to how often each of them changes on average.
    pub share: f32,
}

impl Coupled {
    /// Whether they are in different folders, where one doesn't expect it.
    pub fn is_apart(&self) -> bool {
        let folder = |path: &String| path.rsplit_once('/').map(|(folder, _)| folder.to_owned());
        folder(&self.paths[0]) != folder(&self.paths[1])
    }
}

/// Two modules that often change together.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    /// By their places in [`Modules::all`].
    pub modules: [usize; 2],
    /// Commits that changed both.
    pub together: usize,
    /// See [`Coupled::share`].
    pub share: f32,
    /// Whether one of them uses the other. If not, nothing in the code says that they belong together.
    pub is_linked: bool,
}

/// One file, also when it is in none of the lists.
#[derive(Debug, Clone)]
pub struct Single {
    pub file: File,
    /// How often each of its functions was changed since it was written.
    pub changes: Vec<usize>,
    /// Those with a place in this file.
    pub copies: Vec<Copied>,
    pub modules: Modules,
    /// The one that the file belongs to, by its place in [`Modules::all`].
    pub module: Option<usize>,
    /// `None` for tests, and when no commit of the last year changed it.
    pub past: Option<Past>,
}

/// What the commits of the last year did to a file.
#[derive(Debug, Clone)]
pub struct Past {
    /// How often it changed, also when that is less than [`CHANGES`].
    pub churn: Rewritten,
    /// Newest first.
    pub fixes: Vec<Commit>,
    /// Its pairs, the closest first.
    pub coupled: Vec<Coupled>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Day,
    Week,
    Month,
}

/// The work of a day, week or month.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub from: Date,
    pub commits: usize,
    /// Files it changed.
    pub files: usize,
    /// How many files it would be if all of them had the same share of the changed lines. That is two to
    /// the power of the change entropy.
    pub spread: f32,
}

/// Reads all code of the project, so it takes a moment. For `known` see [`trend::read`].
pub fn read(facts: &Facts, known: Option<&Earlier>, zone: &TimeZone) -> Result<Insights> {
    let (sources, earlier) = thread::scope(|scope| {
        let earlier = scope.spawn(|| trend::read(facts, known));
        (sources(facts), earlier.join().map_err(|_| anyhow!("reading earlier versions crashed")))
    });
    let Sources { code: Code { files, manifests }, changes, by_function } = sources?;
    let mut insights = measure(&files);
    insights.architecture = Architecture::new(&files, &manifests, &facts.docs);
    let modules = &insights.architecture.modules;
    insights.now.shape = Shape::new(modules);
    insights.earlier = earlier??;
    insights.history = history(&files, changes, &by_function, modules, zone);
    Ok(insights)
}

/// Reads all code too, because other files may change together with this one. `None` when there is no code
/// at `path`, which is relative to the project.
pub fn read_file(facts: &Facts, path: &str) -> Result<Option<Single>> {
    let Sources { code: Code { files, manifests }, changes, by_function } = sources(facts)?;
    let Some(mut single) = single(&files, path, changes, &by_function) else { return Ok(None) };
    single.modules = code_metrics::links(&files, &manifests).modules();
    let at = files.iter().position(|file| file.path == path);
    single.module = at.and_then(|at| single.modules.of_files[at]);
    Ok(Some(single))
}

/// Whether the functions of a project are small enough, and its architecture is no worse than at the last commit.
pub struct Gate {
    /// How many functions there are.
    pub functions: usize,
    /// Those above [`MAX_LINES`], [`MAX_COMPLEXITY`] or [`MAX_COGNITIVE`], the furthest first.
    pub over: Vec<Place>,
    pub architecture: Architecture,
    /// Loops with modules that weren't in one at the last commit, by their places. Empty when there are no more in
    /// loops than then.
    pub loops: Vec<Vec<usize>>,
    /// Where a rule is broken, and new places that pass a boundary.
    pub breaches: Vec<Breach>,
}

impl Gate {
    pub fn is_passed(&self) -> bool {
        self.over.is_empty() && self.loops.is_empty() && self.breaches.is_empty()
    }
}

/// Measures the code as it is now. Of the history, only the last commit counts.
pub fn gate(facts: &Facts) -> Result<Gate> {
    let Code { files, manifests } = code(facts)?;
    let architecture = Architecture::new(&files, &manifests, &facts.docs);
    // Without changes, it can't be worse than at the last commit.
    let is_same = facts.git.as_ref().is_some_and(|git| git.changed.is_empty() && !git.commits.is_empty());
    let before = match is_same {
        true => Before::new(&files.iter().collect::<Vec<_>>(), &manifests.iter().collect::<Vec<_>>()),
        false => trend::at_last_commit(facts, Before::new)?.unwrap_or_default(),
    };
    let (loops, breaches) = (architecture.new_loops(&before), architecture.new_breaches(&before));
    let functions = files.iter().map(|file| file.functions.len()).sum();
    Ok(Gate { functions, over: over(&files), architecture, loops, breaches })
}

/// See [`Gate::over`].
fn over(files: &[File]) -> Vec<Place> {
    // Above 1 for one that is over a limit.
    let share = |f: &Function| {
        let shares = [(f.lines, MAX_LINES), (f.complexity, MAX_COMPLEXITY), (f.cognitive, MAX_COGNITIVE)];
        shares.into_iter().map(|(value, limit)| value as f32 / limit as f32).fold(0.0, f32::max)
    };
    let all = files.iter().flat_map(|file| file.functions.iter().map(move |f| (file, f, share(f))));
    let mut over: Vec<_> = all.filter(|(.., share)| *share > 1.0).collect();
    over.sort_by(|(.., a), (.., b)| b.total_cmp(a));
    over.into_iter().map(|(file, function, _)| place(file, function)).collect()
}

/// The code of the project as it is now.
pub(crate) struct Code {
    pub(crate) files: Vec<File>,
    pub(crate) manifests: Vec<Manifest>,
}

/// What the insights come from.
pub(crate) struct Sources {
    pub(crate) code: Code,
    /// What each commit of the last year changed, newest first.
    pub(crate) changes: Vec<(Commit, Vec<Touched>)>,
    /// How often each function was changed in that time, by file and in its order.
    pub(crate) by_function: Vec<Vec<usize>>,
}

/// Reads the code and the history at the same time.
pub(crate) fn sources(facts: &Facts) -> Result<Sources> {
    let Some(since) = since(facts)? else {
        let code = code(facts)?;
        let by_function = code_metrics::changes(&code.files, "", "", BULK);
        return Ok(Sources { code, changes: Vec::new(), by_function });
    };
    let dir = &facts.project.path;
    thread::scope(|scope| {
        let changes = scope.spawn(|| git::changes(dir, since));
        let patches = scope.spawn(|| git::patches(dir, since));
        let code = code(facts)?;
        let crashed = |_| anyhow!("reading the history crashed");
        let (uncommitted, committed) = patches.join().map_err(crashed)??;
        let by_function = code_metrics::changes(&code.files, &uncommitted, &committed, BULK);
        Ok(Sources { code, changes: changes.join().map_err(crashed)??, by_function })
    })
}

/// The files with code, in the order git lists them, and those that name packages.
fn code(facts: &Facts) -> Result<Code> {
    let paths = facts.files()?;
    // One with control characters can't be opened from here: see `docs::file`.
    let names = paths.iter().filter_map(|path| path.to_str()).filter(|name| !name.contains(char::is_control));
    let own: Vec<&str> = names.clone().filter(|name| is_code(name)).collect();
    let files = parallel::map(&own, |name| {
        Ok(read_text(facts, name)?.map(|text| code_metrics::read(name, &text)).transpose()?.flatten())
    })?;
    let manifests = names
        .filter(|name| is_manifest(name))
        .map(|name| Ok(read_text(facts, name)?.map(|text| Manifest { path: name.into(), text })));
    let manifests: Vec<Option<Manifest>> = manifests.collect::<Result<_>>()?;
    Ok(Code {
        files: files.into_iter().flatten().collect(),
        manifests: manifests.into_iter().flatten().collect(),
    })
}

/// `None` when there is nothing to measure.
fn read_text(facts: &Facts, name: &str) -> Result<Option<String>> {
    match text(&facts.project.path.join(name)) {
        Ok(text) => Ok(text),
        // It was deleted just now, or it isn't text.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => Ok(None),
        Err(e) => Err(e).with_context(|| format!("can't read {name}")),
    }
}

/// `None` for a file that is too large.
fn text(file: &std::path::Path) -> io::Result<Option<String>> {
    if fs::metadata(file)?.len() > LARGE { Ok(None) } else { fs::read_to_string(file).map(Some) }
}

fn measure(files: &[File]) -> Insights {
    let (copied, copies) = copies(files);
    let sizes = files.iter().filter(|file| file.lines > 0).map(|file| (file, file.lines));
    let places = |size: fn(&Function) -> usize| {
        let all = files.iter().flat_map(|file| file.functions.iter().map(move |f| ((file, f), size(f))));
        most(all.filter(|(_, size)| *size > 0))
            .into_iter()
            .map(|((file, function), _)| place(file, function))
            .collect()
    };
    Insights {
        files: files.len(),
        tests: files.iter().map(|file| file.tests).sum(),
        now: Numbers::new(files, copied),
        languages: languages(files),
        largest: most(sizes).into_iter().map(|(file, lines)| (file.path.clone(), lines)).collect(),
        longest: places(|function| function.lines),
        most_complex: places(|function| function.complexity),
        hardest: places(|function| function.cognitive),
        copies,
        ignored: ignored(files),
        ..Insights::default()
    }
}

/// See [`Insights::languages`].
fn languages(files: &[File]) -> Vec<Language> {
    let mut languages: BTreeMap<&str, Language> = BTreeMap::new();
    for file in files {
        let File { language: name, is_parsed, .. } = *file;
        languages.entry(name).or_insert(Language { name, lines: 0, is_parsed }).lines += file.lines;
    }
    let mut languages: Vec<Language> =
        languages.into_values().filter(|language| language.lines > 0).collect();
    languages.sort_by_key(|language| Reverse(language.lines));
    languages
}

/// See [`Insights::ignored`].
fn ignored(files: &[File]) -> Option<Vec<(String, Spot)>> {
    let mut ignored: Option<Vec<_>> = None;
    for (file, spots) in files.iter().filter_map(|file| Some((file, file.ignored.as_ref()?))) {
        let spots = spots.iter().map(|spot| (file.path.clone(), spot.clone()));
        ignored.get_or_insert_default().extend(spots);
    }
    ignored
}

fn copies(files: &[File]) -> (usize, Vec<Copied>) {
    let (copied, copies) = code_metrics::copies(files);
    let named = |copy: code_metrics::Copied| {
        let places = copy.places.into_iter().map(|place| {
            let File { path, functions, .. } = &files[place.file];
            let function = place.function.map(|function| functions[function].name.clone());
            CopyPlace { path: path.clone(), line: place.line, function }
        });
        Copied { lines: copy.lines, of: copy.of, places: places.collect() }
    };
    (copied, copies.into_iter().map(named).collect())
}

pub(crate) fn place(file: &File, function: &Function) -> Place {
    Place { path: file.path.clone(), function: function.clone() }
}

/// The [`MOST`] largest, by what comes with them.
fn most<T>(all: impl Iterator<Item = (T, usize)>) -> Vec<(T, usize)> {
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|(_, size)| Reverse(*size));
    all.truncate(MOST);
    all
}

/// A commit, and the files it changed by their number, with the lines added and removed.
pub(crate) struct Work {
    pub(crate) commit: Commit,
    pub(crate) files: Vec<(usize, u32, u32)>,
    /// See [`BULK`].
    is_bulk: bool,
}

/// `None` when no commit changed code. `by_function` is what [`function_changes`] returns.
fn history(
    files: &[File],
    changes: Vec<(Commit, Vec<Touched>)>,
    by_function: &[Vec<usize>],
    modules: &Modules,
    zone: &TimeZone,
) -> Option<History> {
    let (names, mut work) = follow(changes);
    work.retain(|work| !work.is_bulk);
    let newest = work.iter().map(|work| work.commit.authored).max()?;
    let oldest = work.iter().map(|work| work.commit.authored).min()?;

    let day = |time: Timestamp| time.to_zoned_datetime(zone.clone()).date();
    let step = Step::fitting(day(oldest), day(newest));
    let tally = Tally::new(files, &names, &work);
    Some(History {
        from: oldest,
        to: newest,
        commits: work.len(),
        hotspots: hotspots(files, by_function),
        rewritten: tally.rewritten(),
        fixes: work.iter().filter(|work| is_fix(&work.commit.subject)).count(),
        coupled: tally.coupled(),
        pairs: pairs(&work, modules, &tally.modules(files, modules)),
        fixed: tally.fixed(),
        step,
        spans: spans(&work, step, day),
    })
}

/// Whether a function is hard to follow and was changed again and again.
pub(crate) fn is_hot(function: &Function, changes: usize) -> bool {
    function.cognitive > COGNITIVE[0] && changes > 1
}

/// See [`History::hotspots`].
fn hotspots(files: &[File], by_function: &[Vec<usize>]) -> Vec<(Place, usize)> {
    let all = files.iter().zip(by_function);
    let all = all.flat_map(|(file, changes)| file.functions.iter().zip(changes).map(move |of| (file, of)));
    let hot = all.filter(|(_, (function, changes))| is_hot(function, **changes));
    let worst = most(
        hot.map(|(file, (function, changes))| ((file, function, *changes), function.cognitive * changes)),
    );
    worst.into_iter().map(|((file, function, changes), _)| (place(file, function), changes)).collect()
}

fn single(
    files: &[File],
    path: &str,
    changes: Vec<(Commit, Vec<Touched>)>,
    by_function: &[Vec<usize>],
) -> Option<Single> {
    let at = files.iter().position(|file| file.path == path)?;
    let file = &files[at];
    let (names, mut work) = follow(changes);
    work.retain(|work| !work.is_bulk);
    let mut tally = Tally::new(files, &names, &work);
    let number = tally.there.iter().position(|there| there.is_some_and(|there| there.path == path));
    let past = number.map(|number| {
        let mut coupled = tally.coupled();
        coupled.retain(|pair| pair.paths.iter().any(|one| one == path));
        let fixes = std::mem::take(&mut tally.fixes[number]);
        Past { churn: tally.churn(number, file), fixes, coupled }
    });
    let mut copies = copies(files).1;
    copies.retain(|copy| copy.places.iter().any(|place| place.path == path));
    let (modules, module) = (Modules::default(), None);
    Some(Single { file: file.clone(), changes: by_function[at].clone(), copies, modules, module, past })
}

/// See [`History::pairs`]. `of_files` has the module of each file, by its number.
fn pairs(work: &[Work], modules: &Modules, of_files: &[Option<usize>]) -> Option<Vec<Pair>> {
    let mut changes = vec![0; modules.all.len()];
    let mut together: BTreeMap<[usize; 2], usize> = BTreeMap::new();
    for Work { files, .. } in work {
        let changed: BTreeSet<usize> = files.iter().filter_map(|(file, ..)| of_files[*file]).collect();
        for (i, one) in changed.iter().enumerate() {
            changes[*one] += 1;
            changed.iter().skip(i + 1).for_each(|other| *together.entry([*one, *other]).or_default() += 1);
        }
    }
    let pairs = together.into_iter().filter(|(_, together)| *together >= CHANGES);
    let pairs = pairs.map(|([one, other], together)| {
        let share = 2.0 * together as f32 / (changes[one] + changes[other]) as f32;
        let links = |from, to| modules.links.iter().any(|link| (link.from, link.to) == (from, to));
        Pair { modules: [one, other], together, share, is_linked: links(one, other) || links(other, one) }
    });
    let mut pairs: Vec<Pair> = pairs.filter(|pair| pair.share >= COUPLED).collect();
    pairs.sort_by(|a, b| b.together.cmp(&a.together).then(b.share.total_cmp(&a.share)));
    let is_large = |at: &usize| modules.all[*at].files > 1;
    let says_more = match pairs.is_empty() {
        true => (0..modules.all.len()).any(|at| is_large(&at)),
        false => pairs.iter().any(|pair| pair.modules.iter().any(is_large)),
    };
    says_more.then_some(pairs)
}

/// What the commits did to each file, by its number.
struct Tally<'a> {
    /// `None` for a file that is gone or has no code: there is nothing to do about it.
    there: Vec<Option<&'a File>>,
    changes: Vec<usize>,
    /// See [`Rewritten::replaced`].
    replaced: Vec<usize>,
    /// Newest first.
    fixes: Vec<Vec<Commit>>,
    /// How many commits changed both files.
    together: HashMap<(usize, usize), usize>,
}

impl<'a> Tally<'a> {
    fn new(files: &'a [File], names: &[String], work: &[Work]) -> Tally<'a> {
        let mut there: HashMap<&str, &File> =
            files.iter().filter(|file| file.lines > 0).map(|file| (&*file.path, file)).collect();
        let mut tally = Tally {
            // The newest comes first. Others with its name are gone.
            there: names.iter().map(|name| there.remove(&**name)).collect(),
            changes: vec![0; names.len()],
            replaced: vec![0; names.len()],
            fixes: vec![Vec::new(); names.len()],
            together: HashMap::new(),
        };
        for Work { commit, files, .. } in work {
            let is_fix = is_fix(&commit.subject);
            for (i, &(file, added, removed)) in files.iter().enumerate() {
                tally.changes[file] += 1;
                tally.replaced[file] += added.min(removed) as usize;
                if is_fix {
                    tally.fixes[file].push(commit.clone());
                }
                for &(other, ..) in &files[i + 1..] {
                    *tally.together.entry((file.min(other), file.max(other))).or_default() += 1;
                }
            }
        }
        tally
    }

    /// The module that each file belongs to now.
    fn modules(&self, files: &[File], modules: &Modules) -> Vec<Option<usize>> {
        let known: HashMap<&str, Option<usize>> =
            files.iter().zip(&modules.of_files).map(|(file, module)| (&*file.path, *module)).collect();
        self.there.iter().map(|there| known.get(&*(*there)?.path).copied().flatten()).collect()
    }

    /// The files that change often.
    fn often(&self) -> impl Iterator<Item = (usize, &'a File)> {
        let there = self.there.iter().enumerate().filter_map(|(i, file)| Some((i, (*file)?)));
        there.filter(|(i, _)| self.changes[*i] >= CHANGES)
    }

    fn churn(&self, number: usize, file: &File) -> Rewritten {
        Rewritten {
            path: file.path.clone(),
            changes: self.changes[number],
            replaced: self.replaced[number],
            length: file.length,
        }
    }

    /// See [`History::rewritten`].
    fn rewritten(&self) -> Vec<Rewritten> {
        let all = self.often().map(|(i, file)| self.churn(i, file));
        let mut rewritten: Vec<Rewritten> = all.filter(|file| file.replaced > 0).collect();
        rewritten.sort_by(|a, b| b.share().total_cmp(&a.share()));
        rewritten
    }

    /// See [`History::coupled`].
    fn coupled(&self) -> Vec<Coupled> {
        let pairs = self.together.iter().filter(|(_, together)| **together >= CHANGES);
        let pairs = pairs.filter_map(|(&(a, b), &together)| {
            let mut paths = [self.there[a]?.path.clone(), self.there[b]?.path.clone()];
            paths.sort();
            let share = 2.0 * together as f32 / (self.changes[a] + self.changes[b]) as f32;
            Some(Coupled { paths, together, share })
        });
        let mut coupled: Vec<Coupled> = pairs.filter(|pair| pair.share >= COUPLED).collect();
        coupled.sort_by(|a, b| {
            let closest = b.share.total_cmp(&a.share).then(b.together.cmp(&a.together));
            closest.then_with(|| a.paths.cmp(&b.paths))
        });
        coupled
    }

    /// See [`History::fixed`].
    fn fixed(self) -> Vec<(String, Vec<Commit>)> {
        let files = self.there.into_iter().zip(self.fixes);
        let files = files.filter_map(|(file, fixes)| Some((file?.path.clone(), fixes)));
        let mut fixed: Vec<(String, Vec<Commit>)> = files.filter(|(_, fixes)| fixes.len() > 1).collect();
        fixed.sort_by_key(|(_, fixes)| Reverse((fixes.len(), fixes[0].authored)));
        fixed
    }
}

/// Gives each file with code a number that it keeps when it is moved, and the name it had last. Those that
/// changed last come first. Leaves out tests, and commits about something else.
pub(crate) fn follow(changes: Vec<(Commit, Vec<Touched>)>) -> (Vec<String>, Vec<Work>) {
    let mut known = Known::default();
    let mut work = Vec::new();
    for (commit, mut touched) in changes {
        touched.retain(|file| is_code(&file.path));
        let is_bulk = touched.len() > BULK;
        let files = known.changed(touched);
        if !files.is_empty() {
            work.push(Work { commit, files, is_bulk });
        }
    }
    (known.names, work)
}

/// The files met so far, on the way back from the newest commit.
#[derive(Default)]
struct Known {
    /// By number: the name each had last.
    names: Vec<String>,
    /// By the name each has at this point of the history.
    numbers: HashMap<String, usize>,
    /// The content that files were made with.
    made: HashMap<String, String>,
}

impl Known {
    /// Goes back over a commit. Returns the files it changed, without tests: see [`Work::files`].
    fn changed(&mut self, touched: Vec<Touched>) -> Vec<(usize, u32, u32)> {
        let mut files = Vec::new();
        let mut moved = Vec::new();
        for Touched { path, from, added, removed, fate } in touched {
            let number = self.number(&path, fate);
            if !code_metrics::is_test(&path) {
                files.push((number, added, removed));
            }
            moved.extend(from.map(|from| (path, from, number)));
        }
        // The newest commit comes first, so the older ones know them by the name before.
        for (path, ..) in &moved {
            self.numbers.remove(path);
        }
        self.numbers.extend(moved.into_iter().map(|(_, from, number)| (from, number)));
        files
    }

    /// The number of a file, a new one if it wasn't met before. `fate` is what the commit did to it.
    fn number(&mut self, path: &str, fate: Option<Fate>) -> usize {
        match fate {
            Some(Fate::Made(content)) => _ = self.made.insert(path.into(), content),
            // What was made there later is another file, unless this one was brought back.
            Some(Fate::Deleted(content)) if self.made.remove(path).is_some_and(|made| made != content) => {
                self.numbers.remove(path);
            }
            _ => {}
        }
        *self.numbers.entry(path.into()).or_insert_with(|| {
            self.names.push(path.into());
            self.names.len() - 1
        })
    }
}

/// Whether the subject of a commit says that it fixes a bug.
fn is_fix(subject: &str) -> bool {
    // As the rules for agents ask for it: see `todo::RULES`. Whatever comes behind it, that was meant.
    static MARKED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^fix(\([^)]*\))?!?:").expect("valid pattern"));
    static FIX: LazyLock<Regex> = LazyLock::new(|| {
        let words = r"(?i)\b(fix(e[sd]|ing)?|(hot|bug)-?fix(es)?|bugs?|regressions?|crash(e[sd]|ing)?)\b";
        Regex::new(words).expect("valid pattern")
    });
    // What is fixed there is no bug in the program.
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        let kinds = r"(?i)^(docs?|style|chore|ci|build|tests?)(\([^)]*\))?!?:";
        let words = r"|\b(typos?|lint(er|ing|s)?|formatting|fmt|clippy|spelling|wording|whitespace|readme)\b";
        Regex::new(&[kinds, words].concat()).expect("valid pattern")
    });
    MARKED.is_match(subject) || FIX.is_match(subject) && !OTHER.is_match(subject)
}

impl Step {
    /// The one that makes a readable number of parts.
    fn fitting(from: Date, to: Date) -> Step {
        match (to - from).get_days() {
            0..=31 => Step::Day,
            32..=217 => Step::Week,
            _ => Step::Month,
        }
    }

    /// The first day of the one that `day` is in.
    fn start(self, day: Date) -> Date {
        match self {
            Step::Day => day,
            Step::Week => day.saturating_sub(i64::from(day.weekday().since(Weekday::Monday)).days()),
            Step::Month => day.first_of_month(),
        }
    }

    fn next(self, start: Date) -> Date {
        start.saturating_add(match self {
            Step::Day => 1.day(),
            Step::Week => 1.week(),
            Step::Month => 1.month(),
        })
    }
}

fn spans(work: &[Work], step: Step, day: impl Fn(Timestamp) -> Date) -> Vec<Span> {
    let mut parts: BTreeMap<Date, Vec<&Work>> = BTreeMap::new();
    for work in work {
        parts.entry(step.start(day(work.commit.authored))).or_default().push(work);
    }
    let (Some(first), Some(last)) = (parts.keys().next().copied(), parts.keys().next_back().copied()) else {
        return Vec::new();
    };
    let days = std::iter::successors(Some(first), |day| Some(step.next(*day)).filter(|next| *next <= last));
    let span = |from: Date| {
        let work = parts.get(&from).map(Vec::as_slice).unwrap_or_default();
        let mut lines: HashMap<usize, u64> = HashMap::new();
        for (file, added, removed) in work.iter().flat_map(|work| &work.files) {
            *lines.entry(*file).or_default() += u64::from(*added) + u64::from(*removed);
        }
        Span { from, commits: work.len(), files: lines.len(), spread: spread(lines.values().copied()) }
    };
    days.map(span).collect()
}

/// See [`Span::spread`].
fn spread(lines: impl Iterator<Item = u64> + Clone) -> f32 {
    let all: u64 = lines.clone().sum();
    if all == 0 {
        // Files were only moved, or nothing happened.
        return 0.0;
    }
    let shares = lines.filter(|lines| *lines > 0).map(|lines| lines as f32 / all as f32);
    shares.map(|share| -share * share.log2()).sum::<f32>().exp2()
}

impl History {
    /// The latest span, and what is usual in the others with work. `None` when those are too few to tell.
    pub fn latest_and_usual(&self) -> Option<(&Span, f32)> {
        let (latest, before) = self.spans.split_last()?;
        let mut before: Vec<f32> = before.iter().filter(|s| s.commits > 0).map(|s| s.spread).collect();
        before.sort_by(f32::total_cmp);
        (before.len() >= 3).then(|| (latest, before[before.len() / 2]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A commit of the day with this number in 2026.
    fn commit(day: i16, subject: &str, files: &[(&str, u32, u32)]) -> (Commit, Vec<Touched>) {
        let date = Date::constant(2026, 1, 1).saturating_add(i64::from(day).days());
        let time = date.at(12, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).unwrap().timestamp();
        let commit =
            Commit { hash: day.to_string(), time, authored: time, subject: subject.into(), branch: None };
        let touched = |&(path, added, removed): &(&str, u32, u32)| {
            // As in `old > new`.
            let (from, path) = path.split_once(" > ").map_or((None, path), |(from, to)| (Some(from), to));
            Touched { path: path.into(), from: from.map(str::to_owned), added, removed, fate: None }
        };
        (commit, files.iter().map(touched).collect())
    }

    fn file(path: &str, functions: &[usize]) -> File {
        let function = |&lines: &usize| {
            let (name, complexity) = (format!("f{lines}"), lines / 10);
            Function { name, line: 1, end: 1, lines, complexity, cognitive: complexity / 2 }
        };
        File {
            path: path.into(),
            language: "Rust",
            is_parsed: true,
            length: 125,
            lines: 100,
            functions: functions.iter().map(function).collect(),
            ..File::default()
        }
    }

    fn read(files: &[File], mut newest_first: Vec<(Commit, Vec<Touched>)>) -> Option<History> {
        newest_first.sort_by_key(|(commit, _)| Reverse(commit.authored));
        history(files, newest_first, &[], &Modules::default(), &TimeZone::UTC)
    }

    /// A file by its path. No function was changed.
    fn one(files: &[File], path: &str, newest_first: Vec<(Commit, Vec<Touched>)>) -> Option<Single> {
        let by_function: Vec<_> = files.iter().map(|file| vec![0; file.functions.len()]).collect();
        single(files, path, newest_first, &by_function)
    }

    #[test]
    fn files_and_functions_are_measured_without_tests() {
        let test = File { lines: 0, tests: 40, ..file("tests/a.rs", &[]) };
        let shell = File { language: "Shell", lines: 7, ..file("b.sh", &[]) };
        let insights = measure(&[shell, file("a.rs", &[15, 16, 61, 300]), test]);
        assert_eq!((insights.files, insights.now.lines, insights.tests), (3, 107, 40));
        let languages: Vec<_> = insights.languages.iter().map(|l| (l.name, l.lines)).collect();
        assert_eq!(languages, [("Rust", 100), ("Shell", 7)]);
        assert_eq!(insights.largest, [("a.rs".into(), 100), ("b.sh".into(), 7)]);
        assert_eq!(insights.now.lengths, [15, 16, 0, 361]);
        assert_eq!(insights.now.complexities, [15 + 16, 61, 0, 300]);
        assert_eq!(insights.now.cognitive, [15 + 16 + 61, 300, 0, 0]);
        assert_eq!((&*insights.longest[0].function.name, insights.hardest.len()), ("f300", 2));
        assert!(insights.history.is_none() && insights.ignored.is_none());
    }

    #[test]
    fn copies_and_ignored_errors_name_their_files() {
        let code =
            |from: usize| (0..6).map(move |i| Spot { line: from + i, text: format!("a{i}") }).collect();
        let error = Spot { line: 7, text: "let _ = a();".into() };
        let a = File { code: code(1), ignored: Some(vec![]), ..file("a.rs", &[]) };
        let b = File { code: code(3), ignored: Some(vec![error.clone()]), ..file("b.rs", &[]) };
        let files = [a, b, file("c.sh", &[])];
        let insights = measure(&files);
        let places = [("a.rs", 1), ("b.rs", 3)];
        let places = places.map(|(path, line)| CopyPlace { path: path.into(), line, function: None });
        let copy = Copied { lines: 6, of: 6, places: places.into() };
        assert_eq!((insights.now.copied, &insights.copies), (12, &vec![copy.clone()]));
        assert_eq!(insights.ignored, Some(vec![("b.rs".into(), error)]));
        assert_eq!(one(&files, "b.rs", vec![]).unwrap().copies, [copy]);
        assert_eq!(one(&files, "c.sh", vec![]).unwrap().copies, []);
    }

    #[test]
    fn a_hotspot_is_hard_to_follow_and_was_changed_again_and_again() {
        // Their cognitive complexity is 5, 6 and 50.
        let files = [file("a.rs", &[100, 120]), file("b.rs", &[1000])];
        let hot = |changes: [&[usize]; 2]| {
            let hot = hotspots(&files, &changes.map(<[usize]>::to_vec));
            hot.into_iter().map(|(place, changes)| (place.function.name, changes)).collect::<Vec<_>>()
        };
        assert_eq!(hot([&[90, 20], &[2]]), [("f120".into(), 20), ("f1000".into(), 2)]);
        assert_eq!(hot([&[90, 2], &[1]]), [("f120".into(), 2)]);
        assert_eq!(hotspots(&files, &[]), []);
    }

    #[test]
    fn a_file_that_only_grows_is_not_rewritten() {
        let files = [file("grows.rs", &[]), file("churns.rs", &[]), file("rare.rs", &[])];
        let mut work: Vec<_> = (0..5)
            .map(|day| commit(day, "Work", &[("grows.rs", 500, 0), ("churns.rs", 60, 50), ("gone.rs", 9, 9)]))
            .collect();
        work.push(commit(6, "Work", &[("rare.rs", 900, 900)]));
        let history = read(&files, work).unwrap();
        let expected = Rewritten { path: "churns.rs".into(), changes: 5, replaced: 250, length: 125 };
        assert_eq!(history.rewritten, [expected]);
        assert_eq!(history.rewritten[0].share(), 2.0);
        // It is gone, so there is nothing to do about it.
        let [pair] = &history.coupled[..] else { panic!("{:?}", history.coupled) };
        assert_eq!(pair.paths, ["churns.rs", "grows.rs"]);
    }

    #[test]
    fn a_moved_file_keeps_its_history() {
        let files = [file("src/b.rs", &[]), file("a.rs", &[])];
        let work = vec![
            commit(1, "Fix a crash", &[("a.rs", 9, 3)]),
            commit(2, "Fix it again", &[("a.rs", 2, 2)]),
            commit(3, "Move", &[("a.rs > b.rs", 1, 1)]),
            commit(4, "Move", &[("b.rs > src/b.rs", 0, 0)]),
            commit(5, "Another with the old name", &[("a.rs", 50, 0)]),
            commit(6, "Work", &[("src/b.rs", 5, 4)]),
        ];
        let history = read(&files, work.clone()).unwrap();
        let expected = Rewritten { path: "src/b.rs".into(), changes: 5, replaced: 10, length: 125 };
        assert_eq!(history.rewritten, std::slice::from_ref(&expected));
        let fixed: Vec<_> = history.fixed.iter().map(|(p, f)| (&**p, &*f[0].hash, f.len())).collect();
        assert_eq!(fixed, [("src/b.rs", "2", 2)]);

        let one = |path: &str| one(&files, path, work.iter().rev().cloned().collect());
        let past = one("src/b.rs").unwrap().past.unwrap();
        assert_eq!((past.churn, past.fixes.len()), (expected, 2));
        let past = one("a.rs").unwrap().past.unwrap();
        assert_eq!((past.churn.changes, past.fixes.len()), (1, 0), "also what changes rarely");
        assert!(one("b.rs").is_none(), "that was its name before");
    }

    #[test]
    fn a_file_has_no_past_of_a_deleted_one_with_its_name() {
        let files = [file("b.rs", &[40]), file("c.rs", &[])];
        let mut work: Vec<_> =
            (0..6).map(|day| commit(day, "Fix a crash", &[("b.rs", 9, 9), ("c.rs", 1, 0)])).collect();
        work.push(commit(6, "Delete", &[("b.rs", 0, 99)]));
        work.push(commit(7, "Move", &[("a.rs > b.rs", 1, 1)]));
        let history = read(&files, work.clone()).unwrap();
        assert_eq!((history.rewritten, history.coupled), (vec![], vec![]));
        let fixed: Vec<_> = history.fixed.iter().map(|(path, fixes)| (&**path, fixes.len())).collect();
        assert_eq!(fixed, [("c.rs", 6)]);

        work.reverse();
        let past = one(&files, "b.rs", work).unwrap().past.unwrap();
        assert_eq!((past.churn.changes, past.fixes.len(), past.coupled), (1, 0, vec![]));
    }

    #[test]
    fn a_file_has_its_own_pairs_and_tests_have_no_past() {
        let files = ["a.rs", "b.rs", "c.rs"].map(|path| file(path, &[]));
        let test = File { lines: 0, tests: 9, ..file("tests/a.rs", &[]) };
        let files = [&files[..], &[test]].concat();
        let work: Vec<_> = (0..12)
            .rev()
            .map(|day| match day {
                0..6 => commit(day, "Work", &[("a.rs", 1, 0), ("b.rs", 1, 0), ("tests/a.rs", 1, 0)]),
                _ => commit(day, "Work", &[("b.rs", 1, 0), ("c.rs", 1, 0)]),
            })
            .collect();
        let past = |path: &str| one(&files, path, work.clone()).unwrap().past;
        let pairs = |path: &str| past(path).unwrap().coupled.into_iter().map(|p| p.paths).collect::<Vec<_>>();
        assert_eq!(pairs("a.rs"), [["a.rs", "b.rs"]]);
        assert_eq!(pairs("b.rs").len(), 2);
        assert!(past("tests/a.rs").is_none());
        assert!(one(&files, "a.rs", Vec::new()).unwrap().past.is_none(), "without git");
    }

    #[test]
    fn files_are_coupled_when_most_of_their_changes_are_the_same() {
        let files = [file("app/a.rs", &[]), file("core/b.rs", &[]), file("core/c.rs", &[])];
        let work = (0..20).map(|day| match day {
            0..6 => commit(day, "Work", &[("app/a.rs", 1, 0), ("core/b.rs", 1, 0), ("tests/a.rs", 1, 0)]),
            6..8 => commit(day, "Work", &[("core/b.rs", 1, 0)]),
            // Five times together, but one of them changes much more often.
            8..11 => commit(day, "Work", &[("core/c.rs", 1, 0), ("core/b.rs", 1, 0)]),
            _ => commit(day, "Work", &[("core/c.rs", 1, 0)]),
        });
        let mut work: Vec<_> = work.collect();
        // What changes everything says nothing.
        let many: Vec<String> = (0..BULK).map(|i| format!("{i}.rs")).collect();
        let mut bulk: Vec<_> = many.iter().map(|path| (&**path, 1, 0)).collect();
        bulk.push(("core/c.rs", 1, 0));
        work.push(commit(30, "Format", &bulk));
        let history = read(&files, work).unwrap();
        assert_eq!(history.commits, 20);
        let [pair] = &history.coupled[..] else { panic!("{:?}", history.coupled) };
        assert_eq!((pair.paths.clone(), pair.together), (["app/a.rs".into(), "core/b.rs".into()], 6));
        assert!((pair.share - 12.0 / 17.0).abs() < 0.001 && pair.is_apart());
    }

    #[test]
    fn modules_change_together_when_any_of_their_files_do() {
        let texts = [
            ("app/src/lib.rs", "mod a;\nmod b;\nmod c;\n"),
            ("app/src/a.rs", "mod x;\nuse crate::b::B;\n"),
            ("app/src/a/x.rs", "fn x() {}\n"),
            ("app/src/b.rs", "fn b() {}\n"),
            ("app/src/c.rs", "fn c() {}\n"),
        ];
        let mut files: Vec<File> =
            texts.iter().map(|(path, text)| code_metrics::read(path, text).unwrap().unwrap()).collect();
        let manifest = Manifest { path: "app/Cargo.toml".into(), text: "[package]\nname = \"app\"\n".into() };
        let modules = |files: &[File]| code_metrics::links(files, std::slice::from_ref(&manifest)).modules();
        let mut work: Vec<_> = (0..12)
            .map(|day| match day {
                // Both files of `a` in one commit are one change.
                0..3 => commit(
                    day,
                    "Work",
                    &[("app/src/a.rs", 1, 0), ("app/src/a/x.rs", 1, 0), ("app/src/b.rs", 1, 0)],
                ),
                3..6 => commit(
                    day,
                    "Work",
                    &[("app/src/a/x.rs", 1, 0), ("app/src/b.rs", 1, 0), ("app/src/c.rs", 1, 0)],
                ),
                _ => commit(
                    day,
                    "Work",
                    &[("app/src/b.rs", 1, 0), ("app/src/c.rs", 1, 0), ("app/src/lib.rs", 1, 0)],
                ),
            })
            .collect();
        work.reverse();
        let pairs = |files: &[File]| {
            let modules = modules(files);
            history(files, work.clone(), &[], &modules, &TimeZone::UTC).unwrap().pairs
        };
        // `b` and `c` nine times, `a` and `b` six times. `a` and `c` only three times.
        let expected = [
            Pair { modules: [1, 2], together: 9, share: 18.0 / 21.0, is_linked: false },
            Pair { modules: [0, 1], together: 6, share: 12.0 / 18.0, is_linked: true },
        ];
        assert_eq!(pairs(&files).as_deref(), Some(&expected[..]));
        files.remove(2);
        assert_eq!(pairs(&files), None, "the files say the same");
    }

    #[test]
    fn a_fix_is_told_by_its_subject() {
        for subject in [
            "Fix a crash at the start",
            "fix: keep the whitespace of pasted text",
            "fix(core)!: keep the formatting",
            "Fixed #12",
            "Hotfix for login",
            "bugfix: x",
            "Avoid a regression",
        ] {
            assert!(is_fix(subject), "{subject}");
        }
        for subject in [
            "Add a prefix",
            "Fix typo",
            "docs: fix the link",
            "chore(ci): fix build",
            "Fix clippy lints",
            "Debug view",
            "Fixtures for tests",
        ] {
            assert!(!is_fix(subject), "{subject}");
        }
    }

    #[test]
    fn work_is_spread_over_as_many_files_as_share_it_evenly() {
        assert_eq!(spread([].into_iter()), 0.0);
        assert_eq!(spread([0, 0].into_iter()), 0.0);
        assert_eq!(spread([7].into_iter()), 1.0);
        assert!((spread([5, 5, 5, 5, 0].into_iter()) - 4.0).abs() < 0.001);
        let focused = spread([970, 10, 10, 10].into_iter());
        assert!(focused > 1.0 && focused < 1.3, "{focused}");
    }

    #[test]
    fn time_is_cut_into_days_weeks_or_months_without_gaps() {
        let spans = |days: &[i16]| {
            let work = days.iter().map(|day| commit(*day, "Work", &[("a.rs", 1, 0), ("b.rs", 1, 0)]));
            let history = read(&[], work.collect()).unwrap();
            let spans: Vec<_> = history.spans.iter().map(|s| (s.from.to_string(), s.commits)).collect();
            (history.step, spans, history.latest_and_usual().map(|(latest, usual)| (latest.files, usual)))
        };
        let text = |day: &str, commits| (day.to_owned(), commits);
        let (step, days, usual) = spans(&[0, 2, 2]);
        assert_eq!(step, Step::Day);
        assert_eq!(days, [text("2026-01-01", 1), text("2026-01-02", 0), text("2026-01-03", 2)]);
        assert_eq!(usual, None, "one other day is nothing to compare with");
        // The first of January 2026 is a Thursday.
        let (step, weeks, usual) = spans(&[0, 4, 13, 40]);
        assert_eq!((step, weeks.len()), (Step::Week, 7));
        assert_eq!(weeks[0], text("2025-12-29", 1));
        assert_eq!(weeks[1], text("2026-01-05", 1));
        assert_eq!(weeks[6], text("2026-02-09", 1));
        assert_eq!(usual, Some((2, 2.0)));
        let (step, months, _) = spans(&[30, 300]);
        assert_eq!((step, months.len()), (Step::Month, 10));
        assert_eq!(months[0], text("2026-01-01", 1));
        assert!(read(&[], vec![commit(1, "Docs", &[("README.md", 1, 0)])]).is_none());
    }
}
