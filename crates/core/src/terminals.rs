//! Opens projects in the user's terminals and goes to agents running there.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{env, thread};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::agents::{Agent, Block, Place};
use crate::sessions::Tool;
use crate::text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Terminal {
    Tern,
    Ghostty,
}

impl Terminal {
    pub const ALL: [Terminal; 2] = [Terminal::Tern, Terminal::Ghostty];

    pub fn label(self) -> &'static str {
        match self {
            Terminal::Tern => "Tern",
            Terminal::Ghostty => "Ghostty",
        }
    }

    fn app(self) -> Option<PathBuf> {
        let name = format!("{}.app", self.label());
        let home = env::var_os("HOME").map(|home| PathBuf::from(home).join("Applications"));
        // The user's own copy first, which also lets tests stand in for the real one.
        let folders = [home, Some(PathBuf::from("/Applications"))];
        folders.into_iter().flatten().map(|dir| dir.join(&name)).find(|app| app.exists())
    }

    pub fn is_installed(self) -> bool {
        self.app().is_some()
    }

    /// Starts the terminal, or brings it to the front.
    fn activate(self) -> Result<()> {
        run(Command::new("open").args(["-a", self.label()])).map(drop)
    }
}

/// Opens a tab in `dir` and types `command` there, so that the shell stays when it ends.
pub fn open(terminal: Terminal, dir: &Path, command: Option<&str>) -> Result<()> {
    match (terminal, command) {
        (Terminal::Tern, _) => {
            #[derive(Deserialize)]
            struct Opened {
                block: u64,
            }
            terminal.activate()?;
            let new = || {
                tern(
                    ["new", "tab", "--json", "--cwd"].map(AsRef::as_ref).into_iter().chain([dir.as_os_str()]),
                )
            };
            // Tern needs a moment when it wasn't running.
            let mut opened = new();
            for _ in 0..20 {
                if opened.is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(250));
                opened = new();
            }
            let Opened { block } =
                serde_json::from_str(&opened?).context("Tern's answer has an unknown format")?;
            // A tab opened from outside isn't shown by itself.
            tern(["focus", &block.to_string()])?;
            if let Some(command) = command {
                tern(["run", &block.to_string(), command])?;
            }
            Ok(())
        }
        // Needs no permission, unlike the script.
        (Terminal::Ghostty, None) => {
            run(Command::new("open").args(["-a", terminal.label()]).arg(dir)).map(drop)
        }
        (Terminal::Ghostty, Some(command)) => {
            ghostty(OPEN_IN_GHOSTTY, [dir.as_os_str(), command.as_ref()]).map(drop)
        }
    }
}

/// Shows the tab `agent` runs in. A tmux session can be shown anywhere, so one that `terminal`
/// doesn't show yet gets a new tab there.
pub fn go_to(agent: &Agent, terminal: Terminal) -> Result<()> {
    let (mut pid, mut tty) = match &agent.place {
        Place::Tern(block) => return show_block(*block),
        Place::Process { pid, tty } => (*pid, tty.clone()),
    };
    let processes = Processes::read()?;
    if processes.0.get(&pid).is_none_or(|p| p.tty != tty) {
        bail!("The agent has just ended.");
    }
    if let Some(pane) = tmux_pane(&tty) {
        tmux(["select-window", "-t", &pane.window])?;
        tmux(["select-pane", "-t", &pane.id])?;
        let shown = tmux_clients(&pane.session)?;
        let Some(client) = shown.into_iter().find(|(pid, _)| processes.app(*pid) == Some(terminal.label()))
        else {
            let attach = format!("tmux attach -t {}", quote(&format!("={}", pane.session_name)));
            return open(terminal, &agent.cwd, Some(&attach));
        };
        (pid, tty) = client;
    }
    match processes.app(pid) {
        Some("Tern") => {
            let block = tern_block(&processes.above(pid))?;
            show_block(block.context("Tern doesn't list the tab this agent runs in.")?)
        }
        Some("Ghostty") => match ghostty(SHOW_IN_GHOSTTY, [format!("/dev/{tty}")])?.trim() {
            "shown" => Ok(()),
            _ => bail!("Ghostty doesn't list the tab this agent runs in ({tty})."),
        },
        Some(app) => bail!("It runs in {app} ({tty}). Sidestack can't switch to tabs there."),
        None => bail!("It runs on {tty}, but not in a terminal Sidestack knows."),
    }
}

