//! Coding agents running right now, in whatever terminal.
//!
//! The user's other projects have agents too. Only an agent's folder is looked at before it is
//! known to be in one of the groups; everything else about it is read after that.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::Timestamp;
use serde::Deserialize;

use crate::databases::Database;
use crate::sessions::Tool;
use crate::store;
use crate::terminals::{self, Processes};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Waits for the user's permission or answer.
    Waiting,
    Working,
    /// Finished its turn.
    Idle,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// Key of the project it runs in.
    pub project: String,
    /// `None` for an agent Sidestack doesn't know.
    pub tool: Option<Tool>,
    pub state: State,
    /// When it got into this state.
    pub since: Option<Timestamp>,
    pub cwd: PathBuf,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// A block in Tern, by id.
    Tern(u64),
    Process {
        pid: u32,
        /// Without `/dev/`.
        tty: String,
    },
}

/// The groups' folders, to tell which project a folder belongs to.
pub struct Scope {
    root: PathBuf,
    groups: Vec<String>,
}

impl Scope {
    pub fn new(root: &Path, groups: &[String]) -> Scope {
        // Processes report their folder with links resolved.
        let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        Scope { root, groups: groups.to_vec() }
    }

    fn project(&self, cwd: &Path) -> Option<String> {
        let mut parts = cwd.strip_prefix(&self.root).ok()?.components();
        let (group, name) = (parts.next()?.as_os_str().to_str()?, parts.next()?.as_os_str().to_str()?);
        self.groups.iter().any(|g| g == group).then(|| format!("{group}/{name}"))
    }
}

/// Agents in the groups, those that need the user first.
pub fn find(home: &Path, scope: &Scope) -> Result<Vec<Agent>> {
    let processes = Processes::read()?;
    let blocks = terminals::tern_agents();
    let found = processes.agents(&blocks.iter().map(|b| b.pid).collect::<Vec<_>>());
    let folders = terminals::folders(&found.iter().map(|(pid, ..)| *pid).collect::<Vec<_>>());
    let state = |tool, pid, cwd: &Path| match tool {
        Tool::Claude => {
            let note = store::read(&home.join(format!(".claude/sessions/{pid}.json"))).ok().flatten();
            note.map(ClaudeSession::state)
        }
        Tool::Opencode => Database::open(tool, home).ok().flatten()?.state(cwd).ok().flatten(),
        Tool::Omp | Tool::Pi | Tool::Hermes => None,
    };
    Ok(combine(scope, blocks, found, &folders, state))
}

/// What Tern says about an agent in one of its blocks.
#[derive(Debug, Deserialize)]
pub struct Block {
    pane: u64,
    /// The program the block was opened with, often a shell the agent was started from.
    #[serde(default)]
    pid: Option<u32>,
    cwd: PathBuf,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    omp_session_file: Option<PathBuf>,
    #[serde(default)]
    agent_command: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    running: Option<Running>,
}

#[derive(Debug, Deserialize)]
struct Running {
    line: String,
}

impl Block {
    fn tool(&self) -> Option<Tool> {
        if self.omp_session_file.is_some() {
            return Some(Tool::Omp);
        }
        let lines = [&self.agent_command, &self.command].into_iter().flatten();
        lines.chain(self.running.as_ref().map(|r| &r.line)).find_map(|line| terminals::agent(line))
    }
}

/// Claude Code's undocumented note on a session that is running. Anything unexpected in it means
/// that the state isn't known.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ClaudeSession {
    status: String,
    status_updated_at: Option<i64>,
}

impl ClaudeSession {
    fn state(self) -> (State, Option<Timestamp>) {
        let state = match self.status.as_str() {
            "busy" => State::Working,
            "waiting" => State::Waiting,
            "idle" => State::Idle,
            _ => State::Unknown,
        };
        (state, self.status_updated_at.and_then(|ms| Timestamp::from_millisecond(ms).ok()))
    }
}

