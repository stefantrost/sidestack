//! How the code became what it is: some numbers of the insights, for earlier versions too. Why it works this way
//! is in `docs/decisions.md`, number 55.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use code_metrics::{File, Manifest};
use jiff::Timestamp;

use crate::architecture::Shape;
use crate::facts::Facts;
use crate::git::{self, Blob};
use crate::parallel;
use crate::scope::{CHANGES, COGNITIVE, COMPLEXITIES, LARGE, LENGTHS, class, is_code, is_manifest, since};

/// How many earlier versions are measured, spread evenly over the commits that changed code.
const VERSIONS: usize = 15;
/// More code than that, in bytes, would take longer than one wants to wait.
const MOST: u64 = 40 << 20;

/// The code as a whole, without tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Numbers {
    /// Lines of code, without empty ones and comments.
    pub lines: usize,
    /// How much of it is in functions of each class of [`LENGTHS`], in lines.
    pub lengths: [usize; 4],
    pub complexities: [usize; 4],
    pub cognitive: [usize; 4],
    /// Lines that are exactly the same somewhere else.
    pub copied: usize,
    /// How many errors are ignored. `None` when that isn't known for any of the languages.
    pub ignored: Option<usize>,
    pub shape: Shape,
}

impl Numbers {
    /// `copied` comes from [`code_metrics::copies`].
    pub(crate) fn new<'a>(files: impl IntoIterator<Item = &'a File>, copied: usize) -> Numbers {
        let mut numbers = Numbers { copied, ..Numbers::default() };
        for file in files {
            numbers.lines += file.lines;
            for function in &file.functions {
                numbers.lengths[class(function.lines, LENGTHS)] += function.lines;
                numbers.complexities[class(function.complexity, COMPLEXITIES)] += function.lines;
                numbers.cognitive[class(function.cognitive, COGNITIVE)] += function.lines;
            }
            if let Some(ignored) = &file.ignored {
                *numbers.ignored.get_or_insert_default() += ignored.len();
            }
        }
        numbers
    }

    /// `None` when there is nothing that could have it.
    fn get(&self, measure: Measure) -> Option<f32> {
        let share = |part: usize, all: usize| (all > 0).then(|| part as f32 / all as f32);
        // How much is in the upper two classes.
        let above = |classes: &[usize; 4]| share(classes[2] + classes[3], classes.iter().sum());
        match measure {
            Measure::Lines => Some(self.lines as f32),
            Measure::Long => above(&self.lengths),
            Measure::Complex => above(&self.complexities),
            Measure::Hard => above(&self.cognitive),
            Measure::Copied => share(self.copied, self.lines),
            Measure::Ignored => share(self.ignored? * 1000, self.lines),
            Measure::Looped => share(self.shape.looped, self.shape.modules),
            Measure::Linked => share(self.shape.links, self.shape.counted),
            Measure::Reach => share(self.shape.reached, self.shape.reachable),
        }
    }
}

/// What can be compared with earlier. Except for the first, less is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    Lines,
    /// These three are how much of the code in functions is in long ones, in complex ones, and in those that are
    /// hard to follow.
    Long,
    Complex,
    Hard,
    /// How much of all code is there more than once.
    Copied,
    /// How many errors are ignored in 1,000 lines.
    Ignored,
    /// How much of all modules is in a loop.
    Looped,
    /// How many others a module uses on average.
    Linked,
    /// How much of its package a change to a module can reach on average.
    Reach,
}

impl Measure {
    /// A smaller difference is by chance: one function more or less makes it.
    fn step(self) -> f32 {
        match self {
            Measure::Lines => 1.0,
            Measure::Long | Measure::Complex | Measure::Hard | Measure::Looped | Measure::Reach => 0.03,
            Measure::Copied => 0.01,
            Measure::Ignored => 0.5,
            Measure::Linked => 0.3,
        }
    }
}

/// Earlier versions of the code. They stay the same until there is a new commit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Earlier {
    /// The commit they go back from.
    head: String,
    /// Oldest first.
    versions: Vec<(Timestamp, Numbers)>,
}

/// One number over time.
#[derive(Debug, Clone, PartialEq)]
pub struct Trend {
    pub measure: Measure,
    /// Of each version, oldest first.
    pub past: Vec<(Timestamp, f32)>,
    pub now: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Better,
    Worse,
    /// Also for [`Measure::Lines`], where neither more nor less is better.
    Neither,
}