/// Every process with its parent, terminal and command line.
pub struct Processes(HashMap<u32, Process>);

struct Process {
    parent: u32,
    tty: String,
    line: String,
}

impl Processes {
    pub fn read() -> Result<Processes> {
        let list = run(Command::new("ps").args(["-axo", "pid=,ppid=,tty=,args="]))?;
        Ok(Processes::parse(&list))
    }

    fn parse(list: &str) -> Processes {
        let process = |line: &str| {
            let (pid, rest) = line.trim_start().split_once(' ')?;
            let (parent, rest) = rest.trim_start().split_once(' ')?;
            let (tty, line) = rest.trim_start().split_once(' ')?;
            let process = Process {
                parent: parent.parse().ok()?,
                tty: tty.to_owned(),
                line: line.trim_start().to_owned(),
            };
            Some((pid.parse().ok()?, process))
        };
        Processes(list.lines().filter_map(process).collect())
    }

    /// `pid` and the processes it was started from, nearest first.
    fn above(&self, pid: u32) -> Vec<u32> {
        let mut chain = vec![pid];
        while let Some(parent) = self.0.get(chain.last().unwrap_or(&0)).map(|p| p.parent) {
            if parent <= 1 || chain.contains(&parent) {
                break;
            }
            chain.push(parent);
        }
        chain
    }

    /// Agents in a terminal: process, terminal and tool. Leaves out those started by another agent
    /// and those below `known`.
    pub fn agents(&self, known: &[Option<u32>]) -> Vec<(u32, String, Tool)> {
        let tool = |pid: &u32| {
            let process = self.0.get(pid).filter(|p| !p.tty.starts_with('?'))?;
            agent(&process.line).map(|tool| (process, tool))
        };
        let mut agents: Vec<_> = self
            .0
            .keys()
            .filter_map(|pid| {
                let (process, found) = tool(pid)?;
                let above = self.above(*pid);
                let nested = above[1..].iter().any(|p| tool(p).is_some());
                let listed = above.iter().any(|p| known.contains(&Some(*p)));
                (!nested && !listed).then(|| (*pid, process.tty.clone(), found))
            })
            .collect();
        agents.sort_by_key(|(pid, ..)| *pid);
        agents
    }

    /// Name of the Mac app `pid` was started from.
    fn app(&self, pid: u32) -> Option<&str> {
        self.above(pid).into_iter().find_map(|pid| {
            let Process { tty, line, .. } = self.0.get(&pid)?;
            // The process that keeps Tern's tabs doesn't give its path.
            if line == "tern daemon" {
                return Some(Terminal::Tern.label());
            }
            // Programs in a terminal can be apps too, such as Python.
            let (path, _) = line.split_once(".app/Contents/MacOS/").filter(|_| tty.starts_with('?'))?;
            path.rsplit('/').next()
        })
    }
}

/// The agent a command line starts.
pub fn agent(line: &str) -> Option<Tool> {
    let named = |program: &str| match program.rsplit('/').next()? {
        "claude" => Some(Tool::Claude),
        "omp" => Some(Tool::Omp),
        "pi" => Some(Tool::Pi),
        "opencode" => Some(Tool::Opencode),
        "hermes" => Some(Tool::Hermes),
        _ => None,
    };
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let runner = first.rsplit('/').next()?.to_lowercase();
    let interpreted = ["node", "bun"].contains(&runner.as_str()) || runner.starts_with("python");
    let script = words.next().filter(|_| interpreted);
    // A path may contain spaces, escaped or not.
    let path = || {
        let path = line.split(" -").next()?.trim_end().replace("\\ ", " ");
        Path::new(&path).is_file().then(|| named(&path)).flatten()
    };
    named(first).or_else(path).or_else(|| named(script?))
}

/// The folder each process works in. Those that ended meanwhile are left out.
pub fn folders(pids: &[u32]) -> BTreeMap<u32, PathBuf> {
    if pids.is_empty() {
        return BTreeMap::new();
    }
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    // It fails when one of them is gone, and still lists the others.
    let out = Command::new(tool("lsof")).args(["-a", "-d", "cwd", "-Fpn", "-p", &list]).output();
    let mut folders = BTreeMap::new();
    let mut pid = None;
    for line in String::from_utf8_lossy(&out.map(|o| o.stdout).unwrap_or_default()).lines() {
        if let Some(id) = line.strip_prefix('p') {
            pid = id.parse().ok();
        } else if let (Some(pid), Some(dir)) = (pid, line.strip_prefix('n')) {
            folders.insert(pid, dir.into());
        }
    }
    folders
}

