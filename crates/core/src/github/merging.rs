//! Approving and merging a pull request. The user does both with a click, in their name. An agent can merge what the user has
//! approved, in the name of the app, and approves only in the name that the user has chosen for that. See decisions 79 and 83.

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::bot::Need;
use super::graphql::Answer;
use super::http::{Reply, agent, refusal};
use super::pulls::{Decision, State};
use super::{Bot, GitHub, Repository, Site};
use crate::config::Approvals;

/// How the approval of an agent begins, whoever's name it is in. It tells it from a click of the user.
const BY_AGENT: &str = "**Approved by an agent**";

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
    /// What they said about it as it is now was dismissed. Such a review doesn't tell whether it was a yes or a no.
    Dismissed,
    /// An agent approved it as it is now, in their name.
    ByAgent,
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

/// One that an agent has approved.
#[derive(Debug)]
pub struct Approved {
    pub url: String,
    /// Who GitHub says it was.
    pub by: String,
    pub next: Next,
}

/// What it takes to merge a pull request that an agent has approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Nothing more: an agent can do it.
    Merge,
    /// The user has to approve it themselves first.
    Approval,
    /// It is the user's own. They can't approve it, so only they can merge it.
    User,
}

const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $user: String!) { \
    repository(owner: $owner, name: $name) { \
      merge: mergeCommitAllowed squash: squashMergeAllowed \
      pull: pullRequest(number: $number) { \
        url state base: baseRefName commit: headRefOid is_draft: isDraft mergeable status: mergeStateStatus \
        author { login kind: __typename } \
        reviews(author: $user, last: 1, states: [APPROVED, CHANGES_REQUESTED, DISMISSED]) { \
          nodes { state body commit { oid } } } } } }";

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
    #[serde(default)]
    body: String,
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
            "APPROVED" if !is_last => Approval::Outdated,
            "APPROVED" if review.body.starts_with(BY_AGENT) => Approval::ByAgent,
            "APPROVED" => Approval::Given,
            "CHANGES_REQUESTED" => Approval::ChangesRequested,
            // GitHub itself may dismiss those of older commits when new ones come.
            "DISMISSED" if is_last => Approval::Dismissed,
            _ => Approval::Missing,
        }
    }

    /// Whether an approval by an agent is the user's, or else the app's. GitHub lets nobody approve their own.
    fn is_for_user(&self, user: &str, app: &str, approvals: Approvals) -> Result<bool> {
        let is_by_app = |author: &Author| author.kind == "Bot" && format!("{}[bot]", author.login) == app;
        let approval = self.approval(user);
        if approvals == Approvals::User && approval != Approval::Own {
            return match approval {
                Approval::Given | Approval::ByAgent => bail!("{user} has approved it already"),
                Approval::ChangesRequested => {
                    bail!("{user} wants something changed, and only they can take that back")
                }
                Approval::Dismissed => bail!(
                    "the review by {user} of its last commit was dismissed, so only they can approve that one. Ask them to look at \
                     it in the PRs tab of the app and click “Approve”"
                ),
                _ => Ok(true),
            };
        }
        ensure!(
            !self.author.as_ref().is_some_and(is_by_app),
            "it is by {app}, and GitHub lets nobody approve their own. Ask {user} to look at it in the PRs tab of the app and \
             click “Approve”"
        );
        Ok(false)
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

/// Writes an approval with this token.
fn approve(page: &str, review: &Value, token: &str) -> Result<Reply> {
    let post = agent().post(format!("{page}/reviews")).header("Accept", "application/vnd.github+json");
    Ok(post.header("Authorization", format!("Bearer {token}")).send_json(review)?)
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
            let review = json!({"commit_id": wanted.commit, "event": "APPROVE"});
            check(self.ask(|token| approve(&page, &review, token))?)?;
        }
        let Some(way) = wanted.merge else { return Ok(()) };
        let merged = check(self.ask(|token| merge(&page, &wanted.commit, way, token))?);
        if wanted.approve { merged.context("it is approved now, but not merged") } else { merged }
    }

    /// Approves the pull request for an agent, which has looked at it up to `commit`. `why` is what it has checked.
    pub fn approve_for_agent(
        &self,
        bot: &Bot,
        number: u64,
        commit: &str,
        why: &str,
        approvals: Approvals,
    ) -> Result<Approved> {
        let user = self.user()?;
        let pull = found(bot.graphql(QUERY, &variables(bot.at, number, &user))?)?.pull;
        let is_for_user = pull.is_for_user(&user, &bot.name, approvals)?;
        let whose = if is_for_user { format!(" in the name of {user}") } else { String::new() };
        let body = format!("{BY_AGENT}{whose}, up to {}\n\n{why}", &commit[..7]);
        let review = json!({"commit_id": commit, "event": "APPROVE", "body": body});
        let page = page(self.site, bot.at, number);
        let send = |token: &str| approve(&page, &review, token);
        check(if is_for_user { self.ask(send)? } else { bot.ask(send)? })?;
        let next = match pull.approval(&user) {
            Approval::Own => Next::User,
            Approval::Given => Next::Merge,
            _ if is_for_user => Next::Merge,
            _ => Next::Approval,
        };
        let by = if is_for_user { user } else { bot.name.clone() };
        Ok(Approved { url: pull.url, by, next })
    }

    /// Merges what the user has approved, in the name of the app. By `approvals`, an agent may have done that for them.
    pub fn merge_approved(&self, at: &Repository, number: u64, approvals: Approvals) -> Result<Merged> {
        let bot = self.bot(at, Need::Push)?;
        let user = self.user()?;
        let answer = bot.graphql(QUERY, &variables(at, number, &user))?;
        let rules = found(answer)?;
        may_be_merged(&rules.pull, number, &user, approvals)?;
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
fn may_be_merged(pull: &Standing, number: u64, user: &str, approvals: Approvals) -> Result<()> {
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
        Approval::ByAgent if approvals == Approvals::User => return Ok(()),
        Approval::ByAgent => "hasn't approved it. An agent did in their name, which they don't allow anymore",
        Approval::Own => bail!(
            "#{number} is {user}'s own, and GitHub lets nobody approve their own. They can merge it in the PRs tab of the app"
        ),
        Approval::Outdated => "approved it before its last commits came",
        Approval::ChangesRequested => "wants something changed",
        Approval::Dismissed => "hasn't approved it since their review of its last commit was dismissed",
        Approval::Missing => "hasn't approved it",
    };
    bail!(
        "{user} {why}. Ask them to look at #{number} in the PRs tab of the app and click “Approve”. Don't do it for them"
    )
}
