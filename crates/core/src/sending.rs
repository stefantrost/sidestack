//! Pushing an agent's branch to GitHub as a pull request, in the name of the user's app. Only that branch, and only
//! forward: the main branch and tags are the user's. See decision 75.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use crate::describe::{count, security as words};
use crate::facts::Facts;
use crate::git::{self, Outgoing};
use crate::github::{Bot, GitHub, Need, Opened, Repository};
use crate::security::secrets;

/// Places of a secret that are named.
const PLACES: usize = 3;

/// What to say about a new pull request.
#[derive(Debug, Clone, Copy)]
pub struct Proposal<'a> {
    pub title: &'a str,
    /// Markdown.
    pub body: &'a str,
}

/// A pull request that has the branch now.
#[derive(Debug)]
pub struct Sent {
    pub number: u64,
    pub url: String,
    pub is_new: bool,
    pub branch: String,
    /// How many were pushed.
    pub commits: usize,
    /// Who GitHub says it was.
    pub author: String,
}

/// Pushes the branch that is checked out, and opens a pull request for it when there is none. `None` as the proposal
/// wants one that is open already. `revoked` are the marks of secrets that the user is done with.
pub(crate) fn send(
    github: &GitHub,
    facts: &Facts,
    proposal: Option<Proposal>,
    revoked: &BTreeSet<String>,
) -> Result<Sent> {
    let at = Repository::of(facts).context("this project has no repository on GitHub")?;
    let branch = facts.git.as_ref().and_then(|git| git.branch.clone()).context("no branch is checked out")?;
    let dir = &facts.project.path;
    let bot = github.bot(&at, Need::Push)?;
    let main = bot.main_branch()?;
    ensure!(branch != main, "{main} is the user's to push. Put your commits on a branch of their own");
    let open = bot.pull_of(&branch)?;
    if open.is_none() && proposal.is_none() {
        bail!("{branch} has no open pull request. Open one with `sidestack pr create`");
    }
    let new = git::outgoing(dir, &branch, &main)?;
    check(dir, &new, &main, revoked)?;
    check_place(&bot, &branch, &new, open.as_ref())?;

    git::push(dir, &bot.address(), &bot.login(), &branch, &new)?;
    let (is_new, commits, author) = (open.is_none(), new.commits, bot.name.clone());
    let Opened { number, url } = match (open, proposal) {
        (None, Some(new)) => bot.open(&branch, &main, new.title, new.body).with_context(|| {
            format!("{branch} was pushed, but there is no pull request yet. Try the same again")
        })?,
        (open, _) => open.context("the pull request is gone")?,
    };
    Ok(Sent { number, url, is_new, branch, commits, author })
}

/// Whether others may see all that a push would bring.
fn check(dir: &Path, new: &Outgoing, main: &str, revoked: &BTreeSet<String>) -> Result<()> {
    if new.of_main > 0 {
        bail!(
            "this branch contains {} of {main} that GitHub doesn't have, as of the last fetch. Pushing it would publish them, \
             too. Ask the user to push {main} first",
            count(new.of_main, "commit")
        );
    }
    let leaks = secrets::outgoing(dir, &new.range(), revoked)?;
    if !leaks.is_empty() {
        let leaks: Vec<String> = leaks.iter().map(|leak| words::leak(leak, PLACES)).collect();
        bail!(
            "these commits have keys or tokens, which would be public for good. Take them out of the commits, not only of \
             the files:\n- {}",
            leaks.join("\n- ")
        );
    }
    Ok(())
}

/// A branch on GitHub without a pull request can be anything, such as the pages of a website.
fn check_place(bot: &Bot, branch: &str, new: &Outgoing, open: Option<&Opened>) -> Result<()> {
    if open.is_none() && bot.head_of(branch)?.is_some_and(|head| head != new.hash) {
        bail!("GitHub has a branch {branch} already that has no open pull request. Give yours another name");
    }
    Ok(())
}
