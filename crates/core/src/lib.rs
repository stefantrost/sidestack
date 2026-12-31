//! Reads side projects and the traces they leave behind: git, docs and coding-agent sessions.
//! Everything Sidestack stores goes to its own data folder. In a project it only changes `TODO.md` and
//! adds a missing README, when the user asks for that in the window, makes worktrees for agents that they start, and creates
//! the folder of a new one.
//! The user's git config gets a line when they want their commits to be checked. GitHub is only asked once they have
//! connected it, and gets the branch of an agent that wants to open a pull request. The commits of a pull request come from
//! there when the user wants it reviewed or compared.

pub mod agents;
pub mod architecture;
pub mod arrangement;
mod blobs;
pub mod calls;
mod cleaning;
pub mod config;
mod databases;
pub mod describe;
pub mod docs;
pub mod effect;
pub mod facts;
pub mod gate;
pub mod git;
pub mod github;
pub mod hook;
pub mod insights;
mod leads;
pub mod llm;
pub mod map;
mod markdown;
mod parallel;
mod patch;
pub mod programs;
pub mod project;
mod readme;
pub mod reminder;
pub mod review;
pub mod reviewing;
pub mod river;
pub mod scope;
pub mod security;
pub mod sending;
pub mod sessions;
pub mod settling;
pub mod store;
pub mod terminals;
pub mod text;
pub mod tmux;
pub mod todo;
pub mod tools;
pub mod trace;
pub mod trend;
pub mod turns;
pub mod worktrees;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

pub use agents::Agent;
pub use arrangement::Arrangement;
pub use config::Config;
use effect::{Commits, Effect};
pub use facts::{Facts, Status};
use gate::Gate;
use github::merging::{Approved, Merged, Merging, Wanted};
use github::pulls::{Found, Pull};
use github::writing::Place;
use github::{Connection, GitHub, Repository, Site, Visit};
use hook::{CommitCheck, Hook};
use insights::{Insights, Single};
use map::Map;
pub use project::{Places, Project};
use review::Review;
use reviewing::{Ready, Written};
use security::download::Sources;
use security::packages::{self, Ecosystem, Packages, Use};
use security::requests::{self, Requests};
use security::rights::{self, Right};
use security::secrets::{self, Secrets};
use security::updates::{self, Updates};
use security::{licenses, sbom};
use sending::{Proposal, Sent};
use sessions::Session;
use settling::Resolved;
use todo::{Change, Ticket};
use trend::Earlier;
use worktrees::Worktree;

fn git_of(facts: &Facts) -> Result<&git::Git> {
    facts.git.as_ref().context("the project isn't in git")
}

