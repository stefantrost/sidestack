//! What the code of a project and its history say about where work is hard. Why it is measured this way is
//! in `docs/decisions.md`, number 49.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::sync::LazyLock;
use std::{fs, io};

use anyhow::{Context, Result};
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use regex::Regex;

use crate::code::{self, File};
use crate::facts::Facts;
use crate::git::{self, Commit, Touched};

pub use crate::code::Function;

/// The most lines of a function in each class but the last, as the Software Improvement Group has them.
pub const LENGTHS: [usize; 3] = [15, 30, 60];
/// The same for its cyclomatic complexity.
pub const COMPLEXITIES: [usize; 3] = [5, 10, 25];
/// A function with more lines than that is long.
pub const LONG: usize = LENGTHS[1];
/// With fewer changes, a file says nothing about habits. Code Maat has the same limit.
pub const CHANGES: usize = 5;
/// A commit that changes more files is about something else, such as a new formatting.
pub const BULK: usize = 30;
/// How often two files have to change together, compared to how often they change.
const COUPLED: f32 = 0.3;
/// How much of the history counts, back from the latest commit.
const SECONDS: i64 = 365 * 86_400;
/// How many functions and files are worth a list.
pub const MOST: usize = 20;
/// Larger files are data, or written by a program.
const LARGE: u64 = 1 << 20;

