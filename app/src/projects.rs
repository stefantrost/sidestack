use std::path::{Path, PathBuf};
use std::{fs, io};

pub const GROUPS: [&str; 3] = ["personal", "playground", "techscene"];

/// Docs shown on a project's page, best first.
const DOCS: [&str; 3] = ["readme.md", "agents.md", "claude.md"];

pub struct Project {
    pub group: &'static str,
    pub name: String,
    pub path: PathBuf,
}

impl Project {
    pub fn key(&self) -> String {
        format!("{}/{}", self.group, self.name)
    }

    /// The project's main doc as Markdown, or `None` when it has none.
    pub fn read_doc(&self) -> io::Result<Option<String>> {
        let mut best: Option<(usize, PathBuf)> = None;
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if let Some(rank) = DOCS.iter().position(|d| *d == name)
                && best.as_ref().is_none_or(|(r, _)| rank < *r)
            {
                best = Some((rank, entry.path()));
            }
        }
        best.map(|(_, path)| fs::read_to_string(path)).transpose()
    }
}

/// Every visible folder directly under each group, sorted by name within its group.
pub fn discover(root: &Path) -> io::Result<Vec<Project>> {
    let mut projects = Vec::new();
    for group in GROUPS {
        let start = projects.len();
        let entries = match fs::read_dir(root.join(group)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with('.') && entry.path().is_dir() {
                projects.push(Project {
                    group,
                    name,
                    path: entry.path(),
                });
            }
        }
        projects[start..].sort_by_cached_key(|p| p.name.to_lowercase());
    }
    Ok(projects)
}
