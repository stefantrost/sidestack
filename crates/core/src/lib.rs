//! Reads side projects and the traces they leave behind (git, docs, coding-agent sessions) and
//! turns them into briefings. Everything Sidestack stores goes to its own data folder. In a project
//! it only changes `TODO.md`, when the user does so in the window, and it creates the folder of a new one.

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
pub mod todo;
mod turns;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde_json::{Value, json};

pub use agents::Agent;
pub use arrangement::Arrangement;
pub use config::Config;
pub use facts::{Facts, Status};
pub use project::{Places, Project};
pub use summary::{Briefing, Stored};

use config::Provider;
use todo::{Change, Ticket};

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

    /// Creates the folder of a new project, the only thing Sidestack ever does outside its own data.
    /// One outside the configured folders is added to the config. Returns its key too.
    pub fn create_project(&self, place: &Path, name: &str) -> Result<(Sidestack, String)> {
        let name = name.trim();
        project::check_name(name)?;
        let path = place.join(name);
        let within = self.places()?.project(&path);
        if let Some(project) = within.as_ref().filter(|p| p.path != path) {
            bail!("This folder is in the project {}", project.name);
        }
        let path = project::create(place, name)?;
        if let Some(project) = within {
            return Ok((self.clone(), project.key()));
        }
        let mut projects = self.config.projects.clone();
        projects.push(self.shorten(&path));
        let added = self.change_config(json!({"projects": projects})).and_then(|changed| {
            let project = changed.places()?.project(&path).context("the new project isn't found")?;
            Ok((changed, project.key()))
        });
        if added.is_err() {
            // It is still empty. A failure here would hide the first one.
            let _ = fs::remove_dir(&path);
        }
        added
    }

    /// The user's ideas for projects, in their order.
    pub fn ideas(&self) -> Result<Vec<Ticket>> {
        if self.data.is_dir() { todo::ideas(&self.data) } else { Ok(Vec::new()) }
    }

    /// Like [`todo::change`], for the ideas.
    pub fn change_ideas(&self, change: &Change) -> Result<bool> {
        fs::create_dir_all(&self.data)?;
        todo::change(&todo::IDEAS, &self.data, change)
    }

    /// The file with the instructions for agents that do tickets. It always holds those of this version.
    pub fn ticket_rules(&self) -> Result<PathBuf> {
        let file = self.data.join("ticket-rules.md");
        if fs::read(&file).ok().as_deref() != Some(todo::RULES.as_bytes()) {
            store::replace(&file, todo::RULES)?;
        }
        Ok(file)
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

    /// What `agents` are doing by now; see [`agents::look`].
    pub fn look_at(&self, agents: Vec<Agent>) -> Vec<Agent> {
        agents::look(&self.home, agents)
    }

    /// Whether the user has chosen someone to write summaries.
    pub fn writes_briefings(&self) -> bool {
        self.config.llm.provider != Provider::Nobody
    }

    /// The stored briefing when nothing changed since, otherwise a new one from the LLM.
    /// `None` when the project has nothing to summarize, or nobody is to do it.
    pub fn briefing(&self, facts: &Facts, refresh: bool) -> Result<Option<Briefing>> {
        match self.stored_briefing(facts)? {
            Some(Stored { briefing, current: true }) if !refresh => Ok(Some(briefing)),
            _ if !refresh && !self.writes_briefings() => Ok(None),
            _ => summary::write(&self.config.llm, &self.data, facts),
        }
    }

    /// The last briefing, even when it is out of date. `None` when nobody would renew it.
    pub fn stored_briefing(&self, facts: &Facts) -> Result<Option<Stored>> {
        if !self.writes_briefings() {
            return Ok(None);
        }
        summary::stored(&self.config.llm, &self.data, facts)
    }
}
