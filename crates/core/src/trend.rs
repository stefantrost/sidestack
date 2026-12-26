//! How the code became what it is: some numbers of the insights, for earlier versions too. Why it works this way
//! is in `docs/decisions.md`, number 55.

use std::collections::HashMap;

use anyhow::Result;
use code_metrics::File;
use jiff::Timestamp;

use crate::facts::Facts;
use crate::git::{self, Blob, Version};
use crate::insights::{CHANGES, COGNITIVE, COMPLEXITIES, Insights, LARGE, LENGTHS, class, is_code, since};
use crate::parallel;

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
}

impl Measure {
    /// A smaller difference is by chance: one function more or less makes it.
    fn step(self) -> f32 {
        match self {
            Measure::Lines => 1.0,
            Measure::Long | Measure::Complex | Measure::Hard => 0.03,
            Measure::Copied => 0.01,
            Measure::Ignored => 0.5,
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

impl Insights {
    /// `None` when there is too little to compare with.
    pub fn trend(&self, measure: Measure) -> Option<Trend> {
        // Shares of very little code jump up and down.
        let versions = self.earlier.versions.iter().filter(|(_, then)| then.lines * 5 > self.now.lines);
        let past: Vec<_> = versions.filter_map(|(time, then)| Some((*time, then.get(measure)?))).collect();
        (past.len() > 1).then_some(Trend { measure, past, now: self.now.get(measure)? })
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
    let trees = parallel::map(&versions, |version| {
        let mut files = git::tree(dir, &version.hash)?;
        files.retain(|file| is_code(&file.path) && !code_metrics::is_test(&file.path) && file.size <= LARGE);
        Ok(files)
    })?;
    Ok(Earlier { head, versions: measure(dir, &versions, &trees)? })
}

fn measure(
    dir: &std::path::Path,
    versions: &[&Version],
    trees: &[Vec<Blob>],
) -> Result<Vec<(Timestamp, Numbers)>> {
    // Most files are the same in several versions.
    let mut known: HashMap<&Blob, usize> = HashMap::new();
    let mut blobs: Vec<&Blob> = Vec::new();
    for blob in trees.iter().flatten() {
        known.entry(blob).or_insert_with(|| {
            blobs.push(blob);
            blobs.len() - 1
        });
    }
    if blobs.iter().map(|blob| blob.size).sum::<u64>() > MOST {
        return Ok(Vec::new());
    }
    let texts = git::contents(dir, &blobs.iter().map(|blob| &*blob.hash).collect::<Vec<_>>())?;
    let blobs: Vec<_> = blobs.into_iter().zip(texts).collect();
    let files = parallel::map(&blobs, |(blob, text)| {
        Ok(text.as_ref().map(|text| code_metrics::read(&blob.path, text)).transpose()?.flatten())
    })?;
    let versions: Vec<_> = versions.iter().zip(trees).collect();
    parallel::map(&versions, |(version, tree)| {
        let files: Vec<&File> = tree.iter().filter_map(|blob| files[known[blob]].as_ref()).collect();
        let copied = code_metrics::copies(&files).0;
        Ok((version.time, Numbers::new(files, copied)))
    })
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
        assert_eq!(Numbers::default().get(Measure::Ignored), None);
    }

    #[test]
    fn versions_are_spread_from_the_first_to_the_last() {
        let all: Vec<usize> = (0..100).collect();
        assert_eq!(spread(&all, 4), [&0, &33, &66, &99]);
        assert_eq!(spread(&all[..4], 4), [&0, &1, &2, &3]);
    }
}