impl Trend {
    /// The value it began with.
    pub fn first(&self) -> (Timestamp, f32) {
        self.past[0]
    }

    /// Whether it hardly changed from the first version to now.
    pub fn is_same(&self) -> bool {
        (self.now - self.first().1).abs() < self.measure.step()
    }

    pub fn change(&self) -> Change {
        match self.measure {
            Measure::Lines => Change::Neither,
            _ if self.is_same() => Change::Neither,
            _ if self.now < self.first().1 => Change::Better,
            _ => Change::Worse,
        }
    }
}

impl Earlier {
    /// How a number got from the first version to what it is `now`. `None` when there is too little to compare
    /// with.
    pub(crate) fn trend(&self, now: &Numbers, measure: Measure) -> Option<Trend> {
        // Shares of very little code jump up and down.
        let versions = self.versions.iter().filter(|(_, then)| then.lines * 5 > now.lines);
        let past: Vec<_> = versions.filter_map(|(time, then)| Some((*time, then.get(measure)?))).collect();
        (past.len() > 1).then_some(Trend { measure, past, now: now.get(measure)? })
    }
}

/// Measures earlier versions of the last year. `known` is what this returned before for the same project, if it did.
pub(crate) fn read(facts: &Facts, known: Option<&Earlier>) -> Result<Earlier> {
    let Some(since) = since(facts)? else { return Ok(Earlier::default()) };
    let dir = &facts.project.path;
    let mut versions = git::versions(dir, since)?;
    let head = versions.first().map(|version| version.hash.clone()).unwrap_or_default();
    if let Some(known) = known.filter(|known| known.head == head) {
        return Ok(known.clone());
    }
    versions.retain(|version| version.paths.iter().any(|path| is_code(path)));
    // With fewer, the history says nothing yet. The newest one is how the code is now, more or less.
    if versions.len() < CHANGES {
        return Ok(Earlier { head, versions: Vec::new() });
    }
    versions.remove(0);
    versions.reverse();
    let versions = spread(&versions, VERSIONS);
    let trees = parallel::map(&versions, |version| tree(dir, &version.hash))?;
    let blobs = Blobs::of(&trees);
    if blobs.all.iter().map(|blob| blob.size).sum::<u64>() > MOST {
        return Ok(Earlier { head, versions: Vec::new() });
    }
    let code = blobs.read(dir)?;
    let versions: Vec<_> = versions.iter().zip(&trees).collect();
    let versions = parallel::map(&versions, |(version, tree)| {
        let (files, manifests) = code.of(tree);
        let shape = Shape::new(&code_metrics::links(&files, &manifests).modules());
        let copied = code_metrics::copies(&files).0;
        Ok((version.time, Numbers { shape, ..Numbers::new(files, copied) }))
    })?;
    Ok(Earlier { head, versions })
}

/// What `look` finds in the code as of the last commit. `None` when there is no commit yet.
pub(crate) fn at_last_commit<T>(
    facts: &Facts,
    look: impl FnOnce(&[&File], &[&Manifest]) -> T,
) -> Result<Option<T>> {
    if facts.git.as_ref().is_none_or(|git| git.commits.is_empty()) {
        return Ok(None);
    }
    let dir = &facts.project.path;
    let trees = [tree(dir, "HEAD")?];
    let code = Blobs::of(&trees).read(dir)?;
    let (files, manifests) = code.of(&trees[0]);
    Ok(Some(look(&files, &manifests)))
}

/// The files of a commit that say something about the code, without tests.
fn tree(dir: &Path, commit: &str) -> Result<Vec<Blob>> {
    let mut files = git::tree(dir, commit)?;
    files.retain(|Blob { path, size, .. }| {
        (is_code(path) || is_manifest(path)) && !code_metrics::is_test(path) && *size <= LARGE
    });
    Ok(files)
}

/// The files of several versions. Most are the same in some of them, and there only once.
struct Blobs<'a> {
    all: Vec<&'a Blob>,
    known: HashMap<&'a Blob, usize>,
}

/// What is in them, in the same order.
struct Code<'a> {
    known: HashMap<&'a Blob, usize>,
    files: Vec<Option<File>>,
    manifests: Vec<Option<Manifest>>,
}

