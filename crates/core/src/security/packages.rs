//! The packages a project is built from, by its lockfiles.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::Result;

use super::lockfiles::{
    Locked, Reader, bun, cargo, go, npm, pnpm, python, python_name, reach, requirements, yarn,
};
use crate::docs::is_noise;
use crate::facts::Facts;
use crate::project::Project;

/// Larger ones are none.
const LARGEST: u64 = 64 << 20;

/// Where packages come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ecosystem {
    Rust,
    Npm,
    Python,
    Go,
}

impl Ecosystem {
    pub const ALL: [Ecosystem; 4] = [Ecosystem::Rust, Ecosystem::Npm, Ecosystem::Python, Ecosystem::Go];

    /// What the lists of known holes call it.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Ecosystem::Rust => "crates.io",
            Ecosystem::Npm => "npm",
            Ecosystem::Python => "PyPI",
            Ecosystem::Go => "Go",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::Rust => "Rust",
            Ecosystem::Npm => "npm",
            Ecosystem::Python => "Python",
            Ecosystem::Go => "Go",
        }
    }

    /// About how large its list is in December 2026, in MB. That of npm is nearly all about malicious packages.
    pub fn megabytes(self) -> usize {
        match self {
            Ecosystem::Rust => 4,
            Ecosystem::Npm => 226,
            Ecosystem::Python => 39,
            Ecosystem::Go => 13,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub version: String,
    /// Where it is from, when that isn't where most packages of its ecosystem are, such as a repository.
    pub from: Option<String>,
    /// As the package says it. `None` when that isn't in the files that may be read.
    pub license: Option<String>,
    /// The lockfiles that name it.
    pub files: Vec<String>,
    /// Whether it is only there for work on the project. Not known of Rust and Go.
    pub is_dev: bool,
    /// Whether the project itself asks for it. Others only come with those.
    pub is_asked: bool,
}

/// A project that is built from a package.
pub type Use = (Project, Package);

impl Package {
    /// One of which no lockfile has told anything yet. The first that doesn't say so knows that it isn't only for work.
    fn new(ecosystem: Ecosystem, name: String, version: String) -> Package {
        let (is_dev, is_asked) = (true, false);
        Package { ecosystem, name, version, from: None, license: None, files: Vec::new(), is_dev, is_asked }
    }

    /// Whether this is its name, as far as its ecosystem tells names apart.
    pub(crate) fn is_called(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self.ecosystem == Ecosystem::Python && self.name == python_name(name)
    }
}

/// All packages of a project, each version once, by name. The other lists are by package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Packages {
    pub all: Vec<Package>,
    /// The places of those that it needs.
    pub needs: Vec<Vec<usize>>,
    /// How many others it brings along, also by way of others. 0 for one that the project doesn't ask for.
    pub brings: Vec<usize>,
    /// The places of those that the project asks for and that bring it.
    pub brought_by: Vec<Vec<usize>>,
}

impl Packages {
    fn new(all: Vec<Package>, needs: Vec<Vec<usize>>) -> Packages {
        let (brings, brought_by) = (vec![0; all.len()], vec![Vec::new(); all.len()]);
        let mut packages = Packages { all, needs, brings, brought_by };
        for asked in 0..packages.all.len() {
            if packages.all[asked].is_asked {
                let brought = packages.with_all_it_needs(asked);
                packages.brings[asked] = brought.len();
                brought.into_iter().for_each(|at| packages.brought_by[at].push(asked));
            }
        }
        packages
    }

    /// Whether licenses are missing that can be where Cargo and Go keep what they download.
    pub fn lacks_downloaded_licenses(&self) -> bool {
        let is_there = |package: &Package| matches!(package.ecosystem, Ecosystem::Rust | Ecosystem::Go);
        self.all.iter().any(|package| is_there(package) && package.license.is_none())
    }

    /// What a package needs, also by way of others.
    pub fn with_all_it_needs(&self, at: usize) -> Vec<usize> {
        let mut all = reach(&[at], |at| &self.needs[at]);
        all.remove(&at);
        all.into_iter().collect()
    }
}

type Key = (Ecosystem, String, String);

pub(crate) fn read(facts: &Facts) -> Result<Packages> {
    let mut all: BTreeMap<Key, (Package, BTreeSet<Key>)> = BTreeMap::new();
    let is_built = |part: &str| is_noise(part) && !part.starts_with('.');
    for path in facts.all_files()? {
        let file = facts.project.path.join(&path);
        let Some((ecosystem, read)) = reader(&path) else { continue };
        let is_ours = !path.iter().any(|part| is_built(&part.to_string_lossy()));
        if !is_ours || fs::metadata(&file).map_or(true, |file| file.len() > LARGEST) {
            continue;
        }
        let text = |file: &Path| String::from_utf8_lossy(&fs::read(file).unwrap_or_default()).into_owned();
        let packages = read(&text(&file), &|name| text(&file.with_file_name(name)));
        add(&mut all, ecosystem, &path.to_string_lossy(), packages);
    }
    let places: BTreeMap<Key, usize> = all.keys().cloned().zip(0..).collect();
    let (all, needs): (Vec<Package>, Vec<BTreeSet<Key>>) = all.into_values().unzip();
    let needs = needs.iter().map(|needs| needs.iter().map(|key| places[key]).collect()).collect();
    Ok(Packages::new(all, needs))
}

/// Adds what is in one lockfile. Another one can have some of the same.
fn add(
    all: &mut BTreeMap<Key, (Package, BTreeSet<Key>)>,
    ecosystem: Ecosystem,
    path: &str,
    packages: Vec<Locked>,
) {
    let key = |one: &Locked| (ecosystem, one.name.clone(), one.version.clone());
    let keys: Vec<Key> = packages.iter().map(key).collect();
    for (key, one) in keys.iter().zip(packages) {
        let Locked { name, version, from, license, is_dev, is_asked, needs } = one;
        let new = || (Package::new(ecosystem, name, version), BTreeSet::new());
        let (package, known) = all.entry(key.clone()).or_insert_with(new);
        package.is_dev &= is_dev;
        package.is_asked |= is_asked;
        package.from = package.from.take().or(from);
        package.license = package.license.take().or(license);
        if !package.files.iter().any(|file| file == path) {
            package.files.push(path.to_owned());
        }
        known.extend(needs.into_iter().map(|at| keys[at].clone()));
    }
}

/// What reads a file, if it is a lockfile.
fn reader(path: &Path) -> Option<(Ecosystem, Reader)> {
    let name = path.file_name()?.to_str()?;
    Some(match name {
        "Cargo.lock" => (Ecosystem::Rust, cargo as Reader),
        "package-lock.json" | "npm-shrinkwrap.json" => (Ecosystem::Npm, npm),
        "pnpm-lock.yaml" => (Ecosystem::Npm, pnpm),
        "yarn.lock" => (Ecosystem::Npm, yarn),
        "bun.lock" => (Ecosystem::Npm, bun),
        "uv.lock" | "poetry.lock" => (Ecosystem::Python, python),
        "go.mod" => (Ecosystem::Go, go),
        _ if name.starts_with("requirements") && name.ends_with(".txt") => (Ecosystem::Python, requirements),
        _ => return None,
    })
}
