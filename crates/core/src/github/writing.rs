//! What the user writes on a pull request. Each comment is sent at once, in their name.

use anyhow::{Result, bail};
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::http::{self, agent};
use super::pulls::Side;
use super::{GitHub, Repository};
use crate::text;

/// What a comment is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Lines of the changes. Begins a thread there.
    Lines(Lines),
    /// Goes on with a thread, by its id and that of its first comment.
    Thread { id: String, first: String },
    /// The pull request as a whole.
    Whole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    /// The one whose changes the user saw.
    pub commit: String,
    pub path: String,
    /// The first one, and the last. They can be on both sides of the changes.
    pub from: (Side, u32),
    pub to: (Side, u32),
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Left => "LEFT",
            Side::Right => "RIGHT",
        }
    }
}

impl Lines {
    /// What GitHub wants to know about them, with the comment.
    fn request(&self, body: &str) -> Value {
        let ((side, line), (from_side, from)) = (self.to, self.from);
        let mut request = json!({
            "body": body, "commit_id": self.commit, "path": self.path, "side": side.name(), "line": line,
        });
        // Refused for a single line.
        if self.from != self.to {
            (request["start_side"], request["start_line"]) = (from_side.name().into(), from.into());
        }
        request
    }
}

impl GitHub<'_> {
    /// Writes a comment on a pull request.
    pub fn comment(&self, at: &Repository, number: u64, place: &Place, body: &str) -> Result<()> {
        let repository = format!("{}/repos/{}/{}", self.site.api, at.owner, at.name);
        let (page, request) = match place {
            Place::Lines(lines) => (format!("{repository}/pulls/{number}/comments"), lines.request(body)),
            Place::Thread { first, .. } => {
                (format!("{repository}/pulls/{number}/comments/{first}/replies"), json!({"body": body}))
            }
            Place::Whole => (format!("{repository}/issues/{number}/comments"), json!({"body": body})),
        };
        let reply = self.ask(|token| {
            let post = agent().post(&page).header("Accept", "application/vnd.github+json");
            Ok(post.header("Authorization", format!("Bearer {token}")).send_json(&request)?)
        })?;
        http::json::<IgnoredAny>(reply)?;
        Ok(())
    }

    /// Marks a thread as resolved, or opens it again. Only GraphQL can.
    pub fn resolve(&self, thread: &str, is_resolved: bool) -> Result<()> {
        let answer = self.graphql(resolving(is_resolved), json!({"thread": thread}))?;
        if let Some(problem) = answer.errors.first() {
            bail!("GitHub answered: {}", text::clean(&problem.message));
        }
        Ok(())
    }
}

fn resolving(is_resolved: bool) -> &'static str {
    match is_resolved {
        true => {
            "mutation($thread: ID!) { resolveReviewThread(input: {threadId: $thread}) { thread { id } } }"
        }
        false => {
            "mutation($thread: ID!) { unresolveReviewThread(input: {threadId: $thread}) { thread { id } } }"
        }
    }
}