/// Agents Tern lists. Empty when it isn't installed or no window is open.
pub fn tern_agents() -> Vec<Block> {
    let list = tern(["agents", "--all-windows", "--json"]).ok();
    list.and_then(|list| serde_json::from_str(&list).ok()).unwrap_or_default()
}

fn show_block(block: u64) -> Result<()> {
    tern(["focus", &block.to_string()])?;
    Terminal::Tern.activate()
}

/// The block whose program is one of `pids`.
fn tern_block(pids: &[u32]) -> Result<Option<u64>> {
    #[derive(Deserialize)]
    struct All {
        panes: Vec<Pane>,
    }
    #[derive(Deserialize)]
    struct Pane {
        pane: u64,
    }
    #[derive(Deserialize)]
    struct Program {
        child: Option<Child>,
    }
    #[derive(Deserialize)]
    struct Child {
        pid: u32,
    }
    let All { panes } = serde_json::from_str(&tern(["inspect", "--json"])?)?;
    Ok(panes.into_iter().map(|p| p.pane).find(|pane| {
        // A block whose program ended has none to compare.
        let program = tern(["process", &pane.to_string(), "--json"]).ok();
        let program = program.and_then(|p| serde_json::from_str::<Program>(&p).ok());
        program.and_then(|p| p.child).is_some_and(|child| pids.contains(&child.pid))
    }))
}

fn tern<S: AsRef<std::ffi::OsStr>>(args: impl IntoIterator<Item = S>) -> Result<String> {
    let app = Terminal::Tern.app().context("Tern is not installed")?;
    run(Command::new(app.join("Contents/MacOS/tern")).args(args))
}

/// Comes to the front last. A new tab takes Ghostty's window to the desktop shown, so activating it
/// first would switch to the desktop the window is about to leave.
const OPEN_IN_GHOSTTY: &str = r#"on run argv
	tell application "Ghostty"
		set setup to new surface configuration
		set initial working directory of setup to item 1 of argv
		set initial input of setup to (item 2 of argv) & linefeed
		if (count of windows) is 0 then
			new window with configuration setup
		else
			new tab in front window with configuration setup
		end if
		activate
	end tell
end run"#;

const SHOW_IN_GHOSTTY: &str = r#"on run argv
	tell application "Ghostty"
		repeat with shell in terminals
			if tty of shell is item 1 of argv then
				focus shell
				activate
				return "shown"
			end if
		end repeat
	end tell
	return "missing"
end run"#;

fn ghostty<S: AsRef<std::ffi::OsStr>>(script: &str, args: impl IntoIterator<Item = S>) -> Result<String> {
    run(Command::new("osascript").args(["-e", script]).args(args)).map_err(|e| {
        if e.to_string().contains("-1743") {
            anyhow!(
                "macOS doesn't let Sidestack control Ghostty. Allow it in System Settings under \
                 Privacy & Security, Automation."
            )
        } else {
            e
        }
    })
}

struct TmuxPane {
    id: String,
    window: String,
    session: String,
    session_name: String,
}

/// `None` when the terminal isn't tmux's, or tmux isn't running.
fn tmux_pane(tty: &str) -> Option<TmuxPane> {
    // No tabs: tmux replaces them when the environment names no UTF-8 language, as in the Dock's.
    let format = "#{pane_tty} #{pane_id} #{window_id} #{session_id} #{session_name}";
    let panes = tmux(["list-panes", "-a", "-F", format]).ok()?;
    let mut fields = panes
        .lines()
        .map(|l| l.splitn(5, ' '))
        .find_map(|mut fields| (fields.next()?.strip_prefix("/dev/")? == tty).then_some(fields))?;
    let mut next = || fields.next().map(str::to_owned);
    Some(TmuxPane { id: next()?, window: next()?, session: next()?, session_name: next()? })
}

/// Process and terminal of each client that shows `session`, the one used last first.
fn tmux_clients(session: &str) -> Result<Vec<(u32, String)>> {
    let format = "#{client_activity} #{client_pid} #{client_tty}";
    let clients = tmux(["list-clients", "-t", session, "-F", format])?;
    let client = |line: &str| {
        let mut fields = line.split(' ');
        let (used, pid) = (fields.next()?.parse::<u64>().ok()?, fields.next()?.parse().ok()?);
        Some((used, pid, fields.next()?.strip_prefix("/dev/")?.to_owned()))
    };
    let mut clients: Vec<_> = clients.lines().filter_map(client).collect();
    clients.sort_by_key(|(used, ..)| std::cmp::Reverse(*used));
    Ok(clients.into_iter().map(|(_, pid, tty)| (pid, tty)).collect())
}

