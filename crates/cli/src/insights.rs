//! `sidestack insights`: what the app's Insights tab shows, for agents. They pay for every word, so it begins
//! with the worst of each list and has the rest on request. `sidestack gate` fails by the same measure.

mod architecture;

use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sidestack_core::describe::count;
use sidestack_core::describe::insights::{self as words, files, lines, number, spell, times};
use sidestack_core::gate::{Gate, MAX_COGNITIVE, MAX_COMPLEXITY, MAX_LINES};
use sidestack_core::insights::{
    Copied, CopyPlace, Coupled, Function, History, Insights, MOST, Past, Place, Single,
};
use sidestack_core::scope::{COGNITIVE, COMPLEXITIES, LENGTHS, class};
use sidestack_core::trend::Measure;
use sidestack_core::{Facts, Sidestack, text};

use crate::render::{Style, heading};

/// Lines of each list before one asks for it, and places of a copy.
const FIRST: usize = 5;
/// The parts, by the word that asks for one.
const PARTS: [&str; 16] = [
    "size",
    "length",
    "complexity",
    "cognitive",
    "duplicates",
    "errors",
    "loops",
    "rules",
    "links",
    "reach",
    "pairs",
    "hotspots",
    "churn",
    "fixes",
    "coupling",
    "focus",
];

struct Part {
    name: &'static str,
    conclusion: String,
    /// The worst first.
    lines: Vec<String>,
}

/// `what` is one of [`PARTS`], a file or a project's folder. Without it, the project is that of the current
/// folder.
pub fn run(sidestack: &Sidestack, what: Option<&str>, style: &Style) -> Result<String> {
    let here = here()?;
    let part = what.filter(|what| PARTS.contains(what));
    let Some(path) = what.filter(|_| part.is_none()) else {
        let facts = sidestack.facts_at(&here)?;
        return Ok(project(&facts, &sidestack.insights(&facts, None)?, part, style));
    };

    let (facts, path) = find(sidestack, &here, path)?;
    if path == facts.project.path {
        return Ok(project(&facts, &sidestack.insights(&facts, None)?, None, style));
    }
    if path.is_dir() {
        bail!("{} is a folder. Name a file in it, or the folder of the project", path.display());
    }
    let path = path.strip_prefix(&facts.project.path)?.to_string_lossy();
    match sidestack.file_insights(&facts, &path)? {
        Some(single) => Ok(file(&single, style)),
        None => bail!("{path} has no code in a language that Sidestack knows, or git ignores it"),
    }
}

fn here() -> Result<PathBuf> {
    std::env::current_dir().context("can't tell the current folder")
}

/// Fails when a function in the project of the current folder is too long or too complex, when a rule for its
/// modules is broken, or when more of them need each other than before. Names all of those.
pub fn gate(sidestack: &Sidestack) -> Result<String> {
    let gate = sidestack.gate(&sidestack.facts_at(&here()?)?)?;
    let limits = format!(
        "more than {MAX_LINES} lines, a complexity above {MAX_COMPLEXITY} or a cognitive complexity above {MAX_COGNITIVE}"
    );
    let all = number(gate.functions);
    if gate.is_passed() {
        return Ok(format!(
            "Passed: none of the {all} functions has {limits}. No rule is broken, and no more modules need each \
             other than at the last commit.\n"
        ));
    }
    let have = if gate.over.len() == 1 { "has" } else { "have" };
    let conclusion = format!("{} of the {all} functions {have} {limits}:", number(gate.over.len()));
    bail!("{}", refused(&gate, conclusion).trim_end())
}

