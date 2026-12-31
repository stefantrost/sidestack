//! Agents on branches of their own, each in a folder of its own: starting them, going on there, and cleaning up.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use sidestack_core::sessions::Session;
use sidestack_core::todo::{self, Ticket};
use sidestack_core::tools::Tool;
use sidestack_core::worktrees::Worktree;
use sidestack_core::{Agent, Facts};

use super::reviewing::Asked;
use super::{App, News};

/// How long it can take until an agent that was started is seen.
const SOON: Duration = Duration::from_secs(60);

/// What an agent was just started for.
#[derive(Default)]
pub struct Starting {
    /// By the project's key and their title.
    tickets: Vec<(String, String, Instant)>,
    pub(super) reviews: Vec<Asked>,
}

impl App {
    /// Whether the project shown can have such folders: git makes them from a commit.
    pub fn can_branch(&self) -> bool {
        self.project().and_then(|facts| facts.git.as_ref()).is_some_and(|git| git.last_commit.is_some())
    }

    pub fn worktrees(&self) -> &[Worktree] {
        self.project().map_or(&[], |facts| &facts.worktrees)
    }

    /// The folder for a ticket, once there was one.
    pub fn worktree_for(&self, ticket: &Ticket) -> Option<&Worktree> {
        self.worktrees().iter().find(|tree| tree.is_for(&ticket.title))
    }

    pub fn agent_at(&self, tree: &Worktree) -> Option<&Agent> {
        self.agents_here().find(|agent| agent.cwd.starts_with(&tree.path))
    }

    /// The last session in such a folder that can go on.
    pub fn session_at(&self, tree: &Worktree) -> Option<&Session> {
        let sessions = self.project().into_iter().flat_map(|facts| &facts.sessions);
        sessions.filter(|session| session.cwd.starts_with(&tree.path)).find(|session| session.id.is_some())
    }

    /// Whether an agent is at this ticket, in a folder of its own.
    pub fn is_under_way(&self, ticket: &Ticket) -> bool {
        let is_starting = self.starting.tickets.iter().any(|(project, title, since)| {
            Some(project) == self.selected.as_ref() && *title == ticket.title && since.elapsed() < SOON
        });
        is_starting || self.worktree_for(ticket).is_some_and(|tree| self.agent_at(tree).is_some())
    }

    /// Has an agent do a ticket on a branch of its own.
    pub(super) fn start_ticket_on_branch(&mut self, ticket: &Ticket, tool: Tool) {
        let Some(project) = self.selected.clone() else { return };
        self.starting.tickets.push((project, ticket.title.clone(), Instant::now()));
        let message = todo::message(ticket);
        let command = move |rules: &Path| tool.command_with(&message, rules);
        self.open_on_branch(Some(ticket.title.clone()), command);
    }

    /// Starts an agent on a branch of its own, for work that the user tells it.
    pub fn start_on_branch(&mut self, tool: Tool) {
        self.open_on_branch(None, move |rules| tool.with_rules(tool.command(), rules));
    }

    fn open_on_branch(
        &mut self,
        about: Option<String>,
        command: impl FnOnce(&Path) -> String + Send + 'static,
    ) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let open = self.outside.open;
        self.show_in_terminal("Can't start the agent", move |key| {
            let made = sidestack.branch_for(&facts, about.as_deref())?;
            open(key, &made.path, Some(&command(&sidestack.ticket_rules()?)))
        });
    }

    /// Lets a ticket be started again whose agent didn't start.
    pub(super) fn forget_starting(&mut self) {
        self.starting.tickets.clear();
    }

    /// Goes on in such a folder: with the agent that is open there, its last session, or a shell.
    pub fn go_on_at(&mut self, name: &str) {
        let Some(tree) = self.worktrees().iter().find(|tree| tree.name == name).cloned() else { return };
        if let Some(agent) = self.agent_at(&tree).cloned() {
            let go_to = self.outside.go_to;
            return self.show_in_terminal("Can't go to the agent", move |_| go_to(&agent));
        }
        let last = self.session_at(&tree);
        if let Some((tool, dir, command)) = last.and_then(|s| Some((s.tool, s.cwd.clone(), s.resume()?))) {
            return self.continue_session(dir, tool, command);
        }
        let open = self.outside.open;
        self.show_in_terminal("Can't open a terminal", move |key| open(key, &tree.path, None));
    }

    /// Has the folders and branches deleted that merged pull requests have left, in all projects.
    pub(super) fn clean_up(&mut self) {
        self.clean_up_in(|_| true);
    }

    /// The same in the projects whose agents aren't as `before`: one may have merged something, or have left its folder.
    pub(super) fn clean_up_after(&mut self, before: &[Agent]) {
        // Not `since`: for some, that is another time after each step.
        let is_same = |a: &Agent, b: &Agent| (a.pid, a.state, &a.cwd) == (b.pid, b.state, &b.cwd);
        let is_in = |agent: &Agent, others: &[Agent]| others.iter().any(|other| is_same(agent, other));
        let left = before.iter().filter(|agent| !is_in(agent, &self.agents));
        let new = self.agents.iter().filter(|agent| !is_in(agent, before));
        let projects: HashSet<String> = left.chain(new).map(|agent| agent.project.clone()).collect();
        self.clean_up_in(|facts| projects.contains(&facts.project.key()));
    }

    fn clean_up_in(&mut self, is_wanted: impl Fn(&Facts) -> bool) {
        let Some(sidestack) = self.sidestack.clone().filter(|_| self.github.is_signed_in()) else { return };
        let projects = self.projects.iter().flatten().filter(|facts| is_wanted(facts));
        let projects: Vec<Arc<Facts>> = projects.cloned().collect();
        if projects.is_empty() {
            return;
        }
        let (agents, turn, outbox) = (self.outside.agents, self.underway.cleaning.clone(), self.outbox());
        self.background("clean up after merges", move || {
            // Two at once would get in each other's way.
            let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
            let mut problem = None;
            for facts in &projects {
                let name = &facts.project.name;
                match sidestack.clean_up(facts, || agents(&sidestack)) {
                    Ok(0) => {}
                    Ok(_) => _ = outbox.send(News::Changed),
                    Err(e) => problem = Some(format!("Can't clean up after a merge in {name}: {e:#}")),
                }
            }
            problem.map(News::Failed)
        });
    }

    /// Deletes such a folder. Fails when something in it isn't committed.
    pub fn remove_worktree(&mut self, name: &str) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.error = None;
        let name = name.to_owned();
        self.background("delete the folder", move || {
            Some(match sidestack.remove_worktree(&facts, &name) {
                Ok(()) => News::Changed,
                Err(e) => News::Failed(format!("Can't delete the folder {name}: {e:#}")),
            })
        });
    }
}