#[derive(Debug, Clone, Default)]
pub struct Insights {
    /// How many files have code or tests.
    pub files: usize,
    /// Lines of code, without empty ones, comments and tests.
    pub lines: usize,
    pub tests: usize,
    /// The one with the most code first.
    pub languages: Vec<Language>,
    /// The [`MOST`] largest files with their lines of code, the largest first.
    pub largest: Vec<(String, usize)>,
    /// How much code is in functions of each class of [`LENGTHS`], in lines.
    pub lengths: [usize; 4],
    pub complexities: [usize; 4],
    /// The [`MOST`] longest and most complex functions, the worst first.
    pub longest: Vec<Place>,
    pub most_complex: Vec<Place>,
    /// `None` without commits.
    pub history: Option<History>,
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

/// What the commits of the last year say about the files that are there now, without tests.
#[derive(Debug, Clone)]
pub struct History {
    pub from: Timestamp,
    pub to: Timestamp,
    /// Those that change code and aren't [`BULK`].
    pub commits: usize,
    /// The [`MOST`] worst long functions in files that change often, with the number of those changes.
    pub hotspots: Vec<(Place, usize)>,
    /// Files that change often, those rewritten most for their size first.
    pub rewritten: Vec<Rewritten>,
    /// Commits that fix a bug, by what their subject says.
    pub fixes: usize,
    /// Files with more than one of those, newest first. Those with the most first.
    pub fixed: Vec<(String, Vec<Commit>)>,
    /// Files that often change together, the closest first.
    pub coupled: Vec<Coupled>,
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

/// Reads all code of the project, so it takes a moment.
pub fn read(facts: &Facts, zone: &TimeZone) -> Result<Insights> {
    let files = files(facts)?;
    let mut insights = measure(&files);
    let latest = facts.git.as_ref().and_then(|git| git.commits.first());
    if let Some(latest) = latest {
        let since = Timestamp::from_second(latest.time.as_second() - SECONDS)?;
        let changes = git::changes(&facts.project.path, since)?;
        insights.history = history(&files, changes, zone);
    }
    Ok(insights)
}

fn files(facts: &Facts) -> Result<Vec<File>> {
    let mut files = Vec::new();
    for path in facts.files()? {
        // One with control characters can't be opened from here: see `docs::file`.
        let Some(name) = path.to_str().filter(|name| code::is_code(name) && !name.contains(char::is_control))
        else {
            continue;
        };
        let text = match text(&facts.project.path.join(&path)) {
            Ok(text) => text,
            // It was deleted just now, or it isn't text.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => continue,
            Err(e) => return Err(e).with_context(|| format!("can't read {name}")),
        };
        files.extend(text.map(|text| code::read(name, &text)).transpose()?.flatten());
    }
    Ok(files)
}

/// `None` for a file that is too large.
fn text(file: &std::path::Path) -> io::Result<Option<String>> {
    if fs::metadata(file)?.len() > LARGE { Ok(None) } else { fs::read_to_string(file).map(Some) }
}

fn measure(files: &[File]) -> Insights {
    let mut insights = Insights { files: files.len(), ..Insights::default() };
    let mut languages: BTreeMap<&str, Language> = BTreeMap::new();
    for file in files {
        insights.lines += file.lines;
        insights.tests += file.tests;
        let File { language: name, is_parsed, .. } = *file;
        languages.entry(name).or_insert(Language { name, lines: 0, is_parsed }).lines += file.lines;
        for function in &file.functions {
            insights.lengths[class(function.lines, LENGTHS)] += function.lines;
            insights.complexities[class(function.complexity, COMPLEXITIES)] += function.lines;
        }
    }
    insights.languages = languages.into_values().filter(|language| language.lines > 0).collect();
    insights.languages.sort_by_key(|language| Reverse(language.lines));
    let sizes = files.iter().filter(|file| file.lines > 0).map(|file| (file, file.lines));
    insights.largest = most(sizes).into_iter().map(|(file, lines)| (file.path.clone(), lines)).collect();
    let places = |size: fn(&Function) -> usize| {
        let all = files.iter().flat_map(|file| file.functions.iter().map(move |f| ((file, f), size(f))));
        most(all).into_iter().map(|((file, function), _)| place(file, function)).collect()
    };
    insights.longest = places(|function| function.lines);
    insights.most_complex = places(|function| function.complexity);
    insights
}

fn place(file: &File, function: &Function) -> Place {
    Place { path: file.path.clone(), function: function.clone() }
}

/// Which of the four classes with these limits a value is in.
pub fn class(value: usize, limits: [usize; 3]) -> usize {
    limits.iter().filter(|limit| value > **limit).count()
}

/// The [`MOST`] largest, by what comes with them.
fn most<T>(all: impl Iterator<Item = (T, usize)>) -> Vec<(T, usize)> {
    let mut all: Vec<_> = all.collect();
    all.sort_by_key(|(_, size)| Reverse(*size));
    all.truncate(MOST);
    all
}

/// A commit, and the files it changed by their number, with the lines added and removed.
struct Work {
    commit: Commit,
    files: Vec<(usize, u32, u32)>,
}

/// `None` when no commit changed code.
fn history(files: &[File], changes: Vec<(Commit, Vec<Touched>)>, zone: &TimeZone) -> Option<History> {
    let (names, work) = follow(changes);
    let newest = work.iter().map(|work| work.commit.authored).max()?;
    let oldest = work.iter().map(|work| work.commit.authored).min()?;

    let there: HashMap<&str, &File> =
        files.iter().filter(|file| file.lines > 0).map(|file| (&*file.path, file)).collect();
    let there: Vec<Option<&File>> = names.iter().map(|name| there.get(&**name).copied()).collect();
    let mut count = vec![0; names.len()];
    let mut replaced = vec![0; names.len()];
    let mut fixes: Vec<Vec<Commit>> = vec![Vec::new(); names.len()];
    let mut together: HashMap<(usize, usize), usize> = HashMap::new();
    for Work { commit, files } in &work {
        let is_fix = is_fix(&commit.subject);
        for (i, &(file, added, removed)) in files.iter().enumerate() {
            count[file] += 1;
            replaced[file] += added.min(removed) as usize;
            if is_fix {
                fixes[file].push(commit.clone());
            }
            for &(other, ..) in &files[i + 1..] {
                *together.entry((file.min(other), file.max(other))).or_default() += 1;
            }
        }
    }

    let often = || there.iter().enumerate().filter_map(|(i, file)| Some((i, (*file)?, count[i])));
    let often = || often().filter(|(.., changes)| *changes >= CHANGES);
    let hotspots = often().flat_map(|(_, file, changes)| {
        let long = file.functions.iter().filter(|function| function.lines > LONG);
        long.map(move |function| ((file, function, changes), function.lines * changes))
    });
    let hotspots = most(hotspots).into_iter();
    let hotspots = hotspots.map(|((file, function, changes), _)| (place(file, function), changes)).collect();

    let rewritten = often().map(|(i, file, changes)| Rewritten {
        path: file.path.clone(),
        changes,
        replaced: replaced[i],
        length: file.length,
    });
    let mut rewritten: Vec<Rewritten> = rewritten.filter(|file| file.replaced > 0).collect();
    rewritten.sort_by(|a, b| b.share().total_cmp(&a.share()));

    let coupled = together.into_iter().filter(|(_, together)| *together >= CHANGES);
    let coupled = coupled.filter_map(|((a, b), together)| {
        let mut paths = [there[a]?.path.clone(), there[b]?.path.clone()];
        paths.sort();
        let share = 2.0 * together as f32 / (count[a] + count[b]) as f32;
        Some(Coupled { paths, together, share })
    });
    let mut coupled: Vec<Coupled> = coupled.filter(|pair| pair.share >= COUPLED).collect();
    coupled.sort_by(|a, b| {
        (b.share.total_cmp(&a.share)).then(b.together.cmp(&a.together)).then_with(|| a.paths.cmp(&b.paths))
    });

    let fixed = there.iter().zip(fixes).filter_map(|(file, fixes)| Some((file.as_ref()?, fixes)));
    let mut fixed: Vec<(String, Vec<Commit>)> =
        fixed.filter(|(_, fixes)| fixes.len() > 1).map(|(file, fixes)| (file.path.clone(), fixes)).collect();
    fixed.sort_by_key(|(_, fixes)| Reverse((fixes.len(), fixes[0].authored)));

    let day = |time: Timestamp| time.to_zoned_datetime(zone.clone()).date();
    let step = Step::fitting(day(oldest), day(newest));
    Some(History {
        from: oldest,
        to: newest,
        commits: work.len(),
        hotspots,
        rewritten,
        fixes: work.iter().filter(|work| is_fix(&work.commit.subject)).count(),
        fixed,
        coupled,
        step,
        spans: spans(&work, step, day),
    })
}

/// Gives each file with code a number that it keeps when it is moved, and the name it had last. Leaves out
/// tests, and commits about something else.
fn follow(changes: Vec<(Commit, Vec<Touched>)>) -> (Vec<String>, Vec<Work>) {
    let mut names: Vec<String> = Vec::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut work = Vec::new();
    for (commit, mut touched) in changes {
        touched.retain(|file| code::is_code(&file.path));
        let is_bulk = touched.len() > BULK;
        let mut files = Vec::new();
        let mut moved = Vec::new();
        for Touched { path, from, added, removed } in touched {
            let number = *numbers.entry(path.clone()).or_insert_with(|| {
                names.push(path.clone());
                names.len() - 1
            });
            if !code::is_test(&path) {
                files.push((number, added, removed));
            }
            moved.extend(from.map(|from| (path, from, number)));
        }
        // The newest commit comes first, so the older ones know them by the name before.
        for (path, ..) in &moved {
            numbers.remove(path);
        }
        numbers.extend(moved.into_iter().map(|(_, from, number)| (from, number)));
        if !is_bulk && !files.is_empty() {
            work.push(Work { commit, files });
        }
    }
    (names, work)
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
            Touched { path: path.into(), from: from.map(str::to_owned), added, removed }
        };
        (commit, files.iter().map(touched).collect())
    }

