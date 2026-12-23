//! Coding agents running right now, in whatever terminal.
//!
//! The user's other projects have agents too. Only an agent's folder is looked at before it is
//! known to be in a project Sidestack may read; everything else about it is read after that.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::Timestamp;
use serde::Deserialize;

use crate::databases::Database;
use crate::facts::Facts;
use crate::project::Places;
use crate::sessions::Tool;
use crate::store;
use crate::terminals::{self, Processes};
use crate::turns;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Can't go on without the user's permission or answer.
    Waiting,
    /// Finished its turn with a question.
    Asked,
    /// An error ended its turn.
    Failed,
    Working,
    /// Finished its turn without a question.
    Done,
    /// Open, but wasn't asked anything yet or was stopped by the user.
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

/// Agents in the user's projects, those that need the user first.
pub fn find(home: &Path, places: &Places) -> Result<Vec<Agent>> {
    let processes = Processes::read()?;
    let blocks = terminals::tern_agents();
    let found = processes.agents(&blocks.iter().map(|b| b.pid).collect::<Vec<_>>());
    let folders = terminals::folders(&found.iter().map(|(pid, ..)| *pid).collect::<Vec<_>>());
    let state = |tool, pid, tty: &str, cwd: &Path| doing(home, tool, pid, tty, cwd);
    Ok(combine(places, blocks, found, &folders, state))
}

/// What `agents` are doing by now. Starts no program, unlike [`find`], but can't tell who came or
/// went. Those in Tern stay as they were, because only Tern knows.
pub fn look(home: &Path, mut agents: Vec<Agent>) -> Vec<Agent> {
    for agent in &mut agents {
        if let (Place::Process { pid, tty }, Some(tool)) = (&agent.place, agent.tool) {
            let doing = doing(home, tool, *pid, tty, &agent.cwd);
            (agent.state, agent.since) = doing.unwrap_or((State::Unknown, None));
        }
    }
    sort(&mut agents);
    agents
}

/// Takes a question at the end of a turn for settled once the user wrote to another session of the
/// project after it. One that keeps the agent from going on stays.
pub fn settle<F: Borrow<Facts>>(agents: &mut [Agent], projects: &[F]) {
    for agent in agents.iter_mut().filter(|a| a.state == State::Asked && a.since.is_some()) {
        let project = projects.iter().map(Borrow::borrow).find(|f| f.project.key() == agent.project);
        let sessions = project.into_iter().flat_map(|facts| &facts.sessions);
        // In its own session, the user last wrote before the question.
        if sessions.filter_map(|session| session.asked).max() > agent.since {
            agent.state = State::Idle;
        }
    }
    sort(agents);
}

/// Those that need the user first.
fn sort(agents: &mut [Agent]) {
    agents.sort_by(|a, b| a.state.cmp(&b.state).then(b.since.cmp(&a.since)));
}

/// What an agent is doing, and since when.
type Doing = (State, Option<Timestamp>);

/// What an agent outside of Tern's own chat is doing, from the notes it keeps.
fn doing(home: &Path, tool: Tool, pid: u32, tty: &str, cwd: &Path) -> Option<Doing> {
    match tool {
        Tool::Claude => claude(home, pid, cwd),
        Tool::Omp => omp(home, tty, cwd),
        Tool::Opencode => Database::open(tool, home).ok().flatten()?.state(cwd).ok().flatten(),
        Tool::Pi | Tool::Hermes => None,
    }
}

/// Claude Code notes what it does, but not how its last turn ended.
fn claude(home: &Path, pid: u32, cwd: &Path) -> Option<Doing> {
    let note = store::read(&home.join(format!(".claude/sessions/{pid}.json"))).ok().flatten();
    let note: ClaudeSession = note?;
    let folder = cwd.to_string_lossy().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let transcript = home.join(".claude/projects").join(folder).join(format!("{}.jsonl", note.session_id));
    Some(match note.state() {
        (State::Idle, since) => (after(&transcript).0, since),
        doing => doing,
    })
}

/// omp notes which transcript is open in which terminal, after the folder it was opened in.
fn omp(home: &Path, tty: &str, cwd: &Path) -> Option<Doing> {
    let note = fs::read_to_string(home.join(".omp/agent/terminal-sessions").join(tty)).ok()?;
    let mut lines = note.lines();
    // The terminal's last omp may have run elsewhere, even outside the user's projects.
    let transcript = lines.next().filter(|dir| Path::new(dir) == cwd).and_then(|_| lines.next())?;
    // It is written with the first message.
    Some(turns::last(Path::new(transcript)).ok().flatten().unwrap_or((State::Idle, None)))
}

/// How the last turn went in the transcript of an agent that isn't working.
fn after(transcript: &Path) -> Doing {
    match turns::last(transcript).ok().flatten() {
        Some((State::Working, since)) => (State::Idle, since),
        Some(doing) => doing,
        None => (State::Idle, None),
    }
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
    last_message: Option<String>,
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

    /// `None` when the agent is gone.
    fn doing(&self) -> Option<Doing> {
        let state = match self.state.as_deref() {
            Some("exited") => return None,
            Some("working") => State::Working,
            Some("waiting_input") => State::Waiting,
            Some("idle") => {
                return Some(match (&self.omp_session_file, self.last_message.as_deref()) {
                    (Some(transcript), _) => after(transcript),
                    (None, None | Some("")) => (State::Idle, None),
                    (None, Some(message)) => (turns::finished(message), None),
                });
            }
            _ => State::Unknown,
        };
        Some((state, None))
    }
}