/// What [`gate`] says about the next commit, for git to ask before it makes one. Only what gets worse holds it back.
/// What can't be measured doesn't: nobody's work should wait for Sidestack.
pub fn gate_commit() -> Result<String> {
    let measured = Sidestack::load().and_then(|sidestack| sidestack.gate_commit(&here()?));
    let gate = match measured {
        Ok(Some(gate)) if !gate.is_passed() => gate,
        Ok(_) => return Ok(String::new()),
        Err(e) => {
            eprintln!("sidestack: this commit isn't checked: {e:#}");
            return Ok(String::new());
        }
    };
    let conclusion = format!(
        "Functions that are new or got worse, and have more than {MAX_LINES} lines, a complexity above \
         {MAX_COMPLEXITY} or a cognitive complexity above {MAX_COGNITIVE}:"
    );
    bail!(
        "this commit would make the code worse. Fix that instead of skipping the check.\n{}\
         Sidestack checks each commit in your projects. Its settings have a switch for that.",
        refused(&gate, conclusion)
    )
}

/// All that is wrong, each part with its places. `conclusion` is about the functions.
fn refused(gate: &Gate, conclusion: String) -> String {
    let mut failed = architecture::failed(gate);
    if !gate.over.is_empty() {
        failed.insert(0, (conclusion, gate.over.iter().map(place).collect()));
    }
    let mut out = String::new();
    for (conclusion, places) in failed {
        list(&mut out, &conclusion, places.iter().take(MOST));
        if places.len() > MOST {
            let _ = writeln!(out, "{} more.", number(places.len() - MOST));
        }
    }
    out
}

/// The file or folder that is meant, and its project. The paths printed here work in any folder of the project.
fn find(sidestack: &Sidestack, here: &Path, name: &str) -> Result<(Facts, PathBuf)> {
    let mut path = here.join(name);
    if !path.exists() {
        path = sidestack.facts_at(here)?.project.path.join(name);
    }
    if !path.exists() {
        bail!("there is no file {name:?}, and no list of that name. The lists: {}", PARTS.join(", "));
    }
    Ok((sidestack.facts_at(&path)?, path.canonicalize()?))
}

/// One part in full, or all of them in short.
fn project(facts: &Facts, read: &Insights, name: Option<&str>, style: &Style) -> String {
    if read.files == 0 {
        return "There is no code here in a language that Sidestack knows.\n".into();
    }
    let mut parts = code(read);
    let modules = architecture::parts(read).map(|about_modules| parts.extend(about_modules));
    let history = words::history(read);
    parts.extend(history.as_ref().map(|history| work(history)).unwrap_or_default());

    let mut out = String::new();
    if name.is_none() {
        let _ = writeln!(out, "{}", style.bold(&text::clean(&facts.project.key())));
    }
    for part in parts.iter().filter(|part| name.is_none_or(|name| part.name == name)) {
        heading(&mut out, part.name, style);
        match name {
            Some(_) => list_most(&mut out, part, MOST, ". `sidestack insights FILE` has those of a file."),
            None => list_most(&mut out, part, FIRST, &format!(": sidestack insights {}", part.name)),
        }
    }
    if name.is_none_or(|name| parts.iter().all(|part| part.name != name)) {
        for note in missing(name, modules.err(), history.err()) {
            let _ = writeln!(out, "\n{note}");
        }
    }
    out.trim_start().into()
}

/// Why the part that was asked for isn't there, or any of them. `modules` and `history` say why those have none.
fn missing(name: Option<&str>, modules: Option<String>, history: Option<String>) -> Vec<String> {
    let same = || "Each module is a file here, so the list `coupling` says the same.".into();
    match name {
        None => modules.into_iter().chain(history).collect(),
        Some("pairs") => vec![modules.or(history).unwrap_or_else(same)],
        Some("loops" | "rules" | "links" | "reach") => modules.into_iter().collect(),
        Some(_) => history.into_iter().collect(),
    }
}

/// The first lines of a part. If there are more, says how many, and `rest`: where they are.
fn list_most(out: &mut String, part: &Part, most: usize, rest: &str) {
    list(out, &part.conclusion, part.lines.iter().take(most));
    let more = part.lines.len().saturating_sub(most);
    if more > 0 {
        let _ = writeln!(out, "{more} more{rest}");
    }
}

fn list<'a>(out: &mut String, conclusion: &str, lines: impl IntoIterator<Item = &'a String>) {
    let _ = writeln!(out, "{}", text::clean(conclusion));
    for line in lines {
        let _ = writeln!(out, "- {}", text::clean(line));
    }
}

