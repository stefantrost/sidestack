//! GitHub's GraphQL API, which knows more about pull requests than the other one.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::http::{self, Reply, agent};
use super::{GitHub, Site};
use crate::text;

/// What comes of a query.
#[derive(Deserialize)]
pub struct Answer {
    #[serde(default)]
    data: Value,
    #[serde(default)]
    errors: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(rename = "type", default)]
    kind: String,
    message: String,
}

impl Problem {
    fn fail<T>(&self) -> Result<T> {
        bail!("GitHub answered: {}", text::clean(&self.message))
    }
}

impl Answer {
    /// The `repository` that was asked for. `None` when GitHub doesn't show it.
    pub fn repository<T: DeserializeOwned>(mut self) -> Result<Option<T>> {
        match self.errors.first() {
            Some(problem) if matches!(&*problem.kind, "NOT_FOUND" | "FORBIDDEN") => Ok(None),
            Some(problem) => problem.fail(),
            None => {
                let found = self.data.get_mut("repository").map(Value::take).unwrap_or_default();
                serde_json::from_value(found).context("GitHub's answer has another form than expected")
            }
        }
    }

    /// Fails when GitHub didn't do what it was told.
    pub fn done(self) -> Result<()> {
        self.errors.first().map_or(Ok(()), Problem::fail)
    }
}

/// Asks with this token.
pub fn send(site: &Site, token: &str, query: &str, variables: &Value) -> Result<Reply> {
    let post = agent().post(format!("{}/graphql", site.api));
    let post = post.header("Authorization", format!("Bearer {token}"));
    Ok(post.send_json(json!({"query": query, "variables": variables}))?)
}

impl GitHub<'_> {
    /// Asks in the user's name.
    pub fn graphql(&self, query: &str, variables: &Value) -> Result<Answer> {
        http::json(self.ask(|token| send(self.site, token, query, variables))?)
    }
}
