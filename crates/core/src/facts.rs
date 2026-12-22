use std::fs;
use std::path::Path;
use std::thread;

use anyhow::{Result, anyhow};
use jiff::Timestamp;
use serde::Serialize;

use crate::docs::{self, Doc, Plan, is_noise};
use crate::git::{self, Git};
use crate::project::Project;
use crate::sessions::Session;

const ACTIVE_DAYS: i64 = 14;
const COOLING_DAYS: i64 = 60;
/// Folder levels searched for the newest file when there is no git history.
const WALK_DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Active,
    Cooling,
    Dormant,
    /// The folder holds no files of its own.
    Empty,
    /// The folder no longer exists, but sessions from it are known.
    Gone,
}

#[derive(Debug, Serialize)]
pub struct Facts {
    #[serde(flatten)]
    pub project: Project,
    pub status: Status,
    /// Newest commit, session or file change.
    pub last_activity: Option<Timestamp>,
    pub git: Option<Git>,
    /// Best first.
    pub docs: Vec<Doc>,
    pub plans: Vec<Plan>,
    /// Newest first.
    pub sessions: Vec<Session>,
    /// What could not be read. The other facts still hold.
    pub problems: Vec<String>,
}

impl Facts {
    /// Whether there is anything to summarize.
    pub fn has_traces(&self) -> bool {
        let git = self.git.as_ref().is_some_and(|g| !g.commits.is_empty() || !g.changed.is_empty());
        git || !self.sessions.is_empty() || !self.plans.is_empty() || !self.docs.is_empty()
    }

    /// Whether the project was worked on lately and that work exists only on this computer.
    pub fn work_at_risk(&self) -> bool {
        let only_here = match &self.git {
            Some(git) => !git.has_remote || git.unpushed > 0,
            None => self.problems.is_empty(),
        };
        only_here && matches!(self.status, Status::Active | Status::Cooling)
    }
}

/// Facts for `projects` and for vanished projects found in `sessions`, most active first.
pub fn collect(
    projects: Vec<Project>,
    mut sessions: Vec<Session>,
    root: &Path,
    now: Timestamp,
) -> Result<Vec<Facts>> {
    let mut work: Vec<(Project, Vec<Session>)> = projects
        .into_iter()
        .map(|project| {
            let own = sessions.extract_if(.., |s| s.cwd.starts_with(&project.path)).collect();
            (project, own)
        })
        .collect();
    let existing = work.len();
    for session in sessions {
        let Some(project) = vanished(&session.cwd, root) else { continue };
        match work[existing..].iter_mut().find(|(p, _)| *p == project) {
            Some((_, own)) => own.push(session),
            None => work.push((project, vec![session])),
        }
    }

    let mut facts = thread::scope(|scope| {
        let readers: Vec<_> = work
            .into_iter()
            .map(|(project, sessions)| scope.spawn(move || read(project, sessions, now)))
            .collect();
        readers
            .into_iter()
            .map(|r| r.join().map_err(|_| anyhow!("reading a project crashed")))
            .collect::<Result<Vec<Facts>>>()
    })?;
    facts.sort_by(|a, b| {
        (a.status.cmp(&b.status))
            .then(b.last_activity.cmp(&a.last_activity))
            .then_with(|| a.project.key().cmp(&b.project.key()))
    });
    Ok(facts)
}

/// The project a session ran in when that project's folder is missing.
fn vanished(cwd: &Path, root: &Path) -> Option<Project> {
    let mut parts = cwd.strip_prefix(root).ok()?.components();
    let (group, name) = (parts.next()?.as_os_str(), parts.next()?.as_os_str());
    let path = root.join(group).join(name);
    (!path.exists()).then(|| Project {
        group: group.to_string_lossy().into_owned(),
        name: name.to_string_lossy().into_owned(),
        path,
    })
}

fn read(project: Project, sessions: Vec<Session>, now: Timestamp) -> Facts {
    let dir = project.path.clone();
    let session = sessions.first().map(|s| s.ended);
    let mut facts = Facts {
        project,
        status: Status::Gone,
        last_activity: session,
        git: None,
        docs: Vec::new(),
        plans: Vec::new(),
        sessions,
        problems: Vec::new(),
    };
    if !dir.exists() {
        return facts;
    }
    facts.git = or_note(git::read(&dir), &mut facts.problems);
    facts.docs = or_note(docs::main_docs(&dir), &mut facts.problems);
    facts.plans = or_note(docs::plans(&dir), &mut facts.problems);

    let file = match &facts.git {
        Some(git) => {
            let changed = git.changed.iter().filter(|p| !p.ends_with(".DS_Store"));
            changed.filter_map(|p| modified(&dir.join(p))).max()
        }
        None => newest_file(&dir, WALK_DEPTH),
    };
    let commit = facts.git.as_ref().and_then(|g| g.last_commit);
    facts.last_activity = [session, file, commit].into_iter().flatten().max();
    facts.status = match facts.last_activity {
        _ if facts.git.is_none() && file.is_none() && facts.problems.is_empty() => Status::Empty,
        Some(last) => status(last, now),
        None => Status::Dormant,
    };
    facts
}

fn or_note<T: Default>(result: Result<T>, problems: &mut Vec<String>) -> T {
    result.unwrap_or_else(|e| {
        problems.push(format!("{e:#}"));
        T::default()
    })
}

pub fn status(last: Timestamp, now: Timestamp) -> Status {
    match (now.as_second() - last.as_second()) / 86_400 {
        ..ACTIVE_DAYS => Status::Active,
        ACTIVE_DAYS..=COOLING_DAYS => Status::Cooling,
        _ => Status::Dormant,
    }
}

fn modified(path: &Path) -> Option<Timestamp> {
    Timestamp::try_from(fs::symlink_metadata(path).ok()?.modified().ok()?).ok()
}

fn newest_file(dir: &Path, depth: usize) -> Option<Timestamp> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| !is_noise(&e.file_name().to_string_lossy()))
        .filter_map(|e| match e.file_type().ok()?.is_dir() {
            true if depth > 0 => newest_file(&e.path(), depth - 1),
            true => None,
            false => modified(&e.path()),
        })
        .max()
}