/// What something comes to, and how it was before.
fn with_trend(read: &Insights, measure: Measure, conclusion: String) -> String {
    let trend = read.trend(measure).map(|trend| format!(" {}", words::trend(&trend))).unwrap_or_default();
    conclusion + &trend
}

/// What the code tells as it is now.
fn code(read: &Insights) -> Vec<Part> {
    let largest = read.largest.iter().map(|(path, count)| format!("{path}, {}", lines(*count)));
    let functions = |places: &[Place]| places.iter().map(place).collect();
    let errors =
        read.ignored.iter().flatten().map(|(path, spot)| format!("{path}:{} {}", spot.line, spot.text));
    let part = |name, conclusion: String, measure, lines| Part {
        name,
        conclusion: with_trend(read, measure, conclusion),
        lines,
    };
    vec![
        part("size", words::size(read), Measure::Lines, largest.collect()),
        part("length", words::length(read), Measure::Long, functions(&read.longest)),
        part("complexity", words::complexity(read), Measure::Complex, functions(&read.most_complex)),
        part("cognitive", words::cognitive(read), Measure::Hard, functions(&read.hardest)),
        part("duplicates", words::copies(read), Measure::Copied, read.copies.iter().map(copied).collect()),
        part("errors", words::ignored(read), Measure::Ignored, errors.collect()),
    ]
}

/// What the commits tell.
fn work(history: &History) -> Vec<Part> {
    let hotspots = history.hotspots.iter();
    let hotspots = hotspots.map(|(at, changes)| format!("{}, changed {}", place(at), times(*changes)));
    let churn = history.rewritten.iter().map(|file| {
        let (replaced, changes) = (lines(file.replaced), count(file.changes, "change"));
        format!("{}, {replaced} replaced in {changes}, has {} now", file.path, number(file.length))
    });
    let fixes = history.fixed.iter().map(|(path, fixes)| {
        format!("{path}, {} fixes, the latest {} {}", fixes.len(), fixes[0].hash, fixes[0].subject)
    });
    let coupling = history.coupled.iter().map(|pair| {
        let apart = if pair.is_apart() { ", in different folders" } else { "" };
        format!("{} + {}, {}{apart}", pair.paths[0], pair.paths[1], together(pair))
    });
    let worked = history.spans.iter().rev().filter(|span| span.commits > 0);
    let focus = worked.map(|span| {
        let (when, commits) = (spell(span.from, history.step), count(span.commits, "commit"));
        let spread = files(span.spread.round() as usize);
        format!("{when}: {commits} changed {}, spread over about {spread}", files(span.files))
    });
    vec![
        Part { name: "hotspots", conclusion: words::hotspots(history), lines: hotspots.collect() },
        Part { name: "churn", conclusion: words::churn(&history.rewritten), lines: churn.collect() },
        Part { name: "fixes", conclusion: words::fixes(history), lines: fixes.collect() },
        Part { name: "coupling", conclusion: words::coupling(&history.coupled), lines: coupling.collect() },
        Part { name: "focus", conclusion: words::focus(history), lines: focus.collect() },
    ]
}

/// A function as `path:line`, which most tools can open.
fn place(place: &Place) -> String {
    format!("{}:{} {}", place.path, place.function.line, function(&place.function))
}

fn function(function: &Function) -> String {
    let Function { name, complexity, cognitive, .. } = function;
    format!("{name}, {}, complexity {complexity}, cognitive {cognitive}", lines(function.lines))
}

fn copied(copy: &Copied) -> String {
    let place = |CopyPlace { path, line, function }: &CopyPlace| match function {
        Some(function) => format!("{path}:{line} {function}"),
        None => format!("{path}:{line}"),
    };
    let places: Vec<String> = copy.places.iter().take(FIRST).map(place).collect();
    let more = match copy.places.len().saturating_sub(FIRST) {
        0 => String::new(),
        more => format!(" + {more} more"),
    };
    format!("{}: {}{more}", words::copied(copy), places.join(" + "))
}

