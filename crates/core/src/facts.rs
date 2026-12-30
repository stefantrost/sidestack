use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::SystemTime;

use anyhow::{Result, anyhow};
use jiff::Timestamp;
use serde::Serialize;

use crate::docs::{self, Doc, Plan, is_noise};
use crate::git::{self, Git};
use crate::project::{Places, Project};
use crate::sessions::Session;
use crate::worktrees::{self, Worktree};

const ACTIVE_DAYS: i64 = 14;
const COOLING_DAYS: i64 = 60;
/// Folder levels searched for files when there is no git.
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

#[derive(Debug, Clone, Serialize)]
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
    /// Folders of their own for branches.
    pub worktrees: Vec<Worktree>,
    /// Newest first.
    pub sessions: Vec<Session>,
    /// What could not be read. The other facts still hold.
    pub problems: Vec<String>,
    /// What [`docs::look`] saw before the docs and plans were read.
    #[serde(skip)]
    seen: Vec<(PathBuf, SystemTime)>,
    /// The same of [`git::look`]. `None` also when that failed.
    #[serde(skip)]
    seen_git: Option<git::Look>,
    /// The same of [`worktrees::look`].
    #[serde(skip)]
    seen_worktrees: String,
}

impl Facts {
    pub fn readme(&self) -> Option<&Doc> {
        self.docs.iter().find(|doc| doc.is_readme())
    }

    /// The project's own files, those nearest its top folder first. No links, because they may lead out of
    /// it.
    pub(crate) fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = self.all_files()?;
        files.retain(|path| !path.iter().any(|part| is_noise(&part.to_string_lossy())));
        Ok(files)
    }

    /// The same with hidden ones, and with what others wrote or a program made. Without git, folders like that are
    /// left out.
    pub(crate) fn all_files(&self) -> Result<Vec<PathBuf>> {
        let dir = &self.project.path;
        let mut files = match self.git {
            Some(_) => git::files(dir)?,
            None => {
                let mut found = Vec::new();
                walk(dir, Path::new(""), WALK_DEPTH, &mut found);
                found
            }
        };
        files.retain(|path| fs::symlink_metadata(dir.join(path)).is_ok_and(|file| file.is_file()));
        files.sort_by_cached_key(|path| (path.iter().count(), path.clone()));
        Ok(files)
    }

    /// Whether a doc or plan was changed, added or removed since, or git has something new. Cheap enough to
    /// ask often.
    pub fn is_outdated(&self) -> bool {
        let dir = &self.project.path;
        docs::look(dir) != self.seen
            || git::look(dir).ok().flatten() != self.seen_git
            || worktrees::look(dir).unwrap_or_default() != self.seen_worktrees
    }

    fn read_worktrees(&mut self) {
        let (dir, Some(git)) = (&self.project.path, &self.git) else { return };
        self.seen_worktrees = or_note(worktrees::look(dir), &mut self.problems);
        let found = worktrees::read(dir, &self.seen_worktrees, &git.merged);
        self.worktrees = or_note(found, &mut self.problems);
    }

    /// Reads the docs again, and nothing else. The facts stay outdated.
    pub fn read_docs(&mut self) -> Result<()> {
        self.docs = docs::main_docs(&self.project.path)?;
        Ok(())
    }

    /// Reads the plans again, and nothing else. The facts stay outdated.
    pub fn read_plans(&mut self) -> Result<()> {
        self.plans = docs::plans(&self.project.path)?;
        Ok(())
    }

    /// Notes when each plan was last changed, as far as git knows.
    fn date_plans(&mut self) {
        let Some(git) = self.git.as_ref().filter(|git| git.last_commit.is_some()) else { return };
        for plan in &mut self.plans {
            let path = Path::new(&plan.path);
            // Git names only the folder when nothing in it is committed.
            if git.changed.iter().any(|changed| changed.starts_with(path) || path.starts_with(changed)) {
                continue;
            }
            let last = git::last_change(&self.project.path, &plan.path);
            if let Some((time, after)) = or_note(last, &mut self.problems) {
                (plan.changed, plan.commits_since) = (Some(time), Some(after));
            }
        }
    }

    /// When a file was last changed that isn't committed. Any file when there is no git.
    fn newest_change(&self) -> Option<Timestamp> {
        let dir = &self.project.path;
        let Some(git) = &self.git else { return newest_file(dir, WALK_DEPTH) };
        let changed = git.changed.iter().filter(|path| !path.ends_with(".DS_Store"));
        changed.filter_map(|path| modified(&dir.join(path))).max()
    }

    /// Finds out when something last happened, and the status that follows from it. Until now,
    /// `last_activity` is that of the sessions.
    fn note_activity(&mut self, now: Timestamp) {
        let file = self.newest_change();
        let commit = self.git.as_ref().and_then(|g| g.last_commit);
        self.last_activity = [self.last_activity, file, commit].into_iter().flatten().max();
        self.status = match self.last_activity {
            _ if self.git.is_none() && file.is_none() && self.problems.is_empty() => Status::Empty,
            Some(last) => status(last, now),
            None => Status::Dormant,
        };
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
    sessions: Vec<Session>,
    places: &Places,
    now: Timestamp,
) -> Result<Vec<Facts>> {
    let mut facts = read_all(with_sessions(projects, sessions, places), now)?;
    facts.sort_by(|a, b| {
        (a.status.cmp(&b.status))
            .then(b.last_activity.cmp(&a.last_activity))
            .then_with(|| a.project.key().cmp(&b.project.key()))
    });
    Ok(facts)
}

