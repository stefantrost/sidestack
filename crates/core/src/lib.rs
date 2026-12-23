//! Reads side projects and the traces they leave behind (git, docs, coding-agent sessions) and
//! turns them into briefings. Never writes to a project: everything Sidestack stores goes to its
//! own data folder.

pub mod agents;
pub mod arrangement;
pub mod config;
mod databases;
pub mod describe;
pub mod docs;
pub mod facts;
pub mod git;
pub mod llm;
pub mod project;
pub mod reminder;
pub mod sessions;
pub mod store;
pub mod summary;
pub mod terminals;
pub mod text;
pub mod tmux;
mod turns;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde_json::Value;

pub use agents::Agent;
pub use arrangement::Arrangement;
pub use config::Config;
pub use facts::{Facts, Status};
pub use project::{Places, Project};
pub use summary::{Briefing, Stored};
pub use terminals::Terminal;

#[derive(Clone)]
pub struct Sidestack {
    pub config: Config,
    config_file: PathBuf,
    home: PathBuf,
    data: PathBuf,
}

impl Sidestack {
    /// Loads the user's config, or the defaults when there is none.
    pub fn load() -> Result<Sidestack> {
        let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")?;
        let config_file = config::config_file(&home);
        let config = Config::load(&config_file)?;
        let data = config::data_dir(&home);
        Ok(Sidestack { config_file, ..Sidestack::new(config, home, data) })
    }

    pub fn new(config: Config, home: PathBuf, data: PathBuf) -> Sidestack {
        Sidestack { config, config_file: config::default_file(&home), home, data }
    }

    /// Changes the user's config file; see [`Config::change`].
    pub fn change_config(&self, changes: Value) -> Result<Sidestack> {
        let mut config = Config::change(&self.config_file, changes, &self.home)?;
        config.llm.login_shell = self.config.llm.login_shell;
        Ok(Sidestack { config, ..self.clone() })
    }

    pub fn config_file(&self) -> &Path {
        &self.config_file
    }

    /// Where Sidestack keeps its own files.
    pub fn data(&self) -> &Path {
        &self.data
    }

    fn places(&self) -> Result<Places> {
        Places::new(&self.config, &self.home)
    }

    /// The folder that `text` stands for in the config.
    pub fn expand(&self, text: &str) -> PathBuf {
        project::expand(text, &self.home)
    }

    /// `path` as it is written in the config.
    pub fn shorten(&self, path: &Path) -> String {
        project::shorten(path, &self.home)
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        self.places()?.projects()
    }

    /// Facts for every project, most recently active first, including projects whose folder is
    /// gone but whose sessions are still known.
    pub fn scan(&self) -> Result<Vec<Facts>> {
        let places = self.places()?;
        let sessions = sessions::load(&self.home, &places, &self.data)?;
        facts::collect(places.projects()?, sessions, &places, Timestamp::now())
    }

    /// Coding agents running in the projects, those that need the user first.
    pub fn agents(&self) -> Result<Vec<Agent>> {
        agents::find(&self.home, &self.places()?.resolved())
    }

    /// The stored briefing when nothing changed since, otherwise a new one from the LLM.
    /// `None` when the project has nothing to summarize.
    pub fn briefing(&self, facts: &Facts, refresh: bool) -> Result<Option<Briefing>> {
        match self.stored_briefing(facts)? {
            Some(Stored { briefing, current: true }) if !refresh => Ok(Some(briefing)),
            _ => summary::write(&self.config.llm, &self.data, facts),
        }
    }

    /// The last briefing, even when it is out of date.
    pub fn stored_briefing(&self, facts: &Facts) -> Result<Option<Stored>> {
        summary::stored(&self.config.llm, &self.data, facts)
    }
}
