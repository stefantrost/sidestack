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

/// What GitHub says is merged.
struct Merges {
    past: Vec<Past>,
    /// The name of the user's app there.
    app: String,
}

impl Merges {
    /// Whether nobody needs a branch anymore that is at this commit. Those of agents are only for one pull request. The user
    /// may go on with one of their own after it was merged.
    fn end(&self, branch: &str, commit: &str) -> bool {
        self.past.iter().any(|pull| pull.author == self.app && pull.had(branch, commit))
    }

    /// The same for a folder. When its branch stays, it does, too: somebody may have made it to go on there.
    fn end_folder(&self, tree: &Worktree) -> bool {
        match &tree.branch {
            Some(branch) => self.end(branch, &tree.commit),
            None => self.past.iter().any(|pull| tree.reviews() == Some(pull.number)),
        }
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
    let merges = Merges { past, app: format!("{app}[bot]") };
    let done: Vec<&Worktree> = left.folders.iter().filter(|tree| merges.end_folder(tree)).collect();
    let folders = if done.is_empty() { 0 } else { delete(dir, &done, &agents()?)? };
    let gone = left.branches.iter().filter(|branch| merges.end(&branch.name, &branch.commit));
    Ok(folders + gone.filter(|branch| git::delete_branch(dir, &branch.name, &branch.commit).is_ok()).count())
}

/// Deletes these folders with their branches, but those that are in use or have something new.
fn delete(dir: &Path, done: &[&Worktree], agents: &[Agent]) -> Result<usize> {
    let mut count = 0;
    for tree in done {
        let is_in_use = agents.iter().any(|agent| agent.cwd.starts_with(&tree.path));
        if is_in_use || worktrees::loss(tree)?.is_some() {
            continue;
        }
        // What git doesn't delete stays, such as a locked one. The bin in the Plan tab says why.
        count += usize::from(worktrees::delete(dir, tree, true).is_ok());
    }
    Ok(count)
}