/// Each project with its own sessions, then the vanished ones that the other sessions are from.
fn with_sessions(
    projects: Vec<Project>,
    mut sessions: Vec<Session>,
    places: &Places,
) -> Vec<(Project, Vec<Session>)> {
    let mut work: Vec<(Project, Vec<Session>)> = projects
        .into_iter()
        .map(|project| {
            let own = sessions.extract_if(.., |s| s.cwd.starts_with(&project.path)).collect();
            (project, own)
        })
        .collect();
    let existing = work.len();
    for session in sessions {
        let Some(project) = places.project(&session.cwd).filter(|p| !p.path.exists()) else { continue };
        match work[existing..].iter_mut().find(|(p, _)| *p == project) {
            Some((_, own)) => own.push(session),
            None => work.push((project, vec![session])),
        }
    }
    work
}

/// Reads all projects at once.
fn read_all(work: Vec<(Project, Vec<Session>)>, now: Timestamp) -> Result<Vec<Facts>> {
    thread::scope(|scope| {
        let readers: Vec<_> = work
            .into_iter()
            .map(|(project, sessions)| scope.spawn(move || read(project, sessions, now)))
            .collect();
        readers.into_iter().map(|r| r.join().map_err(|_| anyhow!("reading a project crashed"))).collect()
    })
}

pub(crate) fn read(project: Project, sessions: Vec<Session>, now: Timestamp) -> Facts {
    let dir = project.path.clone();
    let mut facts = Facts {
        project,
        status: Status::Gone,
        last_activity: sessions.first().map(|s| s.ended),
        git: None,
        docs: Vec::new(),
        plans: Vec::new(),
        worktrees: Vec::new(),
        sessions,
        problems: Vec::new(),
        seen: docs::look(&dir),
        seen_git: None,
        seen_worktrees: String::new(),
    };
    if !dir.exists() {
        return facts;
    }
    facts.seen_git = or_note(git::look(&dir), &mut facts.problems);
    let git = facts.seen_git.as_ref().map(|look| git::read(&dir, look)).transpose();
    facts.git = or_note(git, &mut facts.problems);
    facts.read_worktrees();
    facts.docs = or_note(docs::main_docs(&dir), &mut facts.problems);
    facts.plans = or_note(docs::plans(&dir), &mut facts.problems);
    facts.date_plans();
    facts.note_activity(now);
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

fn walk(dir: &Path, below: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir.join(below)).into_iter().flatten().flatten() {
        let path = below.join(entry.file_name());
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_file() {
            found.push(path);
        } else if kind.is_dir() && depth > 0 && !is_noise(&entry.file_name().to_string_lossy()) {
            walk(dir, &path, depth - 1, found);
        }
    }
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