impl<'a> Blobs<'a> {
    fn of(trees: &'a [Vec<Blob>]) -> Blobs<'a> {
        let (mut all, mut known) = (Vec::new(), HashMap::new());
        for blob in trees.iter().flatten() {
            known.entry(blob).or_insert_with(|| {
                all.push(blob);
                all.len() - 1
            });
        }
        Blobs { all, known }
    }

    fn read(self, dir: &Path) -> Result<Code<'a>> {
        let texts = git::contents(dir, &self.all.iter().map(|blob| &*blob.hash).collect::<Vec<_>>())?;
        let blobs: Vec<_> = self.all.into_iter().zip(texts).collect();
        let files = parallel::map(&blobs, |(blob, text)| {
            Ok(text.as_ref().map(|text| code_metrics::read(&blob.path, text)).transpose()?.flatten())
        })?;
        let manifest = |(blob, text): (&Blob, Option<String>)| {
            Some(Manifest { path: blob.path.clone(), text: text.filter(|_| is_manifest(&blob.path))? })
        };
        Ok(Code { known: self.known, files, manifests: blobs.into_iter().map(manifest).collect() })
    }
}

impl Code<'_> {
    fn of(&self, tree: &[Blob]) -> (Vec<&File>, Vec<&Manifest>) {
        let places = || tree.iter().map(|blob| self.known[blob]);
        let files = places().filter_map(|at| self.files[at].as_ref()).collect();
        (files, places().filter_map(|at| self.manifests[at].as_ref()).collect())
    }
}

/// At most this many of them, with about as many left out between any two, the first and the last among them.
fn spread<T>(all: &[T], most: usize) -> Vec<&T> {
    if all.len() <= most {
        return all.iter().collect();
    }
    (0..most).map(|i| &all[i * (all.len() - 1) / (most - 1)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trend(measure: Measure, first: f32, now: f32) -> Trend {
        let past = vec![(Timestamp::UNIX_EPOCH, first), (Timestamp::UNIX_EPOCH, 0.9)];
        Trend { measure, past, now }
    }

    #[test]
    fn less_is_better_except_for_the_size_and_a_small_difference_is_none() {
        let change = |measure, first, now| trend(measure, first, now).change();
        assert_eq!(change(Measure::Hard, 0.2, 0.1), Change::Better);
        assert_eq!(change(Measure::Hard, 0.1, 0.2), Change::Worse);
        assert_eq!(change(Measure::Hard, 0.10, 0.12), Change::Neither);
        assert_eq!(change(Measure::Copied, 0.10, 0.12), Change::Worse);
        assert_eq!(change(Measure::Ignored, 2.0, 1.0), Change::Better);
        assert_eq!(change(Measure::Lines, 100.0, 900.0), Change::Neither);
        assert!(!trend(Measure::Lines, 100.0, 101.0).is_same());
    }

    #[test]
    fn numbers_are_shares_of_what_could_have_them() {
        let numbers = Numbers {
            lines: 2000,
            lengths: [10, 20, 30, 40],
            copied: 500,
            ignored: Some(3),
            ..Numbers::default()
        };
        assert_eq!(numbers.get(Measure::Long), Some(0.7));
        assert_eq!(numbers.get(Measure::Copied), Some(0.25));
        assert_eq!(numbers.get(Measure::Ignored), Some(1.5));
        assert_eq!(numbers.get(Measure::Hard), None, "without functions");
        assert_eq!(numbers.get(Measure::Looped), None, "without modules");
        let shape = Shape { modules: 8, looped: 2, counted: 5, links: 14, reached: 10, reachable: 25 };
        let numbers = Numbers { shape, ..numbers };
        let shares = [Measure::Looped, Measure::Linked, Measure::Reach].map(|measure| numbers.get(measure));
        assert_eq!(shares, [Some(0.25), Some(2.8), Some(0.4)]);
        assert_eq!(Numbers::default().get(Measure::Ignored), None);
    }

    #[test]
    fn versions_are_spread_from_the_first_to_the_last() {
        let all: Vec<usize> = (0..100).collect();
        assert_eq!(spread(&all, 4), [&0, &33, &66, &99]);
        assert_eq!(spread(&all[..4], 4), [&0, &1, &2, &3]);
    }
}
