//! Approving and merging a pull request. The user does both with a click, in their name. An agent can merge what the user has
//! approved, in the name of the app, and never approves. See decision 79.

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::graphql::{self, Answer};
use super::http::{self, Reply, agent, refusal};
use super::pulls::{Decision, State};
use super::{GitHub, Repository, Site};

/// How a pull request can be merged by now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merging {
    pub way: Way,
    /// What stands in the way, as far as GitHub tells before somebody tries.
    pub obstacle: Option<Obstacle>,
    /// Whether a check has failed or still runs, though GitHub would merge it.
    pub has_open_checks: bool,
    pub approval: Approval,
}

/// What becomes of its commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// They stay as they are, with another one that brings them in.
    Merge,
    /// They become one.
    Squash,
    /// They are put on top of the others, one by one.
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Obstacle {
    /// The app may not write code there.
    NoRight,
    Draft,
    Conflicts,
}

/// What the user has said about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    /// It is their own, which GitHub doesn't let them approve.
    Own,
    Missing,
    /// It has got other commits since.
    Outdated,
    ChangesRequested,
    /// They approved it as it is now.
    Given,
}

impl Merging {
    /// Whether the user has to approve it before it can be merged, by what came of all reviews.
    pub fn approves(&self, decision: Option<Decision>) -> bool {
        match decision {
            Some(Decision::ReviewRequired) => self.approval.is_open(),
            Some(Decision::ChangesRequested) => self.approval == Approval::ChangesRequested,
            Some(Decision::Approved) | None => false,
        }
    }
}

impl Approval {
    /// Whether they can still give it.
    pub fn is_open(self) -> bool {
        !matches!(self, Approval::Own | Approval::Given)
    }
}

/// What the user wants to be done, after they saw the changes up to a commit.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub number: u64,
    pub commit: String,
    pub approve: bool,
    pub merge: Option<Way>,
}

/// One that an agent has merged.
#[derive(Debug)]
pub struct Merged {
    pub url: String,
    /// The branch that has it now.
    pub base: String,
    /// Who GitHub says it was.
    pub by: String,
}

const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $user: String!) { \
    repository(owner: $owner, name: $name) { \
      merge: mergeCommitAllowed squash: squashMergeAllowed \
      pull: pullRequest(number: $number) { \
        url state base: baseRefName commit: headRefOid is_draft: isDraft mergeable status: mergeStateStatus \
        author { login kind: __typename } \
        reviews(author: $user, last: 1, states: [APPROVED, CHANGES_REQUESTED, DISMISSED]) { \
          nodes { state commit { oid } } } } } }";

#[derive(Deserialize)]
struct Rules {
    merge: bool,
    squash: bool,
    pull: Standing,
}

#[derive(Deserialize)]
struct Standing {
    url: String,
    state: State,
    base: String,
    commit: String,
    is_draft: bool,
    mergeable: String,
    status: String,
    /// GitHub has none for an account that is gone.
    author: Option<Author>,
    /// The last one of the user that says yes or no.
    reviews: Reviews,
}

#[derive(Deserialize)]
struct Author {
    login: String,
    kind: String,
}

#[derive(Deserialize)]
struct Reviews {
    nodes: Vec<Review>,
}

#[derive(Deserialize)]
struct Review {
    state: String,
    commit: Option<Commit>,
}

#[derive(Deserialize)]
struct Commit {
    oid: String,
}

impl Rules {
    fn way(&self) -> Way {
        match (self.merge, self.squash) {
            (true, _) => Way::Merge,
            (_, true) => Way::Squash,
            _ => Way::Rebase,
        }
    }
}

impl Standing {
    /// What `user` has said, whose reviews these are.
    fn approval(&self, user: &str) -> Approval {
        // An app can have the name of its owner.
        if self.author.as_ref().is_some_and(|author| author.login == user && author.kind == "User") {
            return Approval::Own;
        }
        let Some(review) = self.reviews.nodes.first() else { return Approval::Missing };
        let is_last = review.commit.as_ref().is_some_and(|commit| commit.oid == self.commit);
        match &*review.state {
            "APPROVED" if is_last => Approval::Given,
            "APPROVED" => Approval::Outdated,
            "CHANGES_REQUESTED" => Approval::ChangesRequested,
            _ => Approval::Missing,
        }
    }

    fn obstacle(&self) -> Option<Obstacle> {
        match &*self.mergeable {
            _ if self.is_draft => Some(Obstacle::Draft),
            "CONFLICTING" => Some(Obstacle::Conflicts),
            // GitHub may still be finding out, and says no if it comes to that.
            _ => None,
        }
    }
}

