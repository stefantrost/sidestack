//! Coding agents running right now, in whatever terminal, and the way to them.
//!
//! The user's other projects have agents too. Only an agent's folder is looked at before it is
//! known to be in a project Sidestack may read; everything else about it is read after that.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use jiff::Timestamp;
use serde::Deserialize;

use crate::databases::Database;
use crate::facts::Facts;
use crate::project::Places;
use crate::store;
use crate::terminals::{self, Processes};
use crate::tmux::Pane;
use crate::tools::Tool;
use crate::turns::{self, State};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// Key of the project it runs in.
    pub project: String,
    pub tool: Tool,
    pub state: State,
    /// When it got into this state.
    pub since: Option<Timestamp>,
    pub cwd: PathBuf,
    pub pid: u32,
    /// The terminal it runs in, without `/dev/`.
    pub tty: String,
}

/// Agents in the user's projects, those that need the user first.
pub fn find(home: &Path, places: &Places) -> Result<Vec<Agent>> {
    let found = Processes::read()?.agents();
    let folders = terminals::folders(&found.iter().map(|(pid, ..)| *pid).collect::<Vec<_>>());
    let state = |tool, pid, tty: &str, cwd: &Path| doing(home, tool, pid, tty, cwd);
    Ok(combine(places, found, &folders, state))
}

/// What `agents` are doing by now. Starts no program, unlike [`find`], but can't tell who came or
/// went.
pub fn look(home: &Path, mut agents: Vec<Agent>) -> Vec<Agent> {
    for agent in &mut agents {
        let doing = doing(home, agent.tool, agent.pid, &agent.tty, &agent.cwd);
        (agent.state, agent.since) = doing.unwrap_or((State::Unknown, None));
    }
    sort(&mut agents);
    agents
}

/// Brings `agent` to the front of its tmux session, which it returns. One outside of tmux can't be shown.
pub fn go_to(agent: &Agent) -> Result<String> {
    let Agent { pid, tty, .. } = agent;
    if !Processes::read()?.has(*pid, tty) {
        bail!("The agent has just ended.");
    }
    let Some(pane) = Pane::at(tty) else {
        bail!(
            "It runs in another terminal ({tty}) without tmux, so it can't be shown here. Quit it there, \
             then continue it here."
        );
    };
    pane.select()?;
    Ok(pane.session_name)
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

/// What an agent is doing, from the notes it keeps.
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
    processes: Vec<(u32, String, Tool)>,
    folders: &BTreeMap<u32, PathBuf>,
    state: impl Fn(Tool, u32, &str, &Path) -> Option<Doing>,
) -> Vec<Agent> {
    let agents = processes.into_iter().filter_map(|(pid, tty, tool)| {
        let cwd = folders.get(&pid)?.clone();
        let project = places.project(&cwd)?.key();
        let (state, since) = state(tool, pid, &tty, &cwd).unwrap_or((State::Unknown, None));
        Some(Agent { project, tool, state, since, cwd, pid, tty })
    });
    let mut agents: Vec<Agent> = agents.collect();
    sort(&mut agents);
    agents
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use serde_json::json;

    fn places() -> Places {
        let config = Config { folders: vec!["~/Projects/personal".into()], ..Config::default() };
        config.places(Path::new("/home/me")).unwrap()
    }

    #[test]
    fn agents_in_the_projects_are_listed_with_those_that_need_the_user_first() {
        let processes = vec![
            (20, "ttys001".to_owned(), Tool::Claude),
            (21, "ttys002".to_owned(), Tool::Claude),
            (22, "ttys003".to_owned(), Tool::Omp),
            (23, "ttys004".to_owned(), Tool::Claude),
        ];
        let folders = [(20, "personal/c"), (21, "work/b"), (22, "personal"), (23, "personal/a/sub")];
        let folders = folders.map(|(pid, dir)| (pid, Path::new("/home/me/Projects").join(dir))).into();
        let state = |_, pid, _: &str, _: &Path| {
            let status = match pid {
                20 => "busy",
                23 => "waiting",
                _ => panic!("nothing is read about sessions of other projects"),
            };
            let note = json!({"status": status, "statusUpdatedAt": 1_797_953_727_023_i64});
            serde_json::from_value(note).ok().map(|note: ClaudeSession| note.state())
        };
        let agents = combine(&places(), processes, &folders, state);
        let seen: Vec<_> = agents.iter().map(|a| (a.project.as_str(), a.tool, a.state)).collect();
        assert_eq!(
            seen,
            [("personal/a", Tool::Claude, State::Waiting), ("personal/c", Tool::Claude, State::Working)]
        );
        assert_eq!((agents[1].pid, agents[1].tty.as_str()), (20, "ttys001"));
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
        let agents = combine(&places(), agent, &folders, |_, _, _, _| None);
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
    }
}
