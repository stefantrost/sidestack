//! Finds agents among the processes in terminals, and tells which programs are installed.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Result;

use crate::programs::{find, run};
use crate::tools::Tool;
use crate::{git, tmux};

const NO_NVIM: &str =
    "Files open in nvim, and it wasn't found. Install it, for example with `brew install neovim`.";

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

    /// Whether this process still runs in this terminal.
    pub fn has(&self, pid: u32, tty: &str) -> bool {
        self.0.get(&pid).is_some_and(|process| process.tty == tty)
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

    /// Agents in a terminal: process, terminal and tool. Leaves out those started by another agent.
    pub fn agents(&self) -> Vec<(u32, String, Tool)> {
        let tool = |pid: &u32| {
            let process = self.0.get(pid).filter(|p| !p.tty.starts_with('?'))?;
            agent(&process.line).map(|tool| (process, tool))
        };
        let mut agents: Vec<_> = self
            .0
            .keys()
            .filter_map(|pid| {
                let (process, found) = tool(pid)?;
                let nested = self.above(*pid)[1..].iter().any(|p| tool(p).is_some());
                (!nested).then(|| (*pid, process.tty.clone(), found))
            })
            .collect();
        agents.sort_by_key(|(pid, ..)| *pid);
        agents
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

/// The path of a command, or its name when it can't be found.
fn tool(name: &str) -> PathBuf {
    find(name).unwrap_or(name.into())
}

/// The coding agents installed, in the order they are offered.
pub fn agents_installed() -> Vec<Tool> {
    Tool::ALL.into_iter().filter(|tool| find(tool.command()).is_some()).collect()
}

/// What to tell the user about programs that Sidestack needs and can't find.
pub fn missing() -> Vec<&'static str> {
    let programs = [
        (git::is_installed(), git::MISSING),
        (find("tmux").is_some(), tmux::MISSING),
        (find("nvim").is_some(), NO_NVIM),
    ];
    programs.into_iter().filter(|(there, _)| !there).map(|(_, say)| say).collect()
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
        let agents = [
            (54096, "ttys010".into(), Tool::Claude),
            (76286, "ttys062".into(), Tool::Omp),
            (80001, "ttys000".into(), Tool::Pi),
            (80002, "ttys001".into(), Tool::Opencode),
            (80004, "ttys002".into(), Tool::Hermes),
        ];
        assert_eq!(Processes::parse(LIST).agents(), agents);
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
    fn folders_of_running_processes_are_read() {
        let me = std::process::id();
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(folders(&[me, u32::MAX >> 1]), BTreeMap::from([(me, here)]));
    }
}
