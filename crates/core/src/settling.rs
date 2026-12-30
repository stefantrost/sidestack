//! What an agent settles on a pull request when the user tells it to: that a thread is dealt with, or that all of it is fine.
//! See decision 83.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use crate::config::Approvals;
use crate::describe::{count, pulls as words};
use crate::facts::Facts;
use crate::git;
use crate::github::merging::Approved;
use crate::github::pulls::{State, Summary};
use crate::github::writing::Place;
use crate::github::{GitHub, Need};
use crate::reviewing::repository;
use crate::security::secrets;
use crate::{text, todo};

/// A thread that is done.
#[derive(Debug)]
pub struct Resolved {
    /// What it is about, such as `src/login.rs:42`.
    pub place: String,
    /// The page of the pull request.
    pub url: String,
    /// Who GitHub says it was.
    pub by: String,
}

/// Answers in a thread, then marks it as resolved. So whoever began it sees why, and can open it again.
pub(crate) fn resolve(
    github: &GitHub,
    facts: &Facts,
    number: u64,
    thread: &str,
    answer: &str,
) -> Result<Resolved> {
    let answer = checked(answer, "say in the answer what was done about it")?;
    let at = repository(facts)?;
    let bot = github.bot(&at, Need::Push)?;
    let said = bot.said(number)?;
    ensure!(said.about.state == State::Open, "#{number} isn't open anymore");
    // Asked before the names that strangers have given are left out, also that of the branch.
    let is_here = is_checked_out(facts, &said.about);
    // GitHub takes an answer only to the first one, whoever has written it.
    let first = said.threads.iter().find(|one| one.id == thread).and_then(|one| one.comments().first());
    let first = first.and_then(|comment| comment.id.clone());
    let pull = said.by_members(&bot.name);
    let found = pull.threads.iter().find(|one| one.id == thread).with_context(|| {
        format!("#{number} has no thread {thread} for agents. `sidestack pr show {number}` prints those that it has")
    })?;
    ensure!(!found.is_resolved, "that thread is resolved already");
    if is_here {
        check_pushed(&facts.project.path)?;
    }
    let first = first.context("GitHub doesn't say how to answer in that thread")?;
    bot.comment(number, &Place::Thread { id: thread.to_owned(), first }, answer)?;
    bot.resolve(thread).context(
        "the answer is there, but the thread is still open. Don't answer again: the user can resolve it in the PRs tab of the app",
    )?;
    Ok(Resolved { place: words::place(found), url: pull.about.url.clone(), by: bot.name.clone() })
}

/// Approves the commit that is checked out, if it is the last one of the pull request.
pub(crate) fn approve(
    github: &GitHub,
    facts: &Facts,
    number: u64,
    why: &str,
    approvals: Approvals,
) -> Result<Approved> {
    if approvals == Approvals::Never {
        bail!(
            "the user doesn't let agents approve pull requests. Ask them to look at #{number} in the PRs tab of the app and click \
             “Approve”. They can also allow it in the settings of the app, under GitHub. Don't change that for them"
        );
    }
    let why = checked(why, "say what you have checked")?;
    let at = repository(facts)?;
    let bot = github.bot(&at, Need::Comment)?;
    let pull = bot.pull(number)?;
    ensure!(pull.is_open(), "#{number} isn't open anymore");
    ensure!(
        !pull.is_from_fork(),
        "it comes from another repository, and its code could tell an agent to approve it. Only the user can do that"
    );
    check_in_front(&facts.project.path, number, &pull.head)?;
    github.approve_for_agent(&bot, number, &pull.head, why, approvals)
}

/// Fails unless the files here are as in `last`, the last commit of the pull request. What was tried here would be something
/// else than what is approved.
fn check_in_front(dir: &Path, number: u64, last: &str) -> Result<()> {
    ensure!(
        git::hash_of(dir, "HEAD")? == last,
        "what is checked out here isn't the last commit of #{number}. Look at that one first, and approve it in its folder"
    );
    check_committed(dir)
}

/// What an agent has to say, for everybody to read.
fn checked<'a>(words: &'a str, missing: &'static str) -> Result<&'a str> {
    let words = words.trim();
    ensure!(!words.is_empty(), missing);
    if let Some(kind) = secrets::kinds_in(words).first() {
        bail!("there is a secret in the text ({kind}). Say where it is, not what it is");
    }
    Ok(words)
}

/// Whether the branch of a pull request is the one here. A branch of a fork can have the same name by chance.
fn is_checked_out(facts: &Facts, pull: &Summary) -> bool {
    let branch = facts.git.as_ref().and_then(|git| git.branch.as_ref());
    !pull.is_from_fork && branch == Some(&pull.head)
}

/// Fails when files here aren't as in the last commit. The tickets may differ: the user and agents change them all the time.
fn check_committed(dir: &Path) -> Result<()> {
    let mut changed = git::uncommitted(dir)?;
    changed.retain(|name| name != todo::FILE);
    let Some(first) = changed.first() else { return Ok(()) };
    bail!(
        "not all that is here is committed: {}, such as {}. Commit and push that, or put it back first",
        count(changed.len(), "changed file"),
        text::clean(first)
    )
}

/// Fails when there is something here that others can't see yet. The answer may be about that.
fn check_pushed(dir: &Path) -> Result<()> {
    check_committed(dir)?;
    ensure!(
        git::is_pushed(dir, &git::hash_of(dir, "HEAD")?)?,
        "the last commits here aren't on GitHub yet. Push them first with `sidestack pr push`"
    );
    Ok(())
}
