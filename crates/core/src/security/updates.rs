//! Which updates of a project's packages close known holes, the most urgent first. A single old package can have dozens of
//! holes, but takes one update.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use jiff::Timestamp;

use super::download::Sources;
use super::lists::{FRESH, Known, Lists};
use super::packages::{self, Ecosystem, Package};
use super::versions::Version;
use crate::facts::Facts;
use crate::git;

/// A hole that nobody has rated comes before those that are rated as less likely to be used than this.
const UNRATED: f32 = 0.01;

#[derive(Debug, Default, PartialEq)]
pub struct Updates {
    /// The most urgent first.
    pub all: Vec<Update>,
    /// Packages whose authors have stopped working on them.
    pub unmaintained: Vec<Package>,
    /// How many packages there are, and from where.
    pub packages: usize,
    pub ecosystems: Vec<Ecosystem>,
    /// When the oldest of the lists needed was brought up to date. `None` when one is missing. Then nothing else is known.
    pub time: Option<Timestamp>,
    /// Whether none of the commits is the user's. Then it is up to others to update.
    pub is_foreign: bool,
}

/// A package with known holes.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub package: Package,
    /// The first version without any that is known, or else with the fewest. `None` when no version closes one.
    pub to: Option<String>,
    /// How many holes are left then.
    pub left: usize,
    /// The most urgent first.
    pub holes: Vec<Hole>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hole {
    /// Its name in the list that has more about it.
    pub id: String,
    /// The CVE, when it has one.
    pub cve: Option<String>,
    pub summary: String,
    pub urgency: Urgency,
}

/// How much a hole matters, the most urgent last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    /// In thousandths, from 0 to 1000: how likely attackers use it in the next 30 days. `None` when nobody has rated it.
    Rated(Option<u16>),
    /// Attackers are known to use it.
    Exploited,
    /// The package itself is an attack.
    Malicious,
}

impl Urgency {
    fn rank(self) -> (u8, u16) {
        match self {
            Urgency::Rated(likelihood) => (0, likelihood.unwrap_or((UNRATED * 1000.0) as u16)),
            Urgency::Exploited => (1, 0),
            Urgency::Malicious => (2, 0),
        }
    }

    /// Whether it can't wait.
    pub fn is_urgent(self) -> bool {
        self.rank().0 > 0
    }
}

impl Update {
    pub fn urgency(&self) -> Urgency {
        self.holes.first().map_or(Urgency::Rated(None), |hole| hole.urgency)
    }
}

impl Updates {
    /// Whether a list about its packages is missing or from another day.
    pub fn is_outdated(&self, now: Timestamp) -> bool {
        let is_old = |time: Timestamp| now.as_second() - time.as_second() >= FRESH;
        !self.ecosystems.is_empty() && self.time.is_none_or(is_old)
    }

    /// How many can't wait.
    pub fn urgent(&self) -> usize {
        self.all.iter().filter(|update| update.urgency().is_urgent()).count()
    }
}

/// Uses the lists as they are in the data folder.
pub(crate) fn read(data: &Path, facts: &Facts) -> Result<Updates> {
    // The lists only have what is where most packages are.
    let mut packages = packages::read(facts)?.all;
    packages.retain(|package| package.from.is_none());
    let ecosystems: BTreeSet<Ecosystem> = packages.iter().map(|package| package.ecosystem).collect();
    let ecosystems: Vec<Ecosystem> = ecosystems.into_iter().collect();
    let mut updates = Updates { packages: packages.len(), ecosystems, ..Updates::default() };
    let Some(lists) = Lists::open(data, false)? else { return Ok(updates) };
    updates.time = lists.time(&updates.ecosystems)?;
    if updates.time.is_none() {
        return Ok(updates);
    }
    updates.is_foreign = facts.git.is_some() && !git::has_own_commits(&facts.project.path)?;
    for package in packages {
        let known = lists.holes(package.ecosystem, &package.name)?;
        let (notices, known): (Vec<_>, Vec<_>) =
            known.into_iter().partition(|(_, known)| known.notice.is_some());
        let is_unmaintained = |known: &Known| known.notice.as_deref() == Some("unmaintained");
        if notices.iter().any(|(_, known)| is_unmaintained(known) && known.affects(&package.version)) {
            updates.unmaintained.push(package.clone());
        }
        updates.all.extend(update(&lists, package, &known)?);
    }
    updates.all.sort_by_key(|update| (Reverse(update.urgency().rank()), Reverse(update.holes.len())));
    Ok(updates)
}

pub(crate) fn refresh(data: &Path, sources: &Sources, ecosystems: &[Ecosystem]) -> Result<()> {
    let mut lists = Lists::open(data, true)?.context("there is no database")?;
    lists.refresh(sources, ecosystems, Timestamp::now())
}

/// `None` when this version of the package has no known hole. `known` has those of all versions.
fn update(lists: &Lists, package: Package, known: &[(String, Known)]) -> Result<Option<Update>> {
    let here: Vec<&(String, Known)> =
        known.iter().filter(|(_, known)| known.affects(&package.version)).collect();
    if here.is_empty() {
        return Ok(None);
    }
    let mut holes = Vec::new();
    for same in merged(&here) {
        holes.push(hole(lists, &same)?);
    }
    holes.sort_by_key(|hole| Reverse(hole.urgency.rank()));
    let (to, left) = closing(&package.version, &here, known).unzip();
    Ok(Some(Update { package, to, left: left.unwrap_or(holes.len()), holes }))
}

/// What the lists have about one hole, with all names for it.
type Same<'a> = (BTreeSet<&'a str>, Vec<&'a (String, Known)>);

