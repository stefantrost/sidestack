//! What the user writes on a pull request, and what an agent answers. Each comment is sent at once, in the name of the user or
//! of their app.

use anyhow::Result;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use super::http::{self, Reply, agent};
use super::pulls::Side;
use super::{Bot, GitHub, Repository, Site};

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

/// A comment on its way: the page that takes it, and what that gets.
struct Letter {
    page: String,
    request: Value,
}

impl Letter {
    fn new(site: &Site, at: &Repository, number: u64, place: &Place, body: &str) -> Letter {
        let repository = format!("{}/repos/{}/{}", site.api, at.owner, at.name);
        let (page, request) = match place {
            Place::Lines(lines) => (format!("{repository}/pulls/{number}/comments"), lines.request(body)),
            Place::Thread { first, .. } => {
                (format!("{repository}/pulls/{number}/comments/{first}/replies"), json!({"body": body}))
            }
            Place::Whole => (format!("{repository}/issues/{number}/comments"), json!({"body": body})),
        };
        Letter { page, request }
    }

    fn send(&self, token: &str) -> Result<Reply> {
        let post = agent().post(&self.page).header("Accept", "application/vnd.github+json");
        Ok(post.header("Authorization", format!("Bearer {token}")).send_json(&self.request)?)
    }
}

impl GitHub<'_> {
    /// Writes a comment on a pull request.
    pub fn comment(&self, at: &Repository, number: u64, place: &Place, body: &str) -> Result<()> {
        let letter = Letter::new(self.site, at, number, place, body);
        http::json::<IgnoredAny>(self.ask(|token| letter.send(token))?)?;
        Ok(())
    }

    /// Marks a thread as resolved, or opens it again. Only GraphQL can.
    pub fn resolve(&self, thread: &str, is_resolved: bool) -> Result<()> {
        self.graphql(resolving(is_resolved), &json!({"thread": thread}))?.done()
    }
}

impl Bot<'_> {
    /// The same in the name of the app.
    pub fn comment(&self, number: u64, place: &Place, body: &str) -> Result<()> {
        let letter = Letter::new(self.site, self.at, number, place, body);
        http::json::<IgnoredAny>(self.ask(|token| letter.send(token))?)?;
        Ok(())
    }

    /// Marks a thread as resolved. GitHub refuses that unless the app may also push.
    pub fn resolve(&self, thread: &str) -> Result<()> {
        self.graphql(resolving(true), &json!({"thread": thread}))?.done()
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
