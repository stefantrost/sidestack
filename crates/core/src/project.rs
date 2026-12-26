use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Project {
    /// The folder it is in, by name.
    pub group: String,
    pub name: String,
    pub path: PathBuf,
}

impl Project {
    pub fn key(&self) -> String {
        format!("{}/{}", self.group, self.name)
    }
}

/// Where the user has projects. Nothing outside is read.
#[derive(Debug)]
pub struct Places(Vec<Place>);

#[derive(Debug)]
struct Place {
    path: PathBuf,
    /// The group of its projects.
    group: String,
    /// Whether it is a project itself, instead of holding them.
    alone: bool,
}

/// The group of each folder that holds projects.
#[derive(Default)]
struct Groups(Vec<(PathBuf, String)>);

impl Groups {
    /// The group of the projects in `dir`. Two folders of the same name get longer ones, to tell them apart.
    fn of(&mut self, dir: &Path) -> String {
        if let Some((_, group)) = self.0.iter().find(|(known, _)| known == dir) {
            return group.clone();
        }
        let mut parts = dir.iter().rev().map(|part| part.to_string_lossy());
        let mut group = parts.next().unwrap_or_default().into_owned();
        while self.0.iter().any(|(_, taken)| *taken == group)
            && let Some(part) = parts.next()
        {
            group = format!("{part}/{group}");
        }
        self.0.push((dir.to_owned(), group.clone()));
        group
    }
}

/// Fails when `path` is one of the places `listed`, inside one or around one. All come with their text in
/// the config.
fn check_apart(text: &str, path: &Path, listed: &[(&str, Place)]) -> Result<()> {
    for (other, place) in listed {
        if path == place.path {
            bail!("{text} is already there");
        } else if path.starts_with(&place.path) {
            bail!("{text} is inside {other}, which is already there");
        } else if place.path.starts_with(path) {
            bail!("{other}, which is already there, is inside {text}. Remove it first");
        }
    }
    Ok(())
}

impl Places {
    /// `folders` hold projects, and `projects` are some themselves, both as written in the config. Fails when a
    /// place is inside another one: its projects would be there twice.
    pub(crate) fn new(folders: &[String], projects: &[String], home: &Path) -> Result<Places> {
        let folders = folders.iter().map(|text| (text, false));
        let projects = projects.iter().map(|text| (text, true));
        let mut listed: Vec<(&str, Place)> = Vec::new();
        let mut groups = Groups::default();
        for (text, alone) in folders.chain(projects) {
            let path = expand(text, home);
            ensure!(
                path.is_absolute() && path.file_name().is_some(),
                "{text:?} can't be used: name a folder"
            );
            check_apart(text, &path, &listed)?;
            let dir = if alone { path.parent().unwrap_or(&path) } else { &path };
            let group = groups.of(dir);
            listed.push((text, Place { path, group, alone }));
        }
        Ok(Places(listed.into_iter().map(|(_, place)| place).collect()))
    }

    /// With links resolved, as processes report their folder.
    pub fn resolved(mut self) -> Places {
        for place in &mut self.0 {
            if let Ok(path) = place.path.canonicalize() {
                place.path = path;
            }
        }
        self
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(|place| place.path.as_path())
    }

    /// Every project there is, sorted by name within its folder. Hidden folders are none.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut projects = Vec::new();
        for place in &self.0 {
            if place.alone {
                projects.extend(self.project(&place.path).filter(|p| p.path.is_dir()));
                continue;
            }
            let start = projects.len();
            let entries = match fs::read_dir(&place.path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                entries => entries.with_context(|| format!("can't read {}", place.path.display()))?,
            };
            for entry in entries {
                let project = self.project(&entry?.path());
                projects.extend(project.filter(|p| !p.name.starts_with('.') && p.path.is_dir()));
            }
            projects[start..].sort_by_cached_key(|p| p.name.to_lowercase());
        }
        Ok(projects)
    }

    /// The project `path` belongs to, whether or not it still exists.
    pub fn project(&self, path: &Path) -> Option<Project> {
        self.0.iter().find_map(|place| {
            let below = path.strip_prefix(&place.path).ok()?;
            let path = if place.alone { place.path.clone() } else { place.path.join(below.iter().next()?) };
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some(Project { group: place.group.clone(), name, path })
        })
    }
}

/// Fails when `name` can't be that of a project's folder.
pub fn check_name(name: &str) -> Result<()> {
    // Hidden folders are no projects, and the Finder shows `:` as `/`.
    let fits = !name.is_empty()
        && !name.starts_with('.')
        && !name.chars().any(|c| c == '/' || c == ':' || c.is_control());
    ensure!(fits, "A name can't start with a dot or contain / or :");
    Ok(())
}

/// A name for the folder of a project that is still an idea: its first words, up to 24 characters.
pub fn suggest_name(idea: &str) -> String {
    let mut name = String::new();
    let idea = idea.replace(['\'', '’'], "");
    for word in idea.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
        if !name.is_empty() {
            if name.chars().count() + word.chars().count() >= 24 {
                break;
            }
            name.push('-');
        }
        name.push_str(&word.to_lowercase());
    }
    name
}

/// Makes an empty folder. Fails when there is anything of that name already.
pub fn create(place: &Path, name: &str) -> Result<PathBuf> {
    let path = place.join(name);
    match fs::create_dir(&path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            bail!("{name} already exists in this folder")
        }
        made => made.with_context(|| format!("Can't create {}", path.display()))?,
    }
    Ok(path)
}

/// `text` as a path; a leading `~/` is the home folder.
pub fn expand(text: &str, home: &Path) -> PathBuf {
    match text.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(text),
    }
}

/// The opposite of [`expand`].
pub fn shorten(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Finds a project by `name` or `group/name`, ignoring case.
pub fn find<'a, T>(items: &'a [T], query: &str, project: impl Fn(&T) -> &Project) -> Result<&'a T> {
    let query = query.trim_end_matches('/').to_lowercase();
    let hits: Vec<&T> = items
        .iter()
        .filter(|item| {
            let p = project(item);
            p.name.to_lowercase() == query || p.key().to_lowercase() == query
        })
        .collect();
    match hits[..] {
        [hit] => Ok(hit),
        [] => bail!("no project named {query:?}; `sidestack list` shows them all"),
        _ => {
            let keys: Vec<String> = hits.iter().map(|h| project(h).key()).collect();
            bail!("{query:?} is ambiguous: use {}", keys.join(" or "))
        }
    }
}