/// Several lists can have the same hole. They name each other's names for it.
fn merged<'a>(all: &[&'a (String, Known)]) -> Vec<Vec<&'a (String, Known)>> {
    let names = |(id, known): &'a (String, Known)| known.names.iter().chain([id]).map(String::as_str);
    let mut groups: Vec<Same> = Vec::new();
    for one in all {
        let mut group: Same = (names(one).collect(), vec![*one]);
        // This one can be what several have in common.
        let own = group.0.clone();
        for (names, same) in groups.extract_if(.., |(names, _)| !names.is_disjoint(&own)) {
            group.0.extend(names);
            group.1.extend(same);
        }
        groups.push(group);
    }
    groups.into_iter().map(|(_, group)| group).collect()
}

/// What the lists say about the same hole.
fn hole(lists: &Lists, same: &[&(String, Known)]) -> Result<Hole> {
    let names: BTreeSet<&str> =
        same.iter().flat_map(|(id, known)| known.names.iter().chain([id]).map(String::as_str)).collect();
    let (exploited, likelihoods) = lists.rated(names.iter().copied())?;
    let highest = likelihoods.values().copied().reduce(f32::max);
    let urgency = if names.iter().any(|name| name.starts_with("MAL-")) {
        Urgency::Malicious
    } else if !exploited.is_empty() {
        Urgency::Exploited
    } else {
        Urgency::Rated(highest.map(|likelihood| (likelihood * 1000.0).round() as u16))
    };
    // Those with a summary say more.
    let (id, _) =
        same.iter().max_by_key(|(_, known)| !known.summary.is_empty()).copied().expect("never empty");
    let summary = same.iter().map(|(_, known)| &known.summary).find(|summary| !summary.is_empty());
    let cve = names.iter().find(|name| name.starts_with("CVE-")).map(|name| (*name).to_owned());
    Ok(Hole { id: id.clone(), cve, summary: summary.cloned().unwrap_or_default(), urgency })
}

/// The first version that has the fewest known holes, out of those that close one, and how many it has.
fn closing(version: &str, here: &[&(String, Known)], known: &[(String, Known)]) -> Option<(String, usize)> {
    let this = Version::new(version);
    let fixed = here.iter().flat_map(|(_, known)| known.spans.iter().filter_map(|span| span.fixed.as_ref()));
    let mut later: Vec<(Version, &String)> =
        fixed.map(|fixed| (Version::new(fixed), fixed)).filter(|(version, _)| *version > this).collect();
    later.sort();
    later.dedup_by(|a, b| a.0 == b.0);
    let counted = later.into_iter().map(|(_, version)| {
        let holes: Vec<&(String, Known)> = known.iter().filter(|(_, known)| known.affects(version)).collect();
        (version.clone(), merged(&holes).len())
    });
    // The first of several with the same number.
    counted.min_by_key(|(_, holes)| *holes)
}

#[cfg(test)]
mod tests {
    use super::super::lists::Span;
    use super::*;

    fn known(id: &str, names: &[&str], from: &str, fixed: Option<&str>) -> (String, Known) {
        let span = Span { from: from.into(), fixed: fixed.map(Into::into), last: None };
        let names = names.iter().map(|name| (*name).to_owned()).collect();
        (id.into(), Known { names, spans: vec![span], ..Known::default() })
    }

    #[test]
    fn the_same_hole_in_several_lists_counts_once() {
        let all = [
            known("GHSA-1", &["CVE-1"], "0", None),
            known("PYSEC-2", &["CVE-2"], "0", None),
            known("PYSEC-1", &["CVE-1", "GHSA-3"], "0", None),
            known("GHSA-3", &["CVE-2"], "0", None),
        ];
        let groups = merged(&all.iter().collect::<Vec<_>>());
        assert_eq!(groups.len(), 1, "the last two join the others");
        assert_eq!(merged(&all[..2].iter().collect::<Vec<_>>()).len(), 2);
    }

    #[test]
    fn an_update_goes_to_the_first_version_without_holes() {
        let all = [
            known("A", &[], "0", Some("1.2.0")),
            known("B", &[], "1.0.0", Some("1.4.0")),
            known("C", &[], "1.4.0", Some("1.4.1")),
            known("D", &[], "2.0.0", None),
        ];
        let to = |version: &str, all: &[(String, Known)]| {
            let here: Vec<_> = all.iter().filter(|(_, known)| known.affects(version)).collect();
            closing(version, &here, all)
        };
        assert_eq!(to("0.9.0", &all), Some(("1.2.0".into(), 1)), "only what closes a hole here is known");
        assert_eq!(to("1.3.0", &all[..2]), Some(("1.4.0".into(), 0)));
        assert_eq!(to("2.1.0", &all), None);
        let open = [known("A", &[], "0", Some("1.2.0")), known("B", &[], "0", None)];
        assert_eq!(to("1.0.0", &open), Some(("1.2.0".into(), 1)));
    }

    #[test]
    fn what_nobody_has_rated_is_not_at_the_end() {
        let all = [Some(3), None, Some(140), Some(12)].map(Urgency::Rated);
        let mut all: Vec<Urgency> = all.into_iter().chain([Urgency::Exploited, Urgency::Malicious]).collect();
        all.sort_by_key(|urgency| Reverse(urgency.rank()));
        let rated = [Some(140), Some(12), None, Some(3)].map(Urgency::Rated);
        assert_eq!(all, [&[Urgency::Malicious, Urgency::Exploited][..], &rated].concat());
    }
}
