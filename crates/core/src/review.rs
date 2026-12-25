//! What came of a session and what is left of it for the user, from git, `TODO.md` and the agent's own
//! files. Read when the user opens a session, and not kept.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::Timestamp;

use crate::agents::State;
use crate::describe::maker;
use crate::docs::checkbox;
use crate::facts::Facts;
use crate::git::{self, Commit, Diff, Git};
use crate::sessions::{self, Edit, Session, Tool, Turn};
use crate::text::last_question;
use crate::todo;

pub struct Review {
    /// How the last turn went, as far as that is known. `Working` when it isn't over, though the agent
    /// may be closed.
    pub state: Option<State>,
    /// In dollars, when the agent noted all of it.
    pub cost: Option<f64>,
    pub left: Vec<Left>,
    /// What was said, oldest first. Empty when the agent has deleted it.
    pub turns: Vec<Turn>,
    /// Newest first.
    pub commits: Vec<Commit>,
    /// Titles of the tickets it finished, as Markdown. Newest first.
    pub tickets: Vec<String>,
    /// Whether the agent's files tell when it committed. Otherwise there may be commits.
    pub tells_commits: bool,
}

/// Something that waits for the user.
#[derive(Debug, Clone, PartialEq)]
pub enum Left {
    /// What the agent asked, as Markdown.
    Question(String),
    /// What it asked in `TODO.md`, below this ticket.
    TicketQuestion { question: String, ticket: String },
    /// What it assumed instead of asking, and noted below this ticket.
    Assumption { assumed: String, ticket: String },
    /// This many commits on a branch.
    Unmerged { branch: String, commits: usize },
    /// Files it changed, by their path in the project.
    Uncommitted(Vec<PathBuf>),
}

/// `session` is one of `facts`.
pub fn read(home: &Path, facts: &Facts, session: &Session) -> Result<Review> {
    let recalled = sessions::recall(home, session)?;
    let dir = &facts.project.path;
    let commits = match &facts.git {
        Some(git) => commits(dir, git, facts, session)?,
        None => Vec::new(),
    };

    let mut left: Vec<Left> = recalled.questions.into_iter().map(Left::Question).collect();
    if let (Some(State::Asked), Some(turn)) = (recalled.state, recalled.turns.last()) {
        left.push(Left::Question(last_question(&turn.answer).to_owned()));
    }
    let file = if dir.is_dir() { todo::file(dir)? } else { None };
    let mut tickets = Vec::new();
    if let Some((name, text)) = &file {
        let mut edits: Vec<&Edit> =
            recalled.edits.iter().filter(|edit| edit.path == dir.join(name)).collect();
        edits.sort_by_key(|edit| Reverse(edit.time));
        let mut diffs: Vec<Diff> = edits.into_iter().map(|edit| edit.diff.clone()).collect();
        diffs.extend(git::diffs(dir, &commits, name)?);
        let added: HashSet<&str> =
            diffs.iter().flat_map(|diff| &diff.added).map(|line| line.trim()).collect();
        let now = todo::read(text).unwrap_or_default();
        let is_own = |note: &todo::Note| added.contains(note.line);
        for ticket in &now {
            let questions = ticket.questions().into_iter().filter(is_own);
            let left_by =
                |note: todo::Note| Left::TicketQuestion { question: note.text, ticket: ticket.title.clone() };
            left.extend(questions.map(left_by));
        }
        for ticket in &now {
            let assumptions = ticket.assumptions().into_iter().filter(is_own);
            let left_by =
                |note: todo::Note| Left::Assumption { assumed: note.text, ticket: ticket.title.clone() };
            left.extend(assumptions.map(left_by));
        }
        // Some are gone from the file since, but none that is there and open is finished.
        let is_open = |title: &str| text.lines().any(|line| checkbox(line) == Some((false, title)));
        for title in diffs.iter().flat_map(todo::ticked).filter(|title| !is_open(title)) {
            if !tickets.iter().any(|known| known == title) {
                tickets.push(title.to_owned());
            }
        }
    }
    left.extend(unmerged(&commits));
    let files = match &facts.git {
        Some(git) => uncommitted(dir, git, &recalled.edits)?,
        None => Vec::new(),
    };
    if !files.is_empty() {
        left.push(Left::Uncommitted(files));
    }
    Ok(Review {
        state: recalled.state,
        cost: recalled.cost,
        left,
        turns: recalled.turns,
        commits,
        tickets,
        tells_commits: !matches!(session.tool, Tool::Opencode | Tool::Hermes),
    })
}

/// All commits of the session, also those older than what `facts` has.
fn commits(dir: &Path, git: &Git, facts: &Facts, session: &Session) -> Result<Vec<Commit>> {
    let Some(first) = session.committing.iter().map(|period| period.from).min() else {
        return Ok(Vec::new());
    };
    if git.commits.is_empty() {
        return Ok(Vec::new());
    }
    let mut commits = git::since(dir, git, first)?;
    commits.retain(|commit| {
        maker(&facts.sessions, commit).is_some_and(|maker| maker.sources == session.sources)
    });
    Ok(commits)
}

fn unmerged(commits: &[Commit]) -> Vec<Left> {
    let mut branches: Vec<(&str, usize)> = Vec::new();
    for branch in commits.iter().filter_map(|commit| commit.branch.as_deref()) {
        match branches.iter_mut().find(|(known, _)| *known == branch) {
            Some((_, count)) => *count += 1,
            None => branches.push((branch, 1)),
        }
    }
    let left = |(branch, commits): (&str, usize)| Left::Unmerged { branch: branch.into(), commits };
    branches.into_iter().map(left).collect()
}

/// Files that were changed in the session and not committed since.
fn uncommitted(dir: &Path, git: &Git, edits: &[Edit]) -> Result<Vec<PathBuf>> {
    let mut last: BTreeMap<&Path, Timestamp> = BTreeMap::new();
    for edit in edits {
        // Git names only the folder when all of it is new.
        if let Ok(path) = edit.path.strip_prefix(dir)
            && git.changed.iter().any(|changed| path.starts_with(changed))
        {
            let time = last.entry(path).or_insert(edit.time);
            *time = edit.time.max(*time);
        }
    }
    // A new repository has nothing to look at.
    let committed = match last.values().min() {
        Some(first) if !git.commits.is_empty() => {
            git::committed_since(dir, *first, last.keys().map(|path| path.to_path_buf()))?
        }
        _ => HashMap::new(),
    };
    // After a commit, what is in it now may be from somebody else.
    last.retain(|path, edited| committed.get(*path).is_none_or(|time| time.as_second() < edited.as_second()));
    Ok(last.into_keys().map(Path::to_owned).collect())
}
