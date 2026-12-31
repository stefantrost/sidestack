//! Cleaning up after a merge: the folders and branches on this computer that merged pull requests have left. See decision 84.

use std::path::Path;

use anyhow::Result;

use crate::agents::Agent;
use crate::facts::Facts;
use crate::git::{self, Branch, Git};
use crate::github::past::Past;
use crate::github::{GitHub, Repository};
use crate::worktrees::{self, Worktree};

/// What may be left of pull requests.
struct Left {
    folders: Vec<Worktree>,
    /// Those that no folder has checked out, without the main one.
    branches: Vec<Branch>,
}

impl Left {
    fn read(dir: &Path, git: &Git) -> Result<Left> {
        let folders = worktrees::read(dir, &worktrees::look(dir)?, &git.merged)?;
        let mut branches = git::branches(dir)?;
        branches.retain(|branch| !branch.is_checked_out && !git.is_main(&branch.name));
        Ok(Left { folders, branches })
    }

    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.branches.is_empty()
    }
}

/// Deletes them, and returns how many. What would be lost stays, and so does a folder with an agent in it: a later time
/// gets it. `agents` finds those that run now.
pub(crate) fn clean(
    github: &GitHub,
    facts: &Facts,
    agents: impl FnOnce() -> Result<Vec<Agent>>,
) -> Result<usize> {
    let (Some(git), Some(at)) = (&facts.git, Repository::of(facts)) else { return Ok(0) };
    let dir = &facts.project.path;
    // The user may have moved it since the facts were read.
    if !dir.is_dir() || Left::read(dir, git)?.is_empty() {
        return Ok(0);
    }
    let Some(app) = github.connection()?.filter(|it| it.user.is_some()).map(|it| it.app) else {
        return Ok(0);
    };
    // Without an answer, a later time does it. Why there is none is in the PRs tab.
    let Ok(past) = github.past(&at) else { return Ok(0) };

    // Again, as somebody may have committed while GitHub was asked.
    let left = Left::read(dir, git)?;
    let app = format!("{app}[bot]");
    let done = left.folders.iter().filter_map(|tree| Some((tree, merge_of(tree, &past)?)));
    let done: Vec<(&Worktree, &Past)> = done.collect();
    let folders = if done.is_empty() { 0 } else { delete(dir, &done, &agents()?, &app)? };
    // The user may go on with a branch of their own after it was merged. Those of agents are only for one pull request.
    let is_done = |branch: &&Branch| {
        past.iter().any(|pull| pull.author == app && pull.had(&branch.name, &branch.commit))
    };
    let gone = left.branches.iter().filter(is_done);
    Ok(folders + gone.filter(|branch| git::delete_branch(dir, &branch.name, &branch.commit).is_ok()).count())
}

/// The merged pull request that has all the work in a folder, or that it was made to review.
fn merge_of<'a>(tree: &Worktree, past: &'a [Past]) -> Option<&'a Past> {
    past.iter().find(|pull| match &tree.branch {
        Some(branch) => pull.had(branch, &tree.commit),
        None => tree.reviews() == Some(pull.number),
    })
}

/// Deletes the folders that nobody needs anymore, with their branches if those are by the `app`.
fn delete(dir: &Path, done: &[(&Worktree, &Past)], agents: &[Agent], app: &str) -> Result<usize> {
    let mut count = 0;
    for (tree, pull) in done {
        let is_in_use = agents.iter().any(|agent| agent.cwd.starts_with(&tree.path));
        if is_in_use || worktrees::loss(tree)?.is_some() {
            continue;
        }
        // What git doesn't delete stays, such as a locked one. The bin in the Plan tab says why.
        count += usize::from(worktrees::delete(dir, tree, pull.author == app).is_ok());
    }
    Ok(count)
}