/// Claude Code's undocumented note on a session that is running. Anything unexpected in it means
/// that the state isn't known.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ClaudeSession {
    session_id: String,
    status: String,
    status_updated_at: Option<i64>,
}

impl ClaudeSession {
    fn state(&self) -> Doing {
        let state = match self.status.as_str() {
            "busy" => State::Working,
            "waiting" => State::Waiting,
            "idle" => State::Idle,
            _ => State::Unknown,
        };
        (state, self.status_updated_at.and_then(|ms| Timestamp::from_millisecond(ms).ok()))
    }
}

/// `state` is asked only about agents in `places`.
fn combine(
    places: &Places,
    blocks: Vec<Block>,
    processes: Vec<(u32, String, Tool)>,
    folders: &BTreeMap<u32, PathBuf>,
    state: impl Fn(Tool, u32, &str, &Path) -> Option<Doing>,
) -> Vec<Agent> {
    let in_tern = blocks.into_iter().filter_map(|block| {
        let project = places.project(&block.cwd)?.key();
        let (state, since) = block.doing()?;
        let tool = block.tool();
        Some(Agent { project, tool, state, since, cwd: block.cwd, place: Place::Tern(block.pane) })
    });
    let elsewhere = processes.into_iter().filter_map(|(pid, tty, tool)| {
        let cwd = folders.get(&pid)?.clone();
        let project = places.project(&cwd)?.key();
        let (state, since) = state(tool, pid, &tty, &cwd).unwrap_or((State::Unknown, None));
        Some(Agent { project, tool: Some(tool), state, since, cwd, place: Place::Process { pid, tty } })
    });
    let mut agents: Vec<Agent> = in_tern.chain(elsewhere).collect();
    sort(&mut agents);
    agents
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use serde_json::{Value, json};

    fn places() -> Places {
        let config = Config { folders: vec!["~/Projects/personal".into()], ..Config::default() };
        Places::new(&config, Path::new("/home/me")).unwrap()
    }

    #[test]
    fn agents_in_the_projects_are_listed_with_those_that_need_the_user_first() {
        let blocks = json!([
            {"pane": 1, "pid": 10, "cwd": "/home/me/Projects/personal/a", "state": "idle",
             "omp_session_file": "/x.jsonl", "last_message": "Done."},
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
        let state = |_, pid, _: &str, _: &Path| {
            assert_eq!(pid, 20, "nothing is read about sessions of other projects");
            let note = json!({"status": "busy", "statusUpdatedAt": 1_797_953_727_023_i64});
            serde_json::from_value(note).ok().map(|note: ClaudeSession| note.state())
        };
        let agents = combine(&places(), serde_json::from_value(blocks).unwrap(), processes, &folders, state);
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
        let agents = combine(&places(), Vec::new(), agent, &folders, |_, _, _, _| None);
        assert_eq!(agents[0].state, State::Unknown);
    }

    /// A line of a transcript in which the agent says `text`.
    fn says(text: &str) -> String {
        json!({"type": "assistant", "message": {"role": "assistant", "content": text}}).to_string() + "\n"
    }

    #[test]
    fn an_idle_agent_reports_how_its_last_turn_went() {
        let home = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let file = home.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            file
        };
        let cwd = Path::new("/home/me/Projects/personal/my.app");
        let claude = |status: &str| {
            write(".claude/sessions/7.json", &json!({"sessionId": "s1", "status": status}).to_string());
            claude(home.path(), 7, cwd).unwrap().0
        };
        assert_eq!(claude("idle"), State::Idle, "nothing was said yet");
        write(".claude/projects/-home-me-Projects-personal-my-app/s1.jsonl", &says("Which one?"));
        assert_eq!([claude("idle"), claude("busy")], [State::Asked, State::Working]);

        let transcript = write("omp.jsonl", &says("Done."));
        let omp = |dir: &Path| {
            let note = format!("{}\n{}\ncwdstat 1 2\n", dir.display(), transcript.display());
            write(".omp/agent/terminal-sessions/ttys001", &note);
            omp(home.path(), "ttys001", cwd).map(|(state, _)| state)
        };
        assert_eq!(omp(cwd), Some(State::Done));
        assert_eq!(omp(Path::new("/home/me/Projects/work/b")), None, "it is from another folder");

        let block = |more: Value| {
            let mut block = json!({"pane": 1, "cwd": cwd, "state": "idle"});
            block.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value::<Block>(block).unwrap().doing().unwrap().0
        };
        assert_eq!(block(json!({"omp_session_file": transcript, "last_message": "Old?"})), State::Done);
        assert_eq!(block(json!({"last_message": "Shall I?"})), State::Asked);
        assert_eq!(block(json!({"last_message": ""})), State::Idle);
    }
}