    fn file(path: &str, functions: &[usize]) -> File {
        let function =
            |&lines: &usize| Function { name: format!("f{lines}"), line: 1, lines, complexity: lines / 10 };
        File {
            path: path.into(),
            language: "Rust",
            is_parsed: true,
            length: 125,
            lines: 100,
            tests: 0,
            functions: functions.iter().map(function).collect(),
        }
    }

    fn read(files: &[File], mut newest_first: Vec<(Commit, Vec<Touched>)>) -> Option<History> {
        newest_first.sort_by_key(|(commit, _)| Reverse(commit.authored));
        history(files, newest_first, &TimeZone::UTC)
    }

    #[test]
    fn files_and_functions_are_measured_without_tests() {
        let test = File { lines: 0, tests: 40, ..file("tests/a.rs", &[]) };
        let shell = File { language: "Shell", lines: 7, ..file("b.sh", &[]) };
        let insights = measure(&[shell, file("a.rs", &[15, 16, 61, 300]), test]);
        assert_eq!((insights.files, insights.lines, insights.tests), (3, 107, 40));
        let languages: Vec<_> = insights.languages.iter().map(|l| (l.name, l.lines)).collect();
        assert_eq!(languages, [("Rust", 100), ("Shell", 7)]);
        assert_eq!(insights.largest, [("a.rs".into(), 100), ("b.sh".into(), 7)]);
        assert_eq!(insights.lengths, [15, 16, 0, 361]);
        assert_eq!(insights.complexities, [15 + 16, 61, 0, 300]);
        assert_eq!(insights.longest[0].function.name, "f300");
        assert!(insights.history.is_none());
    }

    #[test]
    fn a_hotspot_is_a_long_function_in_a_file_that_changes_often() {
        let files = [file("often.rs", &[30, 31, 40]), file("long.rs", &[90]), file("rare.rs", &[500])];
        let work = (0..10).map(|day| {
            let all = [("often.rs", 1, 0), ("long.rs", 1, 0), ("rare.rs", 1, 0)];
            commit(
                day,
                "Work",
                if day < 4 {
                    &all
                } else if day < 6 {
                    &all[..2]
                } else {
                    &all[..1]
                },
            )
        });
        let history = read(&files, work.collect()).unwrap();
        let hot: Vec<_> = history.hotspots.iter().map(|(p, n)| (&*p.path, &*p.function.name, *n)).collect();
        assert_eq!(hot, [("long.rs", "f90", 6), ("often.rs", "f40", 10), ("often.rs", "f31", 10)]);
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
        let history = read(&files, work).unwrap();
        let expected = Rewritten { path: "src/b.rs".into(), changes: 5, replaced: 10, length: 125 };
        assert_eq!(history.rewritten, [expected]);
        let fixed: Vec<_> = history.fixed.iter().map(|(p, f)| (&**p, &*f[0].hash, f.len())).collect();
        assert_eq!(fixed, [("src/b.rs", "2", 2)]);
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