/// `state` is asked only about agents in the groups.
fn combine(
    scope: &Scope,
    blocks: Vec<Block>,
    processes: Vec<(u32, String, Tool)>,
    folders: &BTreeMap<u32, PathBuf>,
    state: impl Fn(Tool, u32, &Path) -> Option<(State, Option<Timestamp>)>,
) -> Vec<Agent> {
    let in_tern = blocks.into_iter().filter_map(|block| {
        let project = scope.project(&block.cwd)?;
        let state = match block.state.as_deref() {
            Some("exited") => return None,
            Some("working") => State::Working,
            Some("waiting_input") => State::Waiting,
            Some("idle") => State::Idle,
            _ => State::Unknown,
        };
        let tool = block.tool();
        Some(Agent { project, tool, state, since: None, cwd: block.cwd, place: Place::Tern(block.pane) })
    });
    let elsewhere = processes.into_iter().filter_map(|(pid, tty, tool)| {
        let cwd = folders.get(&pid)?.clone();
        let project = scope.project(&cwd)?;
        let (state, since) = state(tool, pid, &cwd).unwrap_or((State::Unknown, None));
        Some(Agent { project, tool: Some(tool), state, since, cwd, place: Place::Process { pid, tty } })
    });
    let mut agents: Vec<Agent> = in_tern.chain(elsewhere).collect();
    agents.sort_by(|a, b| a.state.cmp(&b.state).then(b.since.cmp(&a.since)));
    agents
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope() -> Scope {
        Scope { root: "/home/me/Projects".into(), groups: vec!["personal".into()] }
    }

    #[test]
    fn agents_in_the_groups_are_listed_with_those_that_need_the_user_first() {
        let blocks = json!([
            {"pane": 1, "pid": 10, "cwd": "/home/me/Projects/personal/a", "state": "idle",
             "omp_session_file": "/x.jsonl", "last_message": "secret"},
            {"pane": 2, "pid": 11, "cwd": "/home/me/Projects/personal/a/sub", "state": "waiting_input",
             "agent_command": null, "running": {"line": "claude --model haiku", "ms": 3}},
            {"pane": 3, "pid": 12, "cwd": "/home/me/Projects/work/b", "state": "working"},
            {"pane": 4, "pid": 13, "cwd": "/home/me/Projects/personal/a", "state": "exited"},
        ]);
        let processes = vec![
            (20, "ttys001".to_owned(), Tool::Claude),
            (21, "ttys002".to_owned(), Tool::Claude),
            (22, "ttys003".to_owned(), Tool::Omp),
        ];
        let folders = [(20, "personal/c"), (21, "work/b"), (22, "personal")];
        let folders = folders.map(|(pid, dir)| (pid, Path::new("/home/me/Projects").join(dir))).into();
        let state = |_, pid, _: &Path| {
            assert_eq!(pid, 20, "nothing is read about sessions of other projects");
            let note = json!({"status": "busy", "statusUpdatedAt": 1_797_953_727_023_i64});
            serde_json::from_value(note).ok().map(ClaudeSession::state)
        };
        let agents = combine(&scope(), serde_json::from_value(blocks).unwrap(), processes, &folders, state);
        let seen: Vec<_> = agents.iter().map(|a| (a.project.as_str(), a.tool, a.state)).collect();
        assert_eq!(
            seen,
            [
                ("personal/a", Some(Tool::Claude), State::Waiting),
                ("personal/c", Some(Tool::Claude), State::Working),
                ("personal/a", Some(Tool::Omp), State::Idle),
            ]
        );
        assert_eq!(agents[1].place, Place::Process { pid: 20, tty: "ttys001".into() });
        assert!(agents[1].since.is_some());
    }

    #[test]
    fn a_missing_or_changed_note_leaves_the_state_unknown() {
        for note in [json!({}), json!({"status": "pondering"})] {
            let note: ClaudeSession = serde_json::from_value(note).unwrap();
            assert_eq!(note.state().0, State::Unknown);
        }
        let folders = BTreeMap::from([(1, "/home/me/Projects/personal/a".into())]);
        let agent = vec![(1, "ttys001".into(), Tool::Claude)];
        assert_eq!(combine(&scope(), Vec::new(), agent, &folders, |_, _, _| None)[0].state, State::Unknown);
    }
}
