//! Pull requests that are merged, to tell what they have left on this computer.

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use super::pulls::name;
use super::{GitHub, Repository};

/// Enough of the latest: it is asked often, so what is older was seen before.
const QUERY: &str = "query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { \
    pulls: pullRequests(states: MERGED, first: 50, orderBy: {field: UPDATED_AT, direction: DESC}) { nodes { \
      number branch: headRefName is_from_fork: isCrossRepository author { login __typename } \
      commits(last: 100) { nodes { commit { oid } } } } } } }";

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
struct Entry {
    commit: Commit,
}

#[derive(Deserialize)]
struct Commit {
    oid: String,
}

/// One that is merged.
#[derive(Deserialize)]
pub(crate) struct Past {
    pub number: u64,
    #[serde(deserialize_with = "name")]
    pub author: String,
    branch: String,
    is_from_fork: bool,
    commits: Nodes<Entry>,
}

impl Past {
    /// Whether it had all of this branch, whose last commit here is `tip`. By its commits, as GitHub may have made one new
    /// commit out of them. A branch of a fork can have the same name by chance.
    pub fn had(&self, branch: &str, tip: &str) -> bool {
        !self.is_from_fork
            && self.branch == branch
            && self.commits.nodes.iter().any(|it| it.commit.oid == tip)
    }
}

impl GitHub<'_> {
    /// None when GitHub doesn't show the repository.
    pub fn past(&self, at: &Repository) -> Result<Vec<Past>> {
        #[derive(Deserialize)]
        struct Repository {
            pulls: Nodes<Past>,
        }
        let answer = self.graphql(QUERY, &json!({"owner": at.owner, "name": at.name}))?;
        let found: Option<Repository> = answer.repository()?;
        Ok(found.map_or_else(Vec::new, |found| found.pulls.nodes))
    }
}
