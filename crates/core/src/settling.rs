//! What an agent settles on a pull request when the user tells it to: that a thread is dealt with, or that all of it is fine.
//! See decision 83.

use anyhow::{Context, Result, bail, ensure};

use crate::config::Approvals;
use crate::describe::pulls as words;
use crate::facts::Facts;
use crate::git;
use crate::github::merging::Approved;
use crate::github::pulls::{Pull, State};
use crate::github::writing::Place;
use crate::github::{GitHub, Need};
use crate::reviewing::repository;
use crate::security::secrets;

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
    // GitHub takes an answer only to the first one, whoever has written it.
    let first = said.threads.iter().find(|one| one.id == thread).and_then(|one| one.comments().first());
    let first = first.and_then(|comment| comment.id.clone());
    let pull = said.by_members(&bot.name);
    let found = pull.threads.iter().find(|one| one.id == thread).with_context(|| {
        format!("#{number} has no thread {thread} for agents. `sidestack pr show {number}` prints those that it has")
    })?;
    ensure!(!found.is_resolved, "that thread is resolved already");
    check_pushed(facts, &pull)?;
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
    let head = git::hash_of(&facts.project.path, "HEAD")?;
    ensure!(
        head == pull.head,
        "what is checked out here isn't the last commit of #{number}. Look at that one first, and approve it in its folder"
    );
    github.approve_for_agent(&bot, number, &head, why, approvals)
}

/// What an agent has to say, for everybody to read.
fn checked<'a>(text: &'a str, missing: &'static str) -> Result<&'a str> {
    let text = text.trim();
    ensure!(!text.is_empty(), missing);
    if let Some(kind) = secrets::kinds_in(text).first() {
        bail!("there is a secret in the text ({kind}). Say where it is, not what it is");
    }
    Ok(text)
}

/// Fails when the branch of the pull request is checked out here with commits that others can't see yet. The answer may be
/// about those.
fn check_pushed(facts: &Facts, pull: &Pull) -> Result<()> {
    let branch = facts.git.as_ref().and_then(|git| git.branch.as_ref());
    if branch != Some(&pull.about.head) {
        return Ok(());
    }
    let dir = &facts.project.path;
    ensure!(
        git::is_pushed(dir, &git::hash_of(dir, "HEAD")?)?,
        "the last commits here aren't on GitHub yet. Push them first with `sidestack pr push`"
    );
    Ok(())
}
