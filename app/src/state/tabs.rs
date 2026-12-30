//! The tabs of the project shown. A tab is only there when it has something to show.

use sidestack_core::{Facts, Status};

use super::{App, has_pulls};

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Tab {
    /// The project's README, or the way to get one.
    #[default]
    Readme,
    History,
    Plan,
    /// Pull requests on GitHub.
    Pulls,
    /// What the code tells about where work is hard.
    Insights,
    /// Pictures of how the code is divided.
    Map,
    /// Secrets where they don't belong.
    Security,
    /// Programs running in tmux.
    Terminal,
    /// Another document, by path.
    Doc(String),
}

impl Tab {
    pub fn label(&self) -> &str {
        match self {
            Tab::Readme => "README",
            Tab::History => "History",
            Tab::Plan => "Plan",
            Tab::Pulls => "PRs",
            Tab::Insights => "Insights",
            Tab::Map => "Map",
            Tab::Security => "Security",
            Tab::Terminal => "Terminal",
            Tab::Doc(path) => path,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Tab::Readme => "readme",
            Tab::History => "history",
            Tab::Plan => "plan",
            Tab::Pulls => "pulls",
            Tab::Insights => "insights",
            Tab::Map => "map",
            Tab::Security => "security",
            Tab::Terminal => "terminal",
            Tab::Doc(path) => path,
        }
    }
}

impl App {
    pub fn tabs(&self, facts: &Facts) -> Vec<Tab> {
        let git = facts.git.as_ref().is_some_and(|g| !g.commits.is_empty() || !g.changed.is_empty());
        let mut tabs = Vec::new();
        tabs.extend((facts.status != Status::Gone).then_some(Tab::Readme));
        tabs.extend((self.session().is_some() && !self.split_is_open()).then_some(Tab::Terminal));
        tabs.extend((git || !facts.sessions.is_empty()).then_some(Tab::History));
        // Also without a plan: that is where the first ticket is added.
        tabs.extend((facts.status != Status::Gone).then_some(Tab::Plan));
        // Also without any: only GitHub knows, once it is connected.
        tabs.extend(has_pulls(facts).then_some(Tab::Pulls));
        // Whether there is code is only known once it was read.
        if !matches!(facts.status, Status::Gone | Status::Empty) {
            tabs.extend([Tab::Insights, Tab::Map, Tab::Security]);
        }
        let others = facts.docs.iter().filter(|doc| !doc.is_readme());
        tabs.extend(others.map(|doc| Tab::Doc(doc.path.clone())));
        tabs
    }

    /// The chosen tab, or the first one once that has nothing to show anymore.
    pub fn shown_tab(&self, facts: &Facts) -> Tab {
        let tabs = self.tabs(facts);
        if tabs.contains(&self.tab) { self.tab.clone() } else { tabs.into_iter().next().unwrap_or_default() }
    }
}
