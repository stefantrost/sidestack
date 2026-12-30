//! What came of a session and what is left of it for the user, from git, `TODO.md` and the agent's own
//! files. Read when the user opens a session, and not kept.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::Timestamp;

use crate::facts::Facts;
use crate::git::{self, Commit, Diff, Git};
use crate::markdown::checkbox;
use crate::sessions::{self, Edit, Session, Turn, maker};
use crate::text::last_question;
use crate::todo::{self, Ticket};
use crate::tools::Tool;
use crate::turns::State;
use crate::worktrees;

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
    let (commits, files) = match &facts.git {
        Some(git) => (commits(dir, git, facts, session)?, left_open(dir, git, session, &recalled.edits)?),
        None => (Vec::new(), Vec::new()),
    };

    let mut left: Vec<Left> = recalled.questions.into_iter().map(Left::Question).collect();
    if let (Some(State::Asked), Some(turn)) = (recalled.state, recalled.turns.last()) {
        left.push(Left::Question(last_question(&turn.answer).to_owned()));
    }
    let (notes, tickets) = from_tickets(dir, &recalled.edits, &commits)?;
    left.extend(notes);
    left.extend(unmerged(&commits));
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

/// What the session noted for the user in the file with the tickets, and the titles of those it finished.
fn from_tickets(dir: &Path, edits: &[Edit], commits: &[Commit]) -> Result<(Vec<Left>, Vec<String>)> {
    if dir.is_dir()
        && let Some((name, text)) = todo::file(dir)?
    {
        let diffs = diffs(dir, &name, edits, commits)?;
        let notes = noted(&todo::read(&text).unwrap_or_default(), &diffs);
        return Ok((notes, finished(&text, &diffs)));
    }
    Ok((Vec::new(), Vec::new()))
}

/// What the session did to the file `name`, with its tools and in its commits.
fn diffs(dir: &Path, name: &str, edits: &[Edit], commits: &[Commit]) -> Result<Vec<Diff>> {
    let file = dir.join(name);
    let mut edits: Vec<&Edit> = edits.iter().filter(|edit| edit.path == file).collect();
    edits.sort_by_key(|edit| Reverse(edit.time));
    let mut diffs: Vec<Diff> = edits.into_iter().map(|edit| edit.diff.clone()).collect();
    diffs.extend(git::diffs(dir, commits, name)?);
    Ok(diffs)
}

/// The questions and assumptions below `tickets` that are from the session, by what it did to the file.
fn noted(tickets: &[Ticket], diffs: &[Diff]) -> Vec<Left> {
    let added: HashSet<&str> = diffs.iter().flat_map(|diff| &diff.added).map(|line| line.trim()).collect();
    let mut left = Vec::new();
    for ticket in tickets {
        let questions = ticket.questions().into_iter().filter(|note| added.contains(note.line));
        left.extend(
            questions.map(|note| Left::TicketQuestion { question: note.text, ticket: ticket.title.clone() }),
        );
    }
    for ticket in tickets {
        let assumptions = ticket.assumptions().into_iter().filter(|note| added.contains(note.line));
        left.extend(
            assumptions.map(|note| Left::Assumption { assumed: note.text, ticket: ticket.title.clone() }),
        );
    }
    left
}

/// Titles of the tickets that the session ticked in the file, which has `text` now.
fn finished(text: &str, diffs: &[Diff]) -> Vec<String> {
    // Some are gone from the file since, but none that is there and open is finished.
    let is_open = |title: &str| text.lines().any(|line| checkbox(line) == Some((false, title)));
    let mut finished: Vec<String> = Vec::new();
    for title in diffs.iter().flat_map(todo::ticked).filter(|title| !is_open(title)) {
        if !finished.iter().any(|known| known == title) {
            finished.push(title.to_owned());
        }
    }
    finished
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

/// [`uncommitted`] in the folder that the session ran in: a worktree has files of its own.
fn left_open(dir: &Path, git: &Git, session: &Session, edits: &[Edit]) -> Result<Vec<PathBuf>> {
    let place = worktrees::around(dir, &session.cwd);
    if place == dir {
        return uncommitted(dir, git, edits);
    }
    let Some(look) = git::look(&place)? else { return Ok(Vec::new()) };
    uncommitted(&place, &git::read(&place, &look)?, edits)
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
