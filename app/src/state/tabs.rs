//! The tabs of the project shown. A tab is only there when it has something to show.

use sidestack_core::{Facts, Status};

use super::{App, has_pulls};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Tab {
    /// What the code tells about where work is hard.
    #[default]
    Insights,
    Plan,
    History,
    /// Pictures of how the code is divided.
    Map,
    /// Secrets where they don't belong.
    Security,
    /// The project's README, or the way to get one.
    Readme,
    /// Pull requests on GitHub.
    Pulls,
    /// Programs running in tmux.
    Terminal,
}

impl Tab {
    pub fn label(&self) -> &str {
        match self {
            Tab::Insights => "Insights",
            Tab::Plan => "Plan",
            Tab::History => "History",
            Tab::Map => "Map",
            Tab::Security => "Security",
            Tab::Readme => "README",
            Tab::Pulls => "PRs",
            Tab::Terminal => "Terminal",
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Tab::Insights => "insights",
            Tab::Plan => "plan",
            Tab::History => "history",
            Tab::Map => "map",
            Tab::Security => "security",
            Tab::Readme => "readme",
            Tab::Pulls => "pulls",
            Tab::Terminal => "terminal",
        }
    }
}

impl App {
    /// In their order. A project opens on the first one.
    pub fn tabs(&self, facts: &Facts) -> Vec<Tab> {
        let git = facts.git.as_ref().is_some_and(|g| !g.commits.is_empty() || !g.changed.is_empty());
        let is_there = facts.status != Status::Gone;
        // Whether there is code among them is only known once it was read.
        let has_files = is_there && facts.status != Status::Empty;
        let tabs = [
            (Tab::Insights, has_files),
            // Also without a plan: that is where the first ticket is added.
            (Tab::Plan, is_there),
            (Tab::History, git || !facts.sessions.is_empty()),
            (Tab::Map, has_files),
            (Tab::Security, has_files),
            (Tab::Readme, is_there),
            // Also without any: only GitHub knows, once it is connected.
            (Tab::Pulls, has_pulls(facts)),
            // Last, as it comes and goes: the others stay where they are.
            (Tab::Terminal, self.session().is_some() && !self.split_is_open()),
        ];
        tabs.into_iter().filter_map(|(tab, has_something)| has_something.then_some(tab)).collect()
    }

    /// The chosen tab, or the first one once that has nothing to show anymore.
    pub fn shown_tab(&self, facts: &Facts) -> Tab {
        let tabs = self.tabs(facts);
        if tabs.contains(&self.tab) { self.tab } else { tabs.first().copied().unwrap_or_default() }
    }

    /// Opens the project shown as it is at first. It stays on that tab when another one comes before it later, as
    /// when an empty project gets its first code.
    pub(super) fn open_first_tab(&mut self) {
        let first = self.project().and_then(|facts| self.tabs(facts).first().copied());
        self.open_tab(first.unwrap_or_default());
    }
}
