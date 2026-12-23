//! How the user arranges the project list: by activity, or in groups of their own.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::facts::Facts;
use crate::store;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    /// Whether the list shows the groups instead of sorting by activity.
    pub by_group: bool,
    groups: Vec<Group>,
    /// Folders whose projects are hidden in the list.
    closed_folders: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Group {
    name: String,
    #[serde(default)]
    closed: bool,
    /// Keys of its projects. One that is gone stays, in case it comes back.
    projects: BTreeSet<String>,
}

/// A part of the list with its own title.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// A group of the user's.
    Group(String),
    /// Projects without a group, by the folder they are in.
    Folder(String),
}

impl Section {
    pub fn title(&self) -> &str {
        match self {
            Section::Group(title) | Section::Folder(title) => title,
        }
    }
}

fn file(data: &Path) -> PathBuf {
    data.join("arrangement.json")
}

impl Arrangement {
    pub fn load(data: &Path) -> Result<Arrangement> {
        Ok(store::read(&file(data))?.unwrap_or_default())
    }

    pub fn save(&self, data: &Path) -> Result<()> {
        store::write(&file(data), self)
    }

    /// The groups in the user's order, empty ones too, then the projects without one by folder.
    pub fn sections<'a, F: Borrow<Facts>>(&self, all: &'a [F]) -> Vec<(Section, Vec<&'a F>)> {
        let mut own: Vec<(Section, Vec<&F>)> =
            self.groups.iter().map(|g| (Section::Group(g.name.clone()), Vec::new())).collect();
        let mut folders: BTreeMap<Section, Vec<&F>> = BTreeMap::new();
        for facts in all {
            let project = &facts.borrow().project;
            match self.position(&project.key()) {
                Some(group) => own[group].1.push(facts),
                None => folders.entry(Section::Folder(project.group.clone())).or_default().push(facts),
            }
        }
        own.into_iter().chain(folders).collect()
    }

    pub fn groups(&self) -> impl ExactSizeIterator<Item = &str> {
        self.groups.iter().map(|g| g.name.as_str())
    }

    pub fn group_of(&self, project: &str) -> Option<&str> {
        self.position(project).map(|i| self.groups[i].name.as_str())
    }

    fn position(&self, project: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.projects.contains(project))
    }

    /// Moves a project to a group, which is added when there is none of that name, or out of its
    /// group.
    pub fn put(&mut self, project: &str, group: Option<&str>) {
        for group in &mut self.groups {
            group.projects.remove(project);
        }
        if let Some(name) = group {
            let group = self.add(name);
            self.groups[group].projects.insert(project.to_owned());
        }
    }

    /// Adds an empty group after the others, unless there is one of that name. Returns its position.
    pub fn add(&mut self, name: &str) -> usize {
        let known = self.groups().position(|known| known == name);
        if known.is_none() {
            self.groups.push(Group { name: name.to_owned(), closed: false, projects: BTreeSet::new() });
        }
        known.unwrap_or(self.groups.len() - 1)
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<()> {
        ensure!(old == new || !self.groups().any(|known| known == new), "there is already a group {new}");
        self.groups.iter_mut().filter(|g| g.name == old).for_each(|g| g.name = new.to_owned());
        Ok(())
    }

    /// Its projects are then listed by folder again.
    pub fn remove(&mut self, group: &str) {
        self.groups.retain(|g| g.name != group);
    }

    /// Swaps a group with the one before or after it, if any.
    pub fn shift(&mut self, group: &str, up: bool) {
        let Some(from) = self.groups().position(|name| name == group) else { return };
        let to = if up { from.checked_sub(1) } else { Some(from + 1) };
        if let Some(to) = to.filter(|to| *to < self.groups.len()) {
            self.groups.swap(from, to);
        }
    }

    pub fn is_closed(&self, section: &Section) -> bool {
        match section {
            Section::Group(name) => self.groups.iter().any(|g| g.name == *name && g.closed),
            Section::Folder(name) => self.closed_folders.contains(name),
        }
    }

    pub fn toggle(&mut self, section: &Section) {
        match section {
            Section::Group(name) => {
                self.groups.iter_mut().filter(|g| g.name == *name).for_each(|g| g.closed = !g.closed);
            }
            Section::Folder(name) => {
                if !self.closed_folders.remove(name) {
                    self.closed_folders.insert(name.clone());
                }
            }
        }
    }
}
