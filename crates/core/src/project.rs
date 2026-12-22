use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result, bail};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Project {
    pub group: String,
    pub name: String,
    pub path: PathBuf,
}

impl Project {
    pub fn key(&self) -> String {
        format!("{}/{}", self.group, self.name)
    }
}

/// Every visible folder directly under each group, sorted by name within its group.
pub fn discover(root: &Path, groups: &[String]) -> Result<Vec<Project>> {
    let mut projects = Vec::new();
    for group in groups {
        let dir = root.join(group);
        let start = projects.len();
        let entries = match fs::read_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            entries => entries.with_context(|| format!("can't read {}", dir.display()))?,
        };
        for entry in entries {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !name.starts_with('.') && path.is_dir() {
                projects.push(Project { group: group.clone(), name, path });
            }
        }
        projects[start..].sort_by_cached_key(|p| p.name.to_lowercase());
    }
    Ok(projects)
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
