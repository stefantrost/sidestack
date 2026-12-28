//! What `sidestack gate` refuses: functions over a limit, modules that need each other, broken rules, and keys or tokens.
//! In a project as it is, or in the next commit. Why it works this way is in `docs/decisions.md`, numbers 53, 59, 60
//! and 68.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use code_metrics::{File, Function};

use crate::architecture::{Architecture, Before, Breach};
use crate::blobs::{self, Blobs};
use crate::docs::Doc;
use crate::facts::Facts;
use crate::git;
use crate::insights::{Code, Place, code, place};
use crate::scope::{COGNITIVE, COMPLEXITIES, LENGTHS};
use crate::security::secrets::Leak;

/// The most lines and the highest complexities that pass. Above them, the insights show a function in yellow.
pub const MAX_LINES: usize = LENGTHS[1];
pub const MAX_COMPLEXITY: usize = COMPLEXITIES[1];
pub const MAX_COGNITIVE: usize = COGNITIVE[1];

/// What it finds wrong.
#[derive(Default)]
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
    /// Keys and tokens in files.
    pub secrets: Vec<Leak>,
}

impl Gate {
    pub fn is_passed(&self) -> bool {
        self.is_good_code() && self.secrets.is_empty()
    }

    pub fn is_good_code(&self) -> bool {
        self.over.is_empty() && self.loops.is_empty() && self.breaches.is_empty()
    }
}

/// Measures the code as it is now. Of the history, only the last commit counts. Looks for no secrets, like [`staged`].
pub(crate) fn read(facts: &Facts) -> Result<Gate> {
    let Code { files, manifests } = code(facts)?;
    let architecture = Architecture::new(&files, &manifests, &facts.docs);
    // Without changes, it can't be worse than at the last commit.
    let is_same = facts.git.as_ref().is_some_and(|git| git.changed.is_empty() && !git.commits.is_empty());
    // A rule has to hold everywhere.
    let before = if is_same { Before::new(&files, &manifests, &[]) } else { at_last_commit(facts)? };
    let (loops, breaches) = (architecture.new_loops(&before), architecture.new_breaches(&before));
    let functions = files.iter().map(|file| file.functions.len()).sum();
    Ok(Gate { functions, over: over(&files), architecture, loops, breaches, secrets: Vec::new() })
}

fn at_last_commit(facts: &Facts) -> Result<Before> {
    if facts.git.as_ref().is_none_or(|git| git.commits.is_empty()) {
        return Ok(Before::default());
    }
    let dir = &facts.project.path;
    let trees = [blobs::tree(dir, "HEAD")?];
    let code = Blobs::of(&trees).read(dir)?;
    let (files, manifests) = code.of(&trees[0]);
    Ok(Before::new(&files, &manifests, &[]))
}

/// Measures what the next commit in the repository `dir` will have, whatever is on disk. Finds only what that makes
/// worse: nobody can clean up all old code before their next commit. `docs` have the rules.
pub(crate) fn staged(dir: &Path, docs: &[Doc]) -> Result<Gate> {
    let parents = git::parents(dir);
    let mut trees = vec![blobs::staged(dir)?];
    for commit in parents {
        trees.push(blobs::tree(dir, commit)?);
    }
    if trees[1..].contains(&trees[0]) {
        return Ok(Gate::default());
    }
    let code = Blobs::of(&trees).read(dir)?;
    let (files, manifests) = code.of(&trees[0]);
    let architecture = Architecture::new(&files, &manifests, docs);
    let mut over = over(&files);
    let mut before = Before::default();
    for tree in &trees[1..] {
        let (old, manifests) = code.of(tree);
        before.add(Before::new(&old, &manifests, &architecture.rules));
        let past = Past::new(&old, &files);
        over.retain(|place| past.is_worse(place));
    }
    let (loops, breaches) = (architecture.new_loops(&before), architecture.new_breaches(&before));
    let functions = files.iter().map(|file| file.functions.len()).sum();
    Ok(Gate { functions, over, architecture, loops, breaches, secrets: Vec::new() })
}

/// What counts of a function, each with its limit.
fn measures(function: &Function) -> [(usize, usize); 3] {
    let Function { lines, complexity, cognitive, .. } = *function;
    [(lines, MAX_LINES), (complexity, MAX_COMPLEXITY), (cognitive, MAX_COGNITIVE)]
}

/// See [`Gate::over`].
fn over<F: Borrow<File>>(files: &[F]) -> Vec<Place> {
    // Above 1 for one that is over a limit.
    let share = |f: &Function| {
        measures(f).into_iter().map(|(value, limit)| value as f32 / limit as f32).fold(0.0, f32::max)
    };
    let all = files.iter().map(Borrow::borrow);
    let all = all.flat_map(|file| file.functions.iter().map(move |f| (file, f, share(f))));
    let mut over: Vec<_> = all.filter(|(.., share)| *share > 1.0).collect();
    over.sort_by(|(.., a), (.., b)| b.total_cmp(a));
    over.into_iter().map(|(file, function, _)| place(file, function)).collect()
}

/// The functions there were before.
struct Past<'a> {
    /// By the path of their file and their name. Some languages allow several with the same.
    all: HashMap<(&'a str, &'a str), Vec<&'a Function>>,
    /// Those that aren't in their file anymore. They may have been moved, or got another name.
    gone: Vec<&'a Function>,
}

impl<'a> Past<'a> {
    fn new(before: &[&'a File], now: &[&'a File]) -> Past<'a> {
        let (all, now) = (by_name(before), by_name(now));
        let gone = all.iter().filter(|(key, _)| !now.contains_key(*key)).flat_map(|(_, gone)| gone.clone());
        Past { gone: gone.collect(), all }
    }

    /// Whether a function over a limit is new, or further over one than it was.
    fn is_worse(&self, Place { path, function }: &Place) -> bool {
        let values = |function: &Function| measures(function).map(|(value, _)| value);
        let same = self.all.get(&(&**path, &*function.name)).into_iter().flatten();
        let is_moved = |old: &&&Function| old.name == function.name || values(old) == values(function);
        let was_as_bad = |old: &&Function| {
            let mut both = measures(old).into_iter().zip(values(function));
            both.all(|((old, limit), new)| new <= limit.max(old))
        };
        !same.chain(self.gone.iter().filter(is_moved)).any(was_as_bad)
    }
}

fn by_name<'a>(files: &[&'a File]) -> HashMap<(&'a str, &'a str), Vec<&'a Function>> {
    let mut all: HashMap<_, Vec<_>> = HashMap::new();
    for file in files {
        for function in &file.functions {
            all.entry((&*file.path, &*function.name)).or_default().push(function);
        }
    }
    all
}
