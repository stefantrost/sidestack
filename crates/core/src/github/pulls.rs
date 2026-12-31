//! Open pull requests, and what one of them changes and what was said about it.

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::{Deserialize, Deserializer};
use serde_json::json;

use super::bot::Bot;
use super::graphql::Answer;
use super::http::{agent, refusal};
use super::{GitHub, Repository};
use crate::text;

/// Bytes of changes that are read.
const MOST: u64 = 32 << 20;

/// The open pull requests of a repository.
#[derive(Debug, Clone)]
pub enum Found {
    /// GitHub doesn't show the repository to the user's app.
    Hidden,
    Open {
        /// The latest first.
        pulls: Vec<Summary>,
        /// How many there are, also those that aren't listed.
        count: usize,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct Summary {
    pub number: u64,
    #[serde(deserialize_with = "clean")]
    pub title: String,
    /// Its page.
    pub url: String,
    #[serde(deserialize_with = "name")]
    pub author: String,
    /// Whether they can write in the repository.
    #[serde(default, deserialize_with = "is_member")]
    pub is_by_member: bool,
    /// Whether its code comes from another repository, where others can write.
    #[serde(default)]
    pub is_from_fork: bool,
    pub state: State,
    pub is_draft: bool,
    pub updated: Timestamp,
    /// Lines.
    pub added: usize,
    pub removed: usize,
    /// The branch with the changes, and the one they are for.
    #[serde(deserialize_with = "clean")]
    pub head: String,
    #[serde(deserialize_with = "clean")]
    pub base: String,
    /// What came of the reviews.
    pub decision: Option<Decision>,
    /// Threads that aren't resolved.
    #[serde(deserialize_with = "unresolved")]
    pub open_threads: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Decision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// A pull request with all that was said about it.
#[derive(Debug, Clone)]
pub struct Pull {
    pub about: Summary,
    /// What its author wrote about it, as Markdown.
    pub body: String,
    /// What isn't about a place in the code, the oldest first.
    pub comments: Vec<Comment>,
    pub threads: Vec<Thread>,
    /// How many comments and threads GitHub has besides these.
    pub left_out: usize,
    /// What it changes, as `git diff` prints it. `None` when that is too large for GitHub to send.
    pub patch: Option<String>,
    /// The last commit of these changes.
    pub commit: String,
    /// The last one of the branch that they are for, as of when these were pushed.
    pub base_commit: String,
    /// Whether the user can comment on it. Anybody can read a public repository, but the app has to be installed there.
    pub can_comment: bool,
}

/// Comments about a place in the code.
#[derive(Debug, Clone, Deserialize)]
pub struct Thread {
    pub id: String,
    #[serde(deserialize_with = "clean")]
    pub path: String,
    /// The last line that it is about. `None` when it is about a file, or the line is gone.
    pub line: Option<u32>,
    /// That line when the thread was begun.
    pub original_line: Option<u32>,
    pub side: Side,
    pub is_resolved: bool,
    /// Whether the code was changed since.
    pub is_outdated: bool,
    /// Whether the user can resolve it, or open it again when it is.
    #[serde(default)]
    pub can_resolve: bool,
    #[serde(default)]
    pub can_reopen: bool,
    comments: Nodes<Comment>,
}

impl Thread {
    pub fn comments(&self) -> &[Comment] {
        &self.comments.nodes
    }
}

impl Pull {
    /// Only what was written by those who can write in the repository, or by the app `us`. The rest counts as left out.
    pub fn by_members(mut self, us: &str) -> Pull {
        let is_known = |author: &str, is_member: bool| is_member || author == us;
        let is_known = |comment: &Comment| is_known(&comment.author, comment.is_by_member);
        let count = |pull: &Pull| {
            pull.comments.len() + pull.threads.iter().map(|thread| thread.comments().len()).sum::<usize>()
        };
        let before = count(&self);
        self.comments.retain(is_known);
        for thread in &mut self.threads {
            thread.comments.nodes.retain(is_known);
        }
        self.threads.retain(|thread| !thread.comments().is_empty());
        self.left_out += before - count(&self);
        if self.about.author == us {
            self.about.is_by_member = true;
        } else if !self.about.is_by_member {
            self.body.clear();
            self.about.title = format!("Pull request #{}", self.about.number);
            self.about.head = "a branch of theirs".into();
        }
        self
    }
}

/// Of the changes: the code before or after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Side {
    Left,
    Right,
}

impl Side {
    /// As GitHub calls it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Side::Left => "LEFT",
            Side::Right => "RIGHT",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Comment {
    /// To answer it.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(deserialize_with = "name")]
    pub author: String,
    /// Whether they can write in the repository.
    #[serde(default, deserialize_with = "is_member")]
    pub is_by_member: bool,
    pub time: Timestamp,
    /// Markdown.
    #[serde(deserialize_with = "clean")]
    pub body: String,
    /// What it means, when it isn't a comment only.
    #[serde(default)]
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Approved,
    ChangesRequested,
    /// It was taken back.
    Dismissed,
    /// Only its author sees it, until they send their review.
    Pending,
    #[default]
    #[serde(other)]
    None,
}

/// A part of a list, with the length of all of it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Nodes<T> {
    total_count: usize,
    nodes: Vec<T>,
}

impl<T> Nodes<T> {
    fn left_out(&self) -> usize {
        self.total_count.saturating_sub(self.nodes.len())
    }
}

fn clean<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Ok(text::clean(&String::deserialize(from)?))
}

/// Of who wrote something, as GitHub shows it. It has none for an account that is gone.
pub(super) fn name<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    struct Actor {
        login: String,
        #[serde(rename = "__typename")]
        kind: String,
    }
    Ok(match Option::<Actor>::deserialize(from)? {
        Some(Actor { login, kind }) if kind == "Bot" => format!("{login}[bot]"),
        Some(Actor { login, .. }) => login,
        None => "ghost".into(),
    })
}