#[derive(Clone)]
pub struct Sidestack {
    pub config: Config,
    /// Where the lists of known holes come from.
    pub sources: Sources,
    pub site: Site,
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
        let site = std::env::var("SIDESTACK_GITHUB").map_or_else(|_| Site::default(), |at| Site::at(&at));
        Ok(Sidestack { config_file, site, ..Sidestack::new(config, home, data) })
    }

    pub fn new(config: Config, home: PathBuf, data: PathBuf) -> Sidestack {
        Sidestack {
            config,
            sources: Sources::default(),
            site: Site::default(),
            config_file: config::default_file(&home),
            home,
            data,
        }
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
        self.config.places(&self.home)
    }

    /// The folder that `text` stands for in the config.
    pub fn expand(&self, text: &str) -> PathBuf {
        project::expand(text, &self.home)
    }

    /// `path` as it is written in the config.
    pub fn shorten(&self, path: &Path) -> String {
        project::shorten(path, &self.home)
    }

    /// Creates the folder of a new project. One outside the configured folders is added to the config.
    /// Returns its key too.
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
        self.rules("ticket-rules.md", todo::RULES)
    }

    /// The same for agents that review a pull request.
    pub fn review_rules(&self) -> Result<PathBuf> {
        self.rules("review-rules.md", reviewing::RULES)
    }

    fn rules(&self, name: &str, text: &str) -> Result<PathBuf> {
        let file = self.data.join(name);
        if fs::read(&file).ok().as_deref() != Some(text.as_bytes()) {
            store::replace(&file, text)?;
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

    /// Facts for the project that `path` is in, with links resolved. In a worktree, they are about what is checked out
    /// there. Quicker than [`Sidestack::scan`]: it looks for no sessions.
    pub fn facts_at(&self, path: &Path) -> Result<Facts> {
        let (project, path) = self.project_at(path)?;
        let path = worktrees::around(&project.path, &path);
        Ok(facts::read(Project { path, ..project }, Vec::new(), Timestamp::now()))
    }

    /// The project that `path` is in, and that path. Both with links resolved.
    fn project_at(&self, path: &Path) -> Result<(Project, PathBuf)> {
        let path = path.canonicalize().with_context(|| format!("can't open {}", path.display()))?;
        let projects = self.places()?.resolved().projects()?;
        let project = projects.into_iter().find(|project| path.starts_with(&project.path));
        let project = project.with_context(|| {
            format!("{} is in none of the projects that `sidestack list` shows", path.display())
        })?;
        Ok((project, path))
    }

    /// A folder of its own for a branch of the project that `path` is in, so that others can work there meanwhile. The
    /// one that is there, or a new one.
    pub fn branch_at(&self, path: &Path, branch: &str) -> Result<Worktree> {
        let facts = facts::read(self.project_at(path)?.0, Vec::new(), Timestamp::now());
        worktrees::add(&facts.project.path, git_of(&facts)?, branch)
    }

    /// The same for work on `about`, such as the title of a ticket, or for work that isn't known yet.
    pub fn branch_for(&self, facts: &Facts, about: Option<&str>) -> Result<Worktree> {
        let (dir, git) = (&facts.project.path, git_of(facts)?);
        match about {
            Some(about) => worktrees::add_for(dir, git, about),
            None => worktrees::add_unnamed(dir, git),
        }
    }

    /// Deletes such a folder, by its name. Its branch stays, unless the main one has all of it.
    pub fn remove_worktree(&self, facts: &Facts, name: &str) -> Result<()> {
        worktrees::remove(&facts.project.path, git_of(facts)?, name)
    }

    /// Deletes the folders and branches that merged pull requests of a project have left on this computer, unless something
    /// would be lost or an agent is there. Returns how many. `agents` finds those that run now.
    pub fn clean_up(&self, facts: &Facts, agents: impl FnOnce() -> Result<Vec<Agent>>) -> Result<usize> {
        cleaning::clean(&self.github(), facts, agents)
    }

    /// The same with its sessions.
    pub fn facts_with_sessions_at(&self, path: &Path) -> Result<Facts> {
        let mut facts = self.facts_at(path)?;
        let (places, key) = (self.places()?, facts.project.key());
        facts.sessions = sessions::load(&self.home, &places, &self.data)?;
        facts.sessions.retain(|session| places.project(&session.cwd).is_some_and(|p| p.key() == key));
        Ok(facts)
    }

    /// What came of a session, which is one of `facts`, and what is left of it.
    pub fn review(&self, facts: &Facts, session: &Session) -> Result<Review> {
        review::read(&self.home, facts, session)
    }

    /// What a project's code and its history tell about where work is hard.
    /// `known` are earlier versions it found before, which saves measuring them again.
    pub fn insights(&self, facts: &Facts, known: Option<&Earlier>) -> Result<Insights> {
        insights::read(facts, known, &TimeZone::system())
    }

    /// The same about one file, by its path in the project. `None` when there is no code in it.
    pub fn file_insights(&self, facts: &Facts, path: &str) -> Result<Option<Single>> {
        insights::read_file(facts, path)
    }

    /// Keys and tokens of a project that are where they don't belong. `facts` need the sessions for that.
    pub fn secrets(&self, facts: &Facts) -> Result<Secrets> {
        secrets::read(&self.home, facts, &secrets::revoked(&self.data)?)
    }

    /// Notes that the user has revoked a secret, by its mark, or that they haven't after all.
    pub fn revoke(&self, mark: &str, is_revoked: bool) -> Result<()> {
        secrets::revoke(&self.data, mark, is_revoked)
    }

    /// The packages that a project is built from, with their licenses where those are in its folder, or in the folders of
    /// Cargo and Go when the user has allowed to read them there.
    pub fn packages(&self, facts: &Facts) -> Result<Packages> {
        let mut packages = packages::read(facts)?;
        let home = self.config.package_folders.then_some(self.home.as_path());
        licenses::add(&facts.project.path, home, &mut packages);
        Ok(packages)
    }

    /// The same as an SBOM in the format CycloneDX, for other programs.
    pub fn sbom(&self, facts: &Facts) -> Result<String> {
        let packages = self.packages(facts)?;
        ensure!(!packages.all.is_empty(), "no lockfile in {} names any packages", facts.project.name);
        Ok(serde_json::to_string_pretty(&sbom::write(&facts.project, &packages, Timestamp::now()))? + "\n")
    }

    /// Updates of a project's packages that close known holes, by the lists that are here. See
    /// [`Sidestack::refresh_lists`].
    pub fn updates(&self, facts: &Facts) -> Result<Updates> {
        updates::read(&self.data, facts)
    }

    /// Downloads the lists of known holes about these, as far as they aren't here or from another day. Only when the
    /// user has allowed that.
    pub fn refresh_lists(&self, ecosystems: &[Ecosystem]) -> Result<()> {
        ensure!(self.config.known_holes, "the user hasn't allowed to download the lists of known holes");
        updates::refresh(&self.data, &self.sources, ecosystems)
    }

    /// The requests that a project takes, by what runs before their functions.
    pub fn requests(&self, facts: &Facts) -> Result<Requests> {
        Ok(requests::group(&calls::read(facts)?))
    }

    /// What a project's workflows and agents may do without asking, where that is more than most need.
    pub fn rights(&self, facts: &Facts) -> Result<Vec<Right>> {
        rights::read(facts)
    }

    /// The projects that are built from a package, with each version of it.
    pub fn uses(&self, package: &str) -> Result<Vec<Use>> {
        let mut found = Vec::new();
        for project in self.places()?.projects()? {
            let facts = facts::read(project, Vec::new(), Timestamp::now());
            let named = packages::read(&facts)?.all.into_iter().filter(|one| one.is_called(package));
            found.extend(named.map(|package| (facts.project.clone(), package)));
        }
        Ok(found)
    }

    /// How the code of a project is divided, for pictures of it.
    pub fn map(&self, facts: &Facts) -> Result<Map> {
        map::read(facts)
    }

    /// Which functions of a project are too long or too complex, whether its architecture got worse, and whether there
    /// are keys or tokens in its files.
    pub fn gate(&self, facts: &Facts) -> Result<Gate> {
        let secrets = secrets::in_files(facts, &secrets::revoked(&self.data)?)?;
        Ok(Gate { secrets, ..gate::read(facts)? })
    }

    /// What the next commit makes worse, and the keys and tokens it brings. `dir` is the top folder of its repository,
    /// where git runs hooks. `None` when that is in none of the projects.
    pub fn gate_commit(&self, dir: &Path) -> Result<Option<Gate>> {
        let dir = dir.canonicalize().with_context(|| format!("can't open {}", dir.display()))?;
        let project = self.places()?.resolved().project(&dir);
        if project.is_none_or(|project| project.name.starts_with('.')) {
            return Ok(None);
        }
        let secrets = secrets::staged(&dir, &secrets::revoked(&self.data)?)?;
        Ok(Some(Gate { secrets, ..gate::staged(&dir, &docs::main_docs(&dir)?)? }))
    }

    /// Whether git has commits in the projects checked. Also brings that up to date with the folders the projects are
    /// in, and with `command`, which is this version's `sidestack`, when the one in use is gone.
    pub fn commit_check(&self, command: &Path) -> Result<CommitCheck> {
        self.hook().refresh(&self.places()?.resolved(), command)
    }

    /// Has git check commits with `command`, or no longer.
    pub fn check_commits(&self, on: bool, command: &Path) -> Result<CommitCheck> {
        match on {
            true => self.hook().turn_on(&self.places()?.resolved(), command),
            false => self.hook().turn_off(),
        }
    }

    fn hook(&self) -> Hook<'_> {
        Hook::new(&self.home, &self.data)
    }

    /// Coding agents running in the projects, those that need the user first.
    pub fn agents(&self) -> Result<Vec<Agent>> {
        agents::find(&self.home, &self.places()?.resolved())
    }

    /// What `agents` are doing by now; see [`agents::look`].
    pub fn look_at(&self, agents: Vec<Agent>) -> Vec<Agent> {
        agents::look(&self.home, agents)
    }

    fn github(&self) -> GitHub<'_> {
        GitHub { site: &self.site, data: &self.data }
    }

    /// `None` until the user has connected GitHub.
    pub fn connection(&self) -> Result<Option<Connection>> {
        self.github().connection()
    }

    /// Connects GitHub, or signs in there again. Waits for the user, who has to do it in their browser.
    pub fn connect(&self, visit: &Visit) -> Result<()> {
        self.github().connect(visit)
    }

    /// Forgets the login. The user's app stays on GitHub until they delete it there.
    pub fn disconnect(&self) -> Result<()> {
        self.github().disconnect()
    }

    /// The open pull requests of a repository.
    pub fn pulls(&self, at: &Repository) -> Result<Found> {
        self.github().pulls(at)
    }

    /// One of them, with what it changes and what was said about it.
    pub fn pull(&self, at: &Repository, number: u64) -> Result<Pull> {
        self.github().pull(at, number)
    }

    /// What a pull request of a project does to its insights. Gets the commits from GitHub, unless they are here.
    pub fn effect(&self, facts: &Facts, commits: &Commits) -> Result<Effect> {
        effect::read(&self.github(), facts, commits)
    }

    /// How the user can merge it.
    pub fn merging(&self, at: &Repository, number: u64) -> Result<Merging> {
        self.github().merging(at, number)
    }

    /// Approves a pull request in the user's name, merges it, or both.
    pub fn fulfil(&self, at: &Repository, wanted: &Wanted) -> Result<()> {
        self.github().fulfil(at, wanted)
    }

    /// Merges a pull request of a project in the name of the user's app, if the user has approved it as it is now, or lets
    /// agents do that for them.
    pub fn merge_approved(&self, facts: &Facts, number: u64) -> Result<Merged> {
        let at = Repository::of(facts).context("this project has no repository on GitHub")?;
        self.github().merge_approved(&at, number, self.config.agent_approvals)
    }

    /// Approves a pull request for an agent, in the name that the user has chosen for that. `facts` are about the folder
    /// with the code that the agent has looked at, and `why` is what it has checked.
    pub fn approve_for_agent(&self, facts: &Facts, number: u64, why: &str) -> Result<Approved> {
        settling::approve(&self.github(), facts, number, why, self.config.agent_approvals)
    }

    /// Answers in a thread of a pull request and marks it as resolved, in the name of the user's app.
    pub fn resolve_for_agent(
        &self,
        facts: &Facts,
        number: u64,
        thread: &str,
        answer: &str,
    ) -> Result<Resolved> {
        settling::resolve(&self.github(), facts, number, thread, answer)
    }

    /// Writes a comment on a pull request in the user's name. Others see it at once.
    pub fn comment(&self, at: &Repository, number: u64, place: &Place, body: &str) -> Result<()> {
        self.github().comment(at, number, place, body)
    }

    /// Marks a thread as resolved, by its id, or opens it again.
    pub fn resolve(&self, thread: &str, is_resolved: bool) -> Result<()> {
        self.github().resolve(thread, is_resolved)
    }

    /// Pushes the branch that is checked out in a project, in the name of the user's app, and opens a pull request with
    /// the proposal unless there is one.
    pub fn send(&self, facts: &Facts, proposal: Option<Proposal>) -> Result<Sent> {
        sending::send(&self.github(), facts, proposal, &secrets::revoked(&self.data)?)
    }

    /// Gets the code of a pull request into a folder of its own, for an agent to review it.
    pub fn prepare_review(&self, facts: &Facts, number: u64) -> Result<Ready> {
        reviewing::prepare(&self.github(), facts, number)
    }

    /// A pull request as an agent may read it, without its changes.
    pub fn pull_for_agent(&self, facts: &Facts, number: u64) -> Result<Pull> {
        reviewing::read(&self.github(), facts, number)
    }

    /// Writes what an agent has found into a pull request, in the name of the user's app. `findings` is JSON, and `facts`
    /// are about the folder with the code that the agent has looked at.
    pub fn write_findings(&self, facts: &Facts, number: u64, findings: &str) -> Result<Written> {
        reviewing::write(&self.github(), facts, number, findings)
    }

    /// Has the LLM write a README for a project without one.
    pub fn write_readme(&self, facts: &Facts) -> Result<()> {
        readme::write(&self.config.llm, facts)
    }
}
