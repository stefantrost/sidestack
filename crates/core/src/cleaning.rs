//! Cleaning up after a merge: the folders and branches on this computer that merged pull requests have left. See decision 84.

use anyhow::Result;

use crate::agents::Agent;
use crate::facts::Facts;
use crate::git::{self, Branch};
use crate::github::past::Past;
use crate::github::{GitHub, Repository};
use crate::worktrees::{self, Worktree};

/// Deletes them, and returns how many. What would be lost stays, and so does a folder with an agent in it: a later time
/// gets it. `agents` finds those that run now.
pub(crate) fn clean(
    github: &GitHub,
    facts: &Facts,
    agents: impl FnOnce() -> Result<Vec<Agent>>,
) -> Result<usize> {
    let (Some(git), Some(at)) = (&facts.git, Repository::of(facts)) else { return Ok(0) };
    let dir = &facts.project.path;
    let trees = worktrees::read(dir, &worktrees::look(dir)?, &git.merged)?;
    let branches = git::branches(dir)?;
    let is_loose = |branch: &&Branch| !branch.is_checked_out && !git.is_main(&branch.name);
    let loose: Vec<&Branch> = branches.iter().filter(is_loose).collect();
    if trees.is_empty() && loose.is_empty() {
        return Ok(0);
    }
    let Some(app) = github.connection()?.filter(|it| it.user.is_some()).map(|it| it.app) else {
        return Ok(0);
    };
    // Without an answer, a later time does it. Why there is none is in the PRs tab.
    let Ok(past) = github.past(&at) else { return Ok(0) };

    let done: Vec<Worktree> = trees.into_iter().filter(|tree| is_merged(tree, &branches, &past)).collect();
    let folders = if done.is_empty() { 0 } else { delete(facts, &done, &agents()?)? };
    let app = format!("{app}[bot]");
    // The user may go on with a branch of their own after it was merged. Those of agents are only for one pull request.
    let by_agents: Vec<&Past> = past.iter().filter(|pull| pull.author == app).collect();
    let is_done = |branch: &&&Branch| by_agents.iter().any(|pull| pull.had(&branch.name, &branch.commit));
    let gone = loose.iter().filter(is_done).filter(|branch| git::delete_branch(dir, &branch.name).is_ok());
    Ok(folders + gone.count())
}

/// Whether the work in a folder is in a pull request that is merged, or was the review of one.
fn is_merged(tree: &Worktree, branches: &[Branch], past: &[Past]) -> bool {
    match &tree.branch {
        Some(name) => {
            let branch = branches.iter().find(|branch| branch.name == *name);
            branch.is_some_and(|branch| past.iter().any(|pull| pull.had(name, &branch.commit)))
        }
        None => tree.reviews().is_some_and(|number| past.iter().any(|pull| pull.number == number)),
    }
}

/// Deletes those that nobody needs anymore.
fn delete(facts: &Facts, trees: &[Worktree], agents: &[Agent]) -> Result<usize> {
    let mut count = 0;
    for tree in trees {
        let is_in_use = agents.iter().any(|agent| agent.cwd.starts_with(&tree.path));
        // What git doesn't delete stays, such as a locked one. The bin in the Plan tab says why.
        if !is_in_use
            && worktrees::loss(tree)?.is_none()
            && worktrees::delete(&facts.project.path, tree, true).is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}