/// By what GitHub says about somebody's part in the repository.
fn is_member<'de, D: Deserializer<'de>>(from: D) -> Result<bool, D::Error> {
    Ok(matches!(&*String::deserialize(from)?, "OWNER" | "MEMBER" | "COLLABORATOR"))
}

fn unresolved<'de, D: Deserializer<'de>>(from: D) -> Result<usize, D::Error> {
    #[derive(Deserialize)]
    struct Threads {
        nodes: Vec<Resolved>,
    }
    #[derive(Deserialize)]
    struct Resolved {
        is_resolved: bool,
    }
    Ok(Threads::deserialize(from)?.nodes.iter().filter(|thread| !thread.is_resolved).count())
}

const SUMMARY: &str = "number title url state is_draft: isDraft updated: updatedAt added: additions removed: deletions \
                       head: headRefName base: baseRefName decision: reviewDecision author { login __typename } \
                       is_by_member: authorAssociation is_from_fork: isCrossRepository \
                       open_threads: reviewThreads(first: 100) { nodes { is_resolved: isResolved } }";
const COMMENT: &str =
    "id: fullDatabaseId author { login __typename } is_by_member: authorAssociation time: createdAt body";

fn list_query() -> String {
    format!(
        "query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{ \
           pulls: pullRequests(states: OPEN, first: 50, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ \
             totalCount nodes {{ {SUMMARY} }} }} }} }}"
    )
}

fn pull_query() -> String {
    format!(
        "query($owner: String!, $name: String!, $number: Int!) {{ repository(owner: $owner, name: $name) {{ \
           pull: pullRequest(number: $number) {{ {SUMMARY} body commit: headRefOid base_commit: baseRefOid \
             comments(last: 50) {{ totalCount nodes {{ {COMMENT} }} }} \
             reviews(last: 50) {{ totalCount nodes {{ {COMMENT} verdict: state }} }} \
             threads: reviewThreads(last: 100) {{ totalCount nodes {{ id path line original_line: originalLine \
               side: diffSide is_resolved: isResolved is_outdated: isOutdated \
               can_resolve: viewerCanResolve can_reopen: viewerCanUnresolve \
               comments(first: 50) {{ totalCount nodes {{ {COMMENT} verdict: state }} }} }} }} }} }} }}"
    )
}

impl GitHub<'_> {
    pub fn pulls(&self, at: &Repository) -> Result<Found> {
        #[derive(Deserialize)]
        struct Repository {
            pulls: Nodes<Summary>,
        }
        let variables = json!({"owner": at.owner, "name": at.name});
        let found: Option<Repository> = self.graphql(&list_query(), &variables)?.repository()?;
        Ok(found.map_or(Found::Hidden, |Repository { pulls }| Found::Open {
            count: pulls.total_count,
            pulls: pulls.nodes,
        }))
    }

    pub fn pull(&self, at: &Repository, number: u64) -> Result<Pull> {
        let said = read(
            self.graphql(&pull_query(), &json!({"owner": at.owner, "name": at.name, "number": number}))?,
        )?;
        let patch = self.patch(at, number)?;
        // When that can't be known, trying tells.
        let can_comment = self.rights(at).map_or(true, |rights| rights.can_comment);
        Ok(Pull { patch, can_comment, ..said })
    }

    fn patch(&self, at: &Repository, number: u64) -> Result<Option<String>> {
        let page = format!("{}/repos/{}/{}/pulls/{number}", self.site.api, at.owner, at.name);
        let mut reply = self.ask(|token| {
            let request = agent().get(&page).header("Accept", "application/vnd.github.diff");
            Ok(request.header("Authorization", format!("Bearer {token}")).call()?)
        })?;
        match reply.status().as_u16() {
            200 => {
                let bytes = reply.body_mut().with_config().limit(MOST).read_to_vec()?;
                Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
            }
            406 => Ok(None),
            _ => Err(refusal(reply)),
        }
    }
}

impl Bot<'_> {
    /// A pull request without what it changes.
    pub fn said(&self, number: u64) -> Result<Pull> {
        let at = self.at;
        read(self.graphql(&pull_query(), &json!({"owner": at.owner, "name": at.name, "number": number}))?)
    }
}

/// The answer to [`pull_query`].
#[derive(Deserialize)]
struct Place {
    pull: Said,
}

#[derive(Deserialize)]
struct Said {
    #[serde(flatten)]
    about: Summary,
    #[serde(deserialize_with = "clean")]
    body: String,
    commit: String,
    base_commit: String,
    comments: Nodes<Comment>,
    reviews: Nodes<Comment>,
    threads: Nodes<Thread>,
}

/// What was said on a pull request, from the answer to [`pull_query`].
fn read(answer: Answer) -> Result<Pull> {
    let found: Option<Place> = answer.repository()?;
    let Said { about, body, commit, base_commit, comments, reviews, threads } =
        found.context("GitHub doesn't show it anymore")?.pull;
    let in_threads: usize = threads.nodes.iter().map(|thread| thread.comments.left_out()).sum();
    let left_out = comments.left_out() + reviews.left_out() + threads.left_out() + in_threads;
    // A review without words only holds the comments in its threads together.
    let reviews = reviews.nodes.into_iter().filter(|r| !r.body.is_empty() || r.verdict != Verdict::None);
    let mut comments: Vec<Comment> = comments.nodes.into_iter().chain(reviews).collect();
    comments.sort_by_key(|comment| comment.time);
    Ok(Pull {
        about,
        body,
        comments,
        threads: threads.nodes,
        left_out,
        patch: None,
        commit,
        base_commit,
        can_comment: true,
    })
}