/// How often two files changed at once, of all their changes.
fn together(pair: &Coupled) -> String {
    share_of_changes(pair.together, pair.share)
}

fn share_of_changes(together: usize, share: f32) -> String {
    format!("together {}, {:.0} % of their changes", times(together), share * 100.0)
}

fn file(single: &Single, style: &Style) -> String {
    let Single { file, past, .. } = single;
    let mut out = String::new();
    let _ = writeln!(out, "{}", style.bold(&text::clean(&file.path)));
    let tests = if file.tests > 0 { format!(", {} of tests", lines(file.tests)) } else { String::new() };
    let _ = writeln!(out, "{} of code{tests}", lines(file.lines));
    if let Some(Past { churn, .. }) = past {
        let (changes, replaced) = (times(churn.changes), lines(churn.replaced));
        let length = lines(churn.length);
        let _ =
            writeln!(out, "changed {changes}, {replaced} replaced; {length} long with comments and tests");
    }
    let past = past.as_ref().map(|past| before(&file.path, past)).unwrap_or_default();
    for part in now(single).iter().chain(&past) {
        heading(&mut out, part.name, style);
        list(&mut out, &part.conclusion, &part.lines);
    }
    out
}

/// What the code of one file tells as it is now. Only what there is.
fn now(Single { file, changes, copies, modules, module, .. }: &Single) -> Vec<Part> {
    let mut parts = Vec::new();
    if !file.functions.is_empty() {
        parts.push(functions(&file.functions, changes));
    }
    if !copies.is_empty() {
        let conclusion = "Code that is there more than once.".into();
        parts.push(Part { name: "duplicates", conclusion, lines: copies.iter().map(copied).collect() });
    }
    let errors: Vec<String> =
        file.ignored.iter().flatten().map(|spot| format!("line {}: {}", spot.line, spot.text)).collect();
    if !errors.is_empty() {
        let conclusion = "Places that go on after an error without a word.".into();
        parts.push(Part { name: "errors", conclusion, lines: errors });
    }
    parts.extend(module.map(|at| architecture::of_file(modules, &modules.all[at], at)));
    parts
}

/// The functions of a file that aren't small, the longest first, with how often each was changed.
fn functions(all: &[Function], changes: &[usize]) -> Part {
    let is_large = |f: &Function| {
        class(f.lines, LENGTHS) + class(f.complexity, COMPLEXITIES) + class(f.cognitive, COGNITIVE) > 0
    };
    let mut large: Vec<_> = all.iter().zip(changes).filter(|(f, _)| is_large(f)).collect();
    large.sort_by_key(|(function, _)| std::cmp::Reverse(function.lines));
    let conclusion = format!(
        "{} with more than {} lines or a complexity of either kind above {}, and {} smaller.",
        large.len(),
        LENGTHS[0],
        COMPLEXITIES[0],
        all.len() - large.len()
    );
    let changed = |n: usize| if n > 0 { format!(", changed {}", times(n)) } else { String::new() };
    let lines = large.iter().map(|(f, n)| format!("line {}: {}{}", f.line, function(f), changed(**n)));
    Part { name: "functions", conclusion, lines: lines.collect() }
}

/// What the commits tell about one file. Only what there is.
fn before(path: &str, Past { fixes, coupled, .. }: &Past) -> Vec<Part> {
    let mut parts = Vec::new();
    if !fixes.is_empty() {
        let conclusion = "Commits that fixed a bug here, newest first.".into();
        let fixes = fixes.iter().map(|fix| format!("{} {}", fix.hash, fix.subject));
        parts.push(Part { name: "fixes", conclusion, lines: fixes.collect() });
    }
    if !coupled.is_empty() {
        let conclusion = "Files that often change in the same commits.".into();
        let other = |pair: &Coupled| pair.paths.iter().find(|other| **other != path).cloned();
        let others = coupled.iter().filter_map(|pair| Some(format!("{}, {}", other(pair)?, together(pair))));
        parts.push(Part { name: "coupling", conclusion, lines: others.collect() });
    }
    parts
}
