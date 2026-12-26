//! Has git run `sidestack gate --staged` before each commit in the user's projects. That takes one line in the
//! user's own git config, which leads to two files of Sidestack: one names the folders, the other has the hook.
//! Nothing is written to a project. See `docs/decisions.md`, number 60.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

use anyhow::{Context, Result, bail, ensure};

use crate::programs::quote;
use crate::project::{self, Places};
use crate::{git, store, text};

/// The first version of git that takes hooks from its config. Older ones ignore them without a word.
pub const SINCE: (u32, u32) = (2, 54);

const FOLDERS: &str = "commit-check.gitconfig";
const HOOK: &str = "commit-hook.gitconfig";
const ABOUT: &str = "# Written by Sidestack. Its settings have a switch for this.\n";
/// Begins the line with the command, for [`Hook::command`] to find it again.
const RUNS: &str = "# Runs ";

/// Whether git has commits checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitCheck {
    pub is_on: bool,
    /// Whether there is a git that is new enough.
    pub is_possible: bool,
    /// Each git that isn't, with its version. It checks nothing.
    pub too_old: Vec<(PathBuf, String)>,
}

pub(crate) struct Hook<'a> {
    home: &'a Path,
    data: &'a Path,
}

impl<'a> Hook<'a> {
    pub(crate) fn new(home: &'a Path, data: &'a Path) -> Hook<'a> {
        Hook { home, data }
    }

    /// Writes both files anew when it is on. The command stays the same as long as it is there: a trial version must
    /// not take the place of the installed one.
    pub(crate) fn refresh(&self, places: &Places, command: &Path) -> Result<CommitCheck> {
        let found = self.look()?;
        if found.is_on {
            let known = self.command().filter(|known| known.is_file());
            self.write(places, known.as_deref().unwrap_or(command))?;
        }
        Ok(found)
    }

    pub(crate) fn turn_on(&self, places: &Places, command: &Path) -> Result<CommitCheck> {
        let found = self.look()?;
        ensure!(found.is_possible, "git {}.{} or newer is needed", SINCE.0, SINCE.1);
        ensure!(command.is_file(), "there is no command {}", command.display());
        self.write(places, command)?;
        if !found.is_on {
            self.config(&["--add", "include.path", &self.entry()])?;
        }
        Ok(CommitCheck { is_on: true, ..found })
    }

    pub(crate) fn turn_off(&self) -> Result<CommitCheck> {
        let found = self.look()?;
        if found.is_on {
            self.config(&["--unset-all", "--fixed-value", "include.path", &self.entry()])?;
        }
        for file in [FOLDERS, HOOK].map(|name| self.data.join(name)) {
            match fs::remove_file(&file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                removed => removed.with_context(|| format!("can't remove {}", file.display()))?,
            }
        }
        Ok(CommitCheck { is_on: false, ..found })
    }

    fn look(&self) -> Result<CommitCheck> {
        let (new, too_old): (Vec<_>, Vec<_>) =
            git::installed().into_iter().partition(|(_, version)| is_new_enough(version));
        if new.is_empty() && too_old.is_empty() {
            return Ok(CommitCheck::default());
        }
        let entries = self.config(&["--get-all", "include.path"])?;
        let is_on = entries.lines().any(|line| line == self.entry());
        Ok(CommitCheck { is_on, is_possible: !new.is_empty(), too_old })
    }

    /// How the user's git config names the first file.
    fn entry(&self) -> String {
        project::shorten(&self.data.join(FOLDERS), self.home)
    }

    /// The command that the hook runs now.
    fn command(&self) -> Option<PathBuf> {
        let hook = fs::read_to_string(self.data.join(HOOK)).ok()?;
        hook.lines().find_map(|line| line.strip_prefix(RUNS)).map(PathBuf::from)
    }

    fn write(&self, places: &Places, command: &Path) -> Result<()> {
        self.replace(HOOK, &hook(command)?)?;
        self.replace(FOLDERS, &folders(places)?)
    }

    fn replace(&self, name: &str, text: &str) -> Result<()> {
        let file = self.data.join(name);
        if fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
            return Ok(());
        }
        store::replace(&file, text)
    }

    /// Reads or changes the user's own git config: the file that git itself would. Returns nothing when there is no
    /// such value.
    fn config(&self, what: &[&str]) -> Result<String> {
        let mut git = Command::new("git");
        git.args(["config", "--global"]).args(what).env("HOME", self.home);
        // Only a shell has these set, not an app started from the Dock.
        git.env_remove("GIT_CONFIG_GLOBAL").env_remove("XDG_CONFIG_HOME");
        let out = git.output().context("can't run git")?;
        if !out.status.success() && out.status.code() != Some(1) {
            let error = text::clean(String::from_utf8_lossy(&out.stderr).trim());
            bail!("can't change your git config: {error}");
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

fn is_new_enough(version: &str) -> bool {
    let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= SINCE
}

/// Has git read the hook in repositories in these folders, and in no others.
fn folders(places: &Places) -> Result<String> {
    let mut config = ABOUT.to_owned();
    for path in places.paths() {
        // Git takes a pattern. The slash at its end stands for all that is inside.
        let mut pattern = String::from("gitdir:");
        for c in in_config(path)?.chars() {
            pattern.extend(matches!(c, '\\' | '*' | '?' | '[').then_some('\\').into_iter().chain([c]));
        }
        let _ = write!(config, "[includeIf {}]\n\tpath = {HOOK}\n", quoted(&(pattern + "/")));
    }
    Ok(config)
}

/// Commits go through when the command is gone or crashes. Only what the gate says holds one back.
fn hook(command: &Path) -> Result<String> {
    let path = in_config(command)?;
    let gate = quote(path);
    let run = format!("if [ -x {gate} ]; then {gate} gate --staged; [ $? -ne 1 ]; fi");
    let run = quoted(&run);
    Ok(format!("{ABOUT}{RUNS}{path}\n[hook \"sidestack\"]\n\tevent = pre-commit\n\tcommand = {run}\n"))
}

fn in_config(path: &Path) -> Result<&str> {
    let path = path.to_str().filter(|path| !path.contains(char::is_control));
    path.context("git can't be told about a folder with such a name")
}

/// For git's config to read back as one value.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', r"\\").replace('"', "\\\""))
}