fn variables(at: &Repository, number: u64, user: &str) -> Value {
    json!({"owner": at.owner, "name": at.name, "number": number, "user": user})
}

fn found(answer: Answer) -> Result<Rules> {
    answer.repository()?.context("GitHub doesn't show this pull request")
}

fn page(site: &Site, at: &Repository, number: u64) -> String {
    format!("{}/repos/{}/{}/pulls/{number}", site.api, at.owner, at.name)
}

/// Merges it with this token. GitHub refuses when `commit` isn't its last one anymore.
fn merge(page: &str, commit: &str, way: Way, token: &str) -> Result<Reply> {
    let way = match way {
        Way::Merge => "merge",
        Way::Squash => "squash",
        Way::Rebase => "rebase",
    };
    let put = agent().put(format!("{page}/merge")).header("Accept", "application/vnd.github+json");
    let put = put.header("Authorization", format!("Bearer {token}"));
    Ok(put.send_json(json!({"sha": commit, "merge_method": way}))?)
}

fn check(reply: Reply) -> Result<()> {
    if reply.status().is_success() { Ok(()) } else { Err(refusal(reply)) }
}

impl GitHub<'_> {
    /// How the user can merge a pull request.
    pub fn merging(&self, at: &Repository, number: u64) -> Result<Merging> {
        let user = self.user()?;
        let rules = found(self.graphql(QUERY, &variables(at, number, &user))?)?;
        // When that can't be known, trying tells.
        let may_merge = self.rights(at).map_or(true, |rights| rights.can_merge);
        let obstacle = if may_merge { rules.pull.obstacle() } else { Some(Obstacle::NoRight) };
        Ok(Merging {
            way: rules.way(),
            obstacle,
            has_open_checks: rules.pull.status == "UNSTABLE",
            approval: rules.pull.approval(&user),
        })
    }

    /// Does what the user wants, in their name.
    pub fn fulfil(&self, at: &Repository, wanted: &Wanted) -> Result<()> {
        let page = page(self.site, at, wanted.number);
        if wanted.approve {
            check(self.ask(|token| {
                let post =
                    agent().post(format!("{page}/reviews")).header("Accept", "application/vnd.github+json");
                let post = post.header("Authorization", format!("Bearer {token}"));
                Ok(post.send_json(json!({"commit_id": wanted.commit, "event": "APPROVE"}))?)
            })?)?;
        }
        let Some(way) = wanted.merge else { return Ok(()) };
        let merged = check(self.ask(|token| merge(&page, &wanted.commit, way, token))?);
        if wanted.approve { merged.context("it is approved now, but not merged") } else { merged }
    }

    /// Merges what the user has approved, in the name of the app.
    pub fn merge_approved(&self, at: &Repository, number: u64) -> Result<Merged> {
        let bot = self.bot(at)?;
        let user = self.user()?;
        let variables = variables(at, number, &user);
        let answer = http::json(bot.ask(|token| graphql::send(self.site, token, QUERY, &variables))?)?;
        let rules = found(answer)?;
        may_be_merged(&rules.pull, number, &user)?;
        let page = page(self.site, at, number);
        check(bot.ask(|token| merge(&page, &rules.pull.commit, rules.way(), token))?)?;
        Ok(Merged { url: rules.pull.url, base: rules.pull.base, by: bot.name })
    }

    /// The name of the user on GitHub.
    fn user(&self) -> Result<String> {
        let user = self.login()?.context("GitHub isn't connected")?.user;
        Ok(user.context("GitHub wants the user to sign in again, in the PRs tab of the app")?.name)
    }
}

/// Whether an agent may do it. GitHub asks for an approval only where the user has set that up, takes anybody's who can write
/// there, and may keep one after other commits came.
fn may_be_merged(pull: &Standing, number: u64, user: &str) -> Result<()> {
    ensure!(pull.state == State::Open, "#{number} isn't open anymore");
    match pull.obstacle() {
        Some(Obstacle::Draft) => bail!("#{number} is a draft"),
        Some(_) => bail!(
            "#{number} conflicts with {base}. Merge {base} into its branch, solve that, and push it with `sidestack pr push`. \
             Then the user has to approve it again",
            base = pull.base
        ),
        None => {}
    }
    let why = match pull.approval(user) {
        Approval::Given => return Ok(()),
        Approval::Own => bail!(
            "#{number} is {user}'s own, and GitHub lets nobody approve their own. They can merge it in the PRs tab of the app"
        ),
        Approval::Outdated => "approved it before its last commits came",
        Approval::ChangesRequested => "wants something changed",
        Approval::Missing => "hasn't approved it",
    };
    bail!(
        "{user} {why}. Ask them to look at #{number} in the PRs tab of the app and click “Approve”. Don't do it for them"
    )
}
