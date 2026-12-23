//! Programs in tmux, which go on when the terminal that shows them is closed. The user's own tmux
//! server is used, so that any terminal can show them.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::terminals::{find, run};

/// What a terminal runs to show `session`, as words.
pub fn attach(session: &str) -> Vec<String> {
    let tmux = find("tmux").map_or("tmux".into(), |path| path.display().to_string());
    // `-u`: the Dock's environment names no language, and tmux would leave out most characters.
    [&tmux, "-u", "attach-session", "-t", &exactly(session)].map(String::from).into()
}

/// The session of a project. tmux doesn't allow every character in names.
pub fn session(project: &str) -> String {
    project.replace(['.', ':'], "_")
}

/// tmux takes the start of a name for the name, unless told not to.
fn exactly(session: &str) -> String {
    format!("={session}")
}

/// The session and the program in front of each pane. That changes when a program starts or ends, but
/// not with what an agent runs. Empty when tmux isn't running or installed.
pub fn programs() -> Vec<(String, String)> {
    // The pane tells a program from the same one elsewhere. Names of sessions have no colon.
    let format = "#{session_name}:#{pane_id} #{pane_current_command}";
    let list = tmux(&["list-panes", "-a", "-F", format]).unwrap_or_default();
    let pane = |line: &str| line.split_once(':').map(|(session, program)| (session.into(), program.into()));
    list.lines().filter_map(pane).collect()
}

/// Opens a window in the project's session, which starts when needed, and types `command` there, so
/// that the shell stays when it ends. Returns the session.
pub fn open(project: &str, dir: &Path, command: Option<&str>) -> Result<String> {
    if find("tmux").is_none() {
        bail!(
            "Sidestack runs programs in tmux, so that they go on when it is closed, and tmux isn't \
             installed. Install it, for example with `brew install tmux`, or choose another terminal."
        );
    }
    let session = session(project);
    let dir = dir.to_str().context("the folder's name isn't text")?;
    let pane = ["-c", dir, "-P", "-F", "#{pane_id}"];
    let pane = if programs().iter().any(|(open, _)| *open == session) {
        // The colon makes it the session, not a window of that name.
        tmux(&[&["new-window", "-t", &format!("{}:", exactly(&session))][..], &pane].concat())?
    } else {
        let pane = tmux(&[&["new-session", "-d", "-s", &session][..], &pane].concat())?;
        // The wheel scrolls back only when tmux gets it, and the usual 10 characters cut the project's
        // name off. Other sessions keep the user's settings.
        for (option, value) in [("mouse", "on"), ("status-left-length", "40")] {
            tmux(&["set-option", "-t", &format!("{}:", exactly(&session)), option, value])?;
        }
        pane
    };
    if let Some(command) = command {
        let pane = pane.trim();
        tmux(&["send-keys", "-t", pane, "-l", command])?;
        tmux(&["send-keys", "-t", pane, "Enter"])?;
    }
    Ok(session)
}

pub(crate) struct Pane {
    pub id: String,
    pub window: String,
    pub session: String,
    pub session_name: String,
}

impl Pane {
    /// `None` when the terminal isn't tmux's, or tmux isn't running.
    pub fn at(tty: &str) -> Option<Pane> {
        // No tabs: tmux replaces them when the environment names no UTF-8 language, as in the Dock's.
        let format = "#{pane_tty} #{pane_id} #{window_id} #{session_id} #{session_name}";
        let panes = tmux(&["list-panes", "-a", "-F", format]).ok()?;
        let mut fields = panes
            .lines()
            .map(|l| l.splitn(5, ' '))
            .find_map(|mut fields| (fields.next()?.strip_prefix("/dev/")? == tty).then_some(fields))?;
        let mut next = || fields.next().map(str::to_owned);
        Some(Pane { id: next()?, window: next()?, session: next()?, session_name: next()? })
    }

    /// Makes it the one its session shows.
    pub fn select(&self) -> Result<()> {
        tmux(&["select-window", "-t", &self.window])?;
        tmux(&["select-pane", "-t", &self.id]).map(drop)
    }

    /// Process and terminal of each client that shows its session, the one used last first.
    pub fn clients(&self) -> Result<Vec<(u32, String)>> {
        let format = "#{client_activity} #{client_pid} #{client_tty}";
        let clients = tmux(&["list-clients", "-t", &self.session, "-F", format])?;
        let client = |line: &str| {
            let mut fields = line.split(' ');
            let (used, pid) = (fields.next()?.parse::<u64>().ok()?, fields.next()?.parse().ok()?);
            Some((used, pid, fields.next()?.strip_prefix("/dev/")?.to_owned()))
        };
        let mut clients: Vec<_> = clients.lines().filter_map(client).collect();
        clients.sort_by_key(|(used, ..)| std::cmp::Reverse(*used));
        Ok(clients.into_iter().map(|(_, pid, tty)| (pid, tty)).collect())
    }
}

fn tmux(args: &[&str]) -> Result<String> {
    let mut command = Command::new(find("tmux").unwrap_or("tmux".into()));
    // The first call starts the server, whose programs get this environment.
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_of_outer_terminal) {
            command.env_remove(name);
        }
    }
    run(command.args(args))
}

/// Whether a variable tells programs about the terminal Sidestack itself was started from.
pub fn is_of_outer_terminal(name: &str) -> bool {
    const STARTS: [&str; 7] =
        ["TERN_", "PI_", "OMP_", "GHOSTTY_", "TERM_", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"];
    name == "TMUX" || name == "TMUX_PANE" || STARTS.iter().any(|start| name.starts_with(start))
}