fn tmux<const N: usize>(args: [&str; N]) -> Result<String> {
    run(Command::new(tool("tmux")).args(args))
}

/// The path of a command, or its name when it can't be found.
fn tool(name: &str) -> PathBuf {
    find(name).unwrap_or(name.into())
}

/// Finds a command, also where apps started from the Dock don't search.
fn find(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/sbin"].map(PathBuf::from);
    let home = env::var_os("HOME").map(PathBuf::from);
    // Where installers of coding agents put them.
    let own = [".local/bin", "bin", ".bun/bin", ".opencode/bin", ".npm-global/bin", ".cargo/bin"];
    let own = home.iter().flat_map(|home| own.map(|dir| home.join(dir)));
    env::split_paths(&path).chain(usual).chain(own).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// The coding agents installed, in the order they are offered.
pub fn agents_installed() -> Vec<Tool> {
    Tool::ALL.into_iter().filter(|tool| find(tool.command()).is_some()).collect()
}

/// For a shell to read back as one word.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn run(command: &mut Command) -> Result<String> {
    let name =
        Path::new(command.get_program()).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let out = command.output().with_context(|| format!("can't run {name}"))?;
    if !out.status.success() {
        let error = text::clean(String::from_utf8_lossy(&out.stderr).trim());
        bail!("{name} failed: {}", text::clip(&error, 300));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "
    1     0 ??       /sbin/launchd
  764     1 ??       /Applications/Ghostty.app/Contents/MacOS/ghostty
 3389   764 ??       /usr/bin/login -flp me /bin/zsh
 3392  3389 ttys000  -zsh
 4305     1 ??       tmux new -s a
22093  4305 ttys010  -zsh
54096 22093 ttys010  claude --resume 1
54100 54096 ttys010  omp -p hi
33001     1 ??       /opt/homebrew/bin/claude --output-format stream-json
76124     1 ??       tern daemon
76139 76124 ttys062  /bin/zsh -l
76286 76139 ttys062  omp -c
80000  3392 ttys000  vim notes/claude
80001  3392 ttys000  node /Users/me/.pi/agent/bin/pi
80002  3392 ttys001  opencode
80003     1 ??       /Users/me/.bun/bin/opencode serve --service
80004  3392 ttys002  /opt/Python.app/Contents/MacOS/Python /Users/me/.local/bin/hermes chat";

    #[test]
    fn agents_are_told_from_other_programs() {
        let processes = Processes::parse(LIST);
        let agents = [(54096, "ttys010".into(), Tool::Claude), (76286, "ttys062".into(), Tool::Omp)];
        let others = [
            (80001, "ttys000".into(), Tool::Pi),
            (80002, "ttys001".into(), Tool::Opencode),
            (80004, "ttys002".into(), Tool::Hermes),
        ];
        assert_eq!(processes.agents(&[None]), [&agents[..], &others[..]].concat());
        assert_eq!(
            processes.agents(&[Some(76139)]),
            [&agents[..1], &others[..]].concat(),
            "Tern lists its own"
        );
    }

    #[test]
    fn a_program_is_recognized_in_a_folder_with_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("Application Support/omp");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        let program = program.to_str().unwrap();
        assert_eq!(agent(&format!("{program} --restore x")), Some(Tool::Omp));
        assert_eq!(agent(&format!("{} -c", program.replace(' ', "\\ "))), Some(Tool::Omp));
        assert_eq!(agent("/usr/bin/vim src/omp"), None);
    }

    #[test]
    fn the_app_around_a_terminal_is_found() {
        let processes = Processes::parse(LIST);
        assert_eq!(processes.app(3392), Some("Ghostty"));
        assert_eq!(processes.app(76286), Some("Tern"));
        assert_eq!(processes.app(80004), Some("Ghostty"), "not Python");
        assert_eq!(processes.app(54096), None, "tmux runs on its own");
    }

    #[test]
    fn folders_of_running_processes_are_read() {
        let me = std::process::id();
        let here = env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(folders(&[me, u32::MAX >> 1]), BTreeMap::from([(me, here)]));
    }
}
