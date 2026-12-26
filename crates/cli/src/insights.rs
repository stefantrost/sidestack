//! `sidestack insights`: what the app's Insights tab shows, for agents. They pay for every word, so it begins
//! with the worst of each list and has the rest on request. `sidestack gate` fails by the same measure.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sidestack_core::describe::count;
use sidestack_core::describe::insights::{self as words, files, lines, number, spell, times};
use sidestack_core::insights::{
    COMPLEXITIES, Coupled, Function, Gate, History, Insights, LENGTHS, MAX_COMPLEXITY, MAX_LINES, MOST, Past,
    Place, Single, class,
};
use sidestack_core::{Facts, Sidestack, text};

use crate::render::{Style, heading};

/// Lines of each list before one asks for it.
const FIRST: usize = 5;
/// The parts, by the word that asks for one.
const PARTS: [&str; 8] = ["size", "length", "complexity", "hotspots", "churn", "fixes", "coupling", "focus"];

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
        return Ok(project(&facts, &sidestack.insights(&facts)?, part, style));
    };

    let (facts, path) = find(sidestack, &here, path)?;
    if path == facts.project.path {
        return Ok(project(&facts, &sidestack.insights(&facts)?, None, style));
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

/// Fails when a function in the project of the current folder is too long or too complex, and names those.
pub fn gate(sidestack: &Sidestack) -> Result<String> {
    let Gate { functions, over } = sidestack.gate(&sidestack.facts_at(&here()?)?)?;
    let limits = format!("more than {MAX_LINES} lines or a complexity above {MAX_COMPLEXITY}");
    let all = number(functions);
    if over.is_empty() {
        return Ok(format!("Passed: none of the {all} functions has {limits}.\n"));
    }
    let have = if over.len() == 1 { "has" } else { "have" };
    let mut out = String::new();
    let places: Vec<String> = over.iter().take(MOST).map(place).collect();
    list(&mut out, &format!("{} of the {all} functions {have} {limits}:", number(over.len())), &places);
    if over.len() > MOST {
        let _ = writeln!(out, "{} more.", number(over.len() - MOST));
    }
    bail!("{}", out.trim_end())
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
    let history = words::history(read);
    parts.extend(history.as_ref().map(|history| work(history)).unwrap_or_default());

    let mut out = String::new();
    if name.is_none() {
        let _ = writeln!(out, "{}", style.bold(&text::clean(&facts.project.key())));
    }
    for part in parts.iter().filter(|part| name.is_none_or(|name| part.name == name)) {
        let shown = if name.is_some() { MOST } else { FIRST };
        heading(&mut out, part.name, style);
        list(&mut out, &part.conclusion, part.lines.iter().take(shown));
        match part.lines.len().saturating_sub(shown) {
            0 => {}
            more if name.is_some() => {
                let _ = writeln!(out, "{more} more. `sidestack insights FILE` has those of a file.");
            }
            more => {
                let _ = writeln!(out, "{more} more: sidestack insights {}", part.name);
            }
        }
    }
    let is_missing = name.is_none_or(|name| parts.iter().all(|part| part.name != name));
    if let Err(note) = history
        && is_missing
    {
        let _ = writeln!(out, "\n{note}");
    }
    out.trim_start().into()
}

fn list<'a>(out: &mut String, conclusion: &str, lines: impl IntoIterator<Item = &'a String>) {
    let _ = writeln!(out, "{}", text::clean(conclusion));
    for line in lines {
        let _ = writeln!(out, "- {}", text::clean(line));
    }
}

/// What the code tells as it is now.
fn code(read: &Insights) -> Vec<Part> {
    let largest = read.largest.iter().map(|(path, count)| format!("{path}, {}", lines(*count)));
    let functions = |places: &[Place]| places.iter().map(place).collect();
    vec![
        Part { name: "size", conclusion: words::size(read), lines: largest.collect() },
        Part { name: "length", conclusion: words::length(read), lines: functions(&read.longest) },
        Part {
            name: "complexity",
            conclusion: words::complexity(read),
            lines: functions(&read.most_complex),
        },
    ]
}

/// What the commits tell.
fn work(history: &History) -> Vec<Part> {
    let hotspots = history.hotspots.iter();
    let hotspots = hotspots.map(|(at, changes)| format!("{}, file changed {}", place(at), times(*changes)));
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
    format!("{}, {}, complexity {}", function.name, lines(function.lines), function.complexity)
}

/// How often two files changed at once, of all their changes.
fn together(pair: &Coupled) -> String {
    format!("together {}, {:.0} % of their changes", times(pair.together), pair.share * 100.0)
}

fn file(Single { file, past }: &Single, style: &Style) -> String {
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

    let (small, mut large): (Vec<&Function>, Vec<&Function>) = file
        .functions
        .iter()
        .partition(|f| class(f.lines, LENGTHS) == 0 && class(f.complexity, COMPLEXITIES) == 0);
    large.sort_by_key(|function| std::cmp::Reverse(function.lines));
    if !file.functions.is_empty() {
        heading(&mut out, "functions", style);
        let conclusion = format!(
            "{} with more than {} lines or a complexity above {}, and {} smaller.",
            large.len(),
            LENGTHS[0],
            COMPLEXITIES[0],
            small.len()
        );
        let large: Vec<String> = large.iter().map(|f| format!("line {}: {}", f.line, function(f))).collect();
        list(&mut out, &conclusion, &large);
    }
    let Some(Past { fixes, coupled, .. }) = past else { return out };
    if !fixes.is_empty() {
        heading(&mut out, "fixes", style);
        let fixes: Vec<String> = fixes.iter().map(|fix| format!("{} {}", fix.hash, fix.subject)).collect();
        list(&mut out, "Commits that fixed a bug here, newest first.", &fixes);
    }
    if !coupled.is_empty() {
        heading(&mut out, "coupling", style);
        let other = |pair: &Coupled| pair.paths.iter().find(|path| **path != file.path).cloned();
        let others = coupled.iter().filter_map(|pair| Some(format!("{}, {}", other(pair)?, together(pair))));
        list(&mut out, "Files that often change in the same commits.", &others.collect::<Vec<_>>());
    }
    out
}
