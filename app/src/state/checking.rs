//! Whether git checks the code before each commit in the user's projects, and changing that.

use std::path::PathBuf;

use anyhow::Result;
use sidestack_core::hook::{CommitCheck, SINCE};

use super::App;
use super::news::{News, Setting};

/// What the switch for it shows, in the settings and on the welcome page.
#[derive(Default)]
pub struct Checking {
    /// How it is. `None` until known.
    found: Option<CommitCheck>,
    /// Whether the user turned it off on the welcome page. There, it only begins with the way on.
    declined: bool,
    /// Why it couldn't be changed.
    pub problem: Option<String>,
}

impl Checking {
    pub fn is_known(&self) -> bool {
        self.found.is_some()
    }

    /// `None` until known.
    pub fn is_on(&self) -> Option<bool> {
        self.found.as_ref().map(|found| found.is_on)
    }

    pub fn is_possible(&self) -> bool {
        self.found.as_ref().is_some_and(|found| found.is_possible)
    }

    /// Whether to turn it on when the user goes on from the welcome page.
    pub fn is_wanted(&self) -> bool {
        self.is_possible() && !self.declined
    }

    /// Names each git that can't check commits, or says that none can.
    pub fn too_old(&self) -> Option<String> {
        let CommitCheck { is_possible, too_old, .. } = self.found.as_ref()?;
        let needed = format!("Only git {}.{} or newer checks commits.", SINCE.0, SINCE.1);
        let name = |(git, version): &(PathBuf, String)| format!("{} ({version})", git.display());
        let names: Vec<String> = too_old.iter().map(name).collect();
        match names.is_empty() {
            true => (!is_possible).then_some(needed),
            false => Some(format!("{needed} Too old: {}.", names.join(", "))),
        }
    }
}

impl App {
    /// Finds out how it is, and has the hook follow when the user's folders changed or the app was moved.
    pub(super) fn look_at_commit_check(&mut self) {
        let (Some(sidestack), command) = (self.sidestack.clone(), self.outside.command) else { return };
        self.background("look at the check of commits", move || {
            let found = command().and_then(|command| sidestack.commit_check(&command));
            Some(News::Setting(Setting::CommitCheck(found)))
        });
    }

    pub fn toggle_commit_check(&mut self) {
        if self.welcome {
            self.checking.declined = !self.checking.declined;
        } else {
            self.check_commits(self.checking.is_on() != Some(true));
        }
    }

    pub(super) fn check_commits(&mut self, on: bool) {
        let (Some(sidestack), command) = (self.sidestack.clone(), self.outside.command) else { return };
        self.background("change the check of commits", move || {
            let changed = command().and_then(|command| sidestack.check_commits(on, &command));
            Some(News::Setting(Setting::CommitCheck(changed)))
        });
    }

    pub(super) fn take_commit_check(&mut self, result: Result<CommitCheck>) {
        match result {
            Ok(found) => (self.checking.found, self.checking.problem) = (Some(found), None),
            Err(e) => {
                let problem = format!("Can't have commits checked: {e:#}");
                // The settings may be closed.
                self.error = Some(problem.clone());
                self.checking.problem = Some(problem);
            }
        }
    }
}
