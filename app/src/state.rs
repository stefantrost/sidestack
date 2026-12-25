//! The window's state. Everything slow runs in the background and reports back as [`News`].

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use jiff::{Timestamp, ZonedDateTime};
use rune::login_item::{self, LoginItemError, LoginItemStatus};
use rune::{
    AppHandle, KeyEvent, PointerPress, TextEdit, Tray, TrayItem, Tx, Waker, WindowHandle, WindowPlacement,
};
use rune_kit::diff::DiffState;
use rune_kit::shell::PaneState;
use rune_kit::{CopyButtonState, SortableState};
use rune_notify::Permission;
use serde_json::{Value, json};
use sidestack_core::arrangement::Section;
use sidestack_core::config::Provider;
use sidestack_core::git::Commit;
use sidestack_core::insights::Insights;
use sidestack_core::project::suggest_name;
use sidestack_core::reminder::{self, Log};
use sidestack_core::review::Review;
use sidestack_core::sessions::{Session, Tool};
use sidestack_core::terminals::quote;
use sidestack_core::todo::{self, Change, Ticket};
use sidestack_core::{Agent, Arrangement, Config, Facts, Sidestack, Status, agents, docs, tmux};

use crate::commit::{self, Opened};
use crate::details::Details;
use crate::ideas::Editing;
use crate::new_project::NewProject;
use crate::outside::Outside;
use crate::split::{self, Side, Split};
use crate::tabs::{self, Tab};
use crate::terminal::{self, Screen, Size};
use crate::{insights, menu, placement, settings, tray};

/// Stands for the ideas where a terminal needs the key of a project.
const IDEAS: &str = "sidestack/ideas";
/// How often to check whether the weekly reminder is due.
const TICK: Duration = Duration::from_secs(60);
/// How often to look for agents that came or went while the window is shown. That lists every process
/// of the computer.
const SEARCH: Duration = Duration::from_secs(15);
/// How many times to look, in that time, at what changes more often and costs next to nothing.
const LOOKS: u32 = 4;

pub enum News {
    Scanned(Result<Scan>),
    /// A project's README.
    Written {
        key: String,
        result: Result<()>,
    },
    Looked {
        agents: Result<Vec<Agent>>,
        /// See [`App::programs`].
        programs: Vec<(String, String)>,
        /// The project shown, when its docs or plans changed since it was read.
        outdated: Option<Arc<Facts>>,
    },
    /// A tmux session to show for a project.
    Session {
        project: String,
        session: String,
    },
    /// What came of a session, by the number of the request.
    Reviewed {
        request: u32,
        review: Result<Review>,
    },
    /// What the project's code tells, by the number of the request.
    Measured {
        request: u32,
        read: Result<Box<Insights>>,
    },
    /// What a commit changed, by its hash.
    Shown {
        hash: String,
        shown: Result<Box<commit::Shown>>,
    },
    /// Something the user asked for didn't work.
    Failed(String),
    Login(Result<LoginItemStatus, LoginItemError>),
    Notifications(Permission),
    /// Time has passed: the reminder may be due.
    Tick,
    /// The window came to the front: projects may have changed meanwhile.
    Focused,
}

pub struct Scan {
    facts: Vec<Arc<Facts>>,
    ideas: Result<Vec<Ticket>>,
    time: Timestamp,
}

pub struct App {
    pub sidebar: PaneState,
    /// `None` until the first scan is done. Most recently active first.
    pub projects: Option<Vec<Arc<Facts>>>,
    /// Agents running in the projects, those that need the user first.
    pub agents: Vec<Agent>,
    /// What runs in tmux: session and program of each pane.
    programs: Vec<(String, String)>,
    /// The tmux session shown for the selected project or the ideas, once something was opened in it.
    session: Option<String>,
    /// It on the screen. `None` until the terminal is shown.
    pub screen: Option<Screen>,
    terminal_size: Option<Size>,
    /// Whether the terminal should be drawn with the next frame.
    redraw_terminal: bool,
    pub split: Split,
    /// Key of what takes the focus with the next frame, away from a field.
    focus: Option<String>,
    /// Whether the system is dark, as the window last saw it.
    pub dark: Cell<bool>,
    /// Key of the project shown.
    pub selected: Option<String>,
    /// Whether the user's ideas are shown instead of a project. What follows about tickets is then
    /// about them.
    pub ideas_shown: bool,
    pub ideas: Vec<Ticket>,
    /// What the user writes about a new idea.
    pub description: TextEdit,
    /// The idea being worded anew.
    pub editing: Option<Editing>,
    /// The ticket deleted last since the plan is shown, and the one it was in front of.
    deleted: Option<(Ticket, Option<Ticket>)>,
    /// The tab chosen for that project; see [`crate::tabs::shown`].
    pub tab: Tab,
    /// The session shown in the History tab in place of the list.
    pub details: Option<Details>,
    /// What the project's code tells, since that tab was first opened.
    pub insights: Option<insights::Page>,
    /// How often a session or the code was read.
    requests: u32,
    /// The commit shown in place of the page.
    pub commit: Option<Opened>,
    /// What it changed.
    pub diff: DiffState,
    /// Paths of that project's plans to show in full.
    pub whole_plans: HashSet<String>,
    /// The ticket being dragged.
    pub sorting: SortableState,
    /// The ticket being written.
    pub ticket: TextEdit,
    /// Whether the keys go there.
    pub typing_ticket: bool,
    /// Tickets the user ticked since the plan is shown. They stay, so that a slip can be taken back.
    ticked: Vec<Ticket>,
    /// Keys of projects whose README is being written.
    pub writing: HashSet<String>,
    /// Why writing a project's README failed, by key.
    pub failed: HashMap<String, String>,
    pub error: Option<String>,
    /// Whether the project's path was copied just now.
    pub path_copied: CopyButtonState,
    /// When the facts were read.
    pub now: Timestamp,
    /// Where the window is, to reopen it there.
    pub placement: Option<WindowPlacement>,
    /// Whether the app starts at login. `None` until known.
    pub login: Option<LoginItemStatus>,
    /// The icon in the top bar and the menu it shows. `None` in tests.
    tray: Option<(Tray, Vec<TrayItem>)>,
    /// What the menu bar was made for.
    menu: menu::Shown,
    /// Shows the window when something needs the user, and changes the menu bar. `None` in tests of the
    /// window.
    handle: Option<AppHandle<App>>,
    /// Whether the system shows our notifications. `None` until known.
    pub notifications: Option<Permission>,
    /// The menu that is open, by key.
    pub open_select: Option<&'static str>,
    /// How the project list is arranged. `None` when that can't be read, so that it isn't lost by
    /// saving another one.
    pub arrangement: Option<Arrangement>,
    /// The project whose menu is open, by key, and where.
    pub project_menu: Option<(String, PointerPress)>,
    /// The group whose menu is open.
    pub group_menu: Option<String>,
    /// What the name being typed is for.
    pub naming: Option<Naming>,
    pub name: TextEdit,
    /// The part of the list a project is dragged over.
    pub drop: Option<Section>,
    pub new_project: Option<NewProject>,
    /// Key of a project just created, to show once it is found.
    created: Option<String>,
    /// Key of a project to scroll to in the list.
    reveal: Option<String>,
    /// The coding agents installed, looked up with every scan.
    pub tools: Vec<Tool>,
    /// Whether the user is being asked where their projects are. No project is selected meanwhile.
    pub welcome: bool,
    /// What to tell them about programs that aren't installed.
    pub missing: Vec<&'static str>,
    pub settings_problem: Option<String>,
    /// What came of "Show one now".
    pub reminder_answer: Option<String>,
    settings_window: Option<WindowHandle>,
    reminders: Log,
    /// Why to send a reminder after the current scan.
    remind: Option<Remind>,
    sidestack: Option<Arc<Sidestack>>,
    outside: Outside,
    scanning: bool,
    looking: bool,
    /// Whether the next look is for agents that came or went, too.
    search: bool,
    /// Whether something changed during the current scan.
    scan_again: bool,
    outbox: Sender<News>,
    inbox: Receiver<News>,
    waker: Option<Waker>,
}

/// Which group a name is typed for.
pub enum Naming {
    /// One to add, with this project in it.
    New {
        project: Option<String>,
    },
    Rename(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Remind {
    Due,
    Asked,
}

impl App {
    pub fn new(sidestack: Result<Sidestack>, outside: Outside) -> App {
        let (sidestack, mut error) = match sidestack {
            Ok(sidestack) => (Some(Arc::new(sidestack)), None),
            Err(e) => (None, Some(format!("Can't start: {e:#}"))),
        };
        let reminders = sidestack.as_ref().map_or_else(|| Ok(Log::default()), |s| Log::load(s.data()));
        let reminders = reminders.unwrap_or_else(|e| {
            error = Some(format!("Can't tell which reminders were sent: {e:#}"));
            Log::default()
        });
        let arrangement =
            sidestack.as_ref().map_or_else(|| Ok(Arrangement::default()), |s| Arrangement::load(s.data()));
        let arrangement =
            arrangement.map_err(|e| error = Some(format!("Can't read your groups: {e:#}"))).ok();
        let (outbox, inbox) = mpsc::channel();
        App {
            sidebar: PaneState::new(270.0).range(200.0, 420.0),
            projects: None,
            agents: Vec::new(),
            programs: Vec::new(),
            session: None,
            screen: None,
            terminal_size: None,
            redraw_terminal: false,
            split: sidestack.as_ref().map(|s| split::load(s.data())).unwrap_or_default(),
            focus: None,
            dark: Cell::new(true),
            selected: None,
            ideas_shown: false,
            ideas: Vec::new(),
            description: TextEdit::default(),
            editing: None,
            deleted: None,
            tab: Tab::default(),
            details: None,
            insights: None,
            requests: 0,
            commit: None,
            diff: DiffState::default(),
            whole_plans: HashSet::new(),
            sorting: SortableState::new(),
            ticket: TextEdit::default(),
            typing_ticket: false,
            ticked: Vec::new(),
            writing: HashSet::new(),
            failed: HashMap::new(),
            error,
            path_copied: CopyButtonState::new(),
            now: Timestamp::now(),
            placement: sidestack.as_ref().and_then(|s| placement::load(s.data())),
            login: None,
            tray: None,
            menu: menu::Shown::default(),
            handle: None,
            notifications: None,
            open_select: None,
            arrangement,
            project_menu: None,
            group_menu: None,
            naming: None,
            name: TextEdit::default(),
            drop: None,
            new_project: None,
            created: None,
            reveal: None,
            tools: Vec::new(),
            welcome: sidestack.as_ref().is_some_and(|s| s.config.has_no_places()),
            missing: Vec::new(),
            settings_problem: None,
            reminder_answer: None,
            settings_window: None,
            reminders,
            remind: None,
            sidestack,
            outside,
            scanning: false,
            looking: false,
            search: false,
            scan_again: false,
            outbox,
            inbox,
            waker: None,
        }
    }

    pub fn start(&mut self, waker: Waker) {
        self.waker = Some(waker);
        self.scan();
        self.background("check login items", || Some(News::Login(Ok(login_item::status()))));
        if self.can_notify() {
            if self.reminders.is_new() {
                self.restart_reminders();
            }
            self.watch_time();
        }
    }

    pub fn config(&self) -> Option<&Config> {
        self.sidestack.as_ref().map(|s| &s.config)
    }

    /// Where the settings are kept.
    pub fn config_file(&self) -> String {
        self.sidestack.as_ref().map(|s| s.shorten(s.config_file())).unwrap_or_default()
    }

    /// Whether the user has chosen one.
    pub fn has_llm(&self) -> bool {
        self.config().is_some_and(|config| config.llm.provider != Provider::Nobody)
    }

    /// Goes on to the projects, once the user has said where they are.
    pub fn finish_welcome(&mut self) {
        self.welcome = false;
        self.select_first();
    }

    /// The folder that `text` stands for in the config.
    pub fn expand(&self, text: &str) -> PathBuf {
        self.sidestack.as_ref().map(|s| s.expand(text)).unwrap_or_default()
    }

    /// Adds `paths` to those where projects are looked for: as projects themselves, or as folders
    /// that hold them.
    pub fn add_folders(&mut self, paths: &[PathBuf], projects: bool) {
        let Some(sidestack) = &self.sidestack else { return };
        let (name, known) = match projects {
            true => ("projects", &sidestack.config.projects),
            false => ("folders", &sidestack.config.folders),
        };
        let new = paths.iter().map(|path| sidestack.shorten(path));
        let all: Vec<String> = known.iter().cloned().chain(new).collect();
        self.change_settings(json!({name: all}));
    }

    /// Stops looking for projects there. Nothing in the folder changes.
    pub fn remove_folder(&mut self, folder: &str) {
        let Some(config) = self.config() else { return };
        let without = |all: &[String]| all.iter().filter(|f| *f != folder).cloned().collect::<Vec<_>>();
        let changes = json!({"folders": without(&config.folders), "projects": without(&config.projects)});
        self.change_settings(changes);
    }

    /// `path` as it is written in the config.
    pub fn shorten(&self, path: &Path) -> String {
        self.sidestack.as_ref().map(|s| s.shorten(path)).unwrap_or_default()
    }

    /// Asks for the name and place of a new project.
    pub fn start_project(&mut self) {
        let Some(config) = self.config() else { return };
        let folders: Vec<PathBuf> = config.folders.iter().map(|folder| self.expand(folder)).collect();
        let shown = self.project().and_then(|facts| facts.project.path.parent());
        let place = shown.map(Path::to_owned).or(folders.into_iter().next());
        let mut name = TextEdit::default();
        name.focused = true;
        let place = place.unwrap_or(self.expand("~/"));
        self.new_project = Some(NewProject { name, place, idea: None, problem: None });
    }

    /// Asks for the name and place of a project that comes from an idea.
    pub fn start_idea(&mut self, idea: Ticket) {
        self.start_project();
        let Some(new) = &mut self.new_project else { return };
        new.name = TextEdit::new(suggest_name(&idea.title));
        (new.name.anchor, new.name.focus, new.name.focused) = (0, new.name.text.len(), true);
        new.idea = Some(idea);
    }

    pub fn create_project(&mut self) {
        let (Some(new), Some(sidestack)) = (&mut self.new_project, &self.sidestack) else { return };
        match sidestack.create_project(&new.place, &new.name.text) {
            Ok((changed, key)) => {
                self.sidestack = Some(Arc::new(changed));
                let idea = self.new_project.take().and_then(|new| new.idea);
                if let Some(idea) = idea {
                    self.tick_ticket(idea);
                }
                self.created = Some(key);
                self.scan();
            }
            Err(e) => new.problem = Some(format!("{e:#}")),
        }
    }

    /// Changes how the project list is arranged, and remembers it.
    pub fn arrange(&mut self, change: impl FnOnce(&mut Arrangement)) {
        self.try_arrange(|arrangement| {
            change(arrangement);
            Ok(())
        });
    }

    fn try_arrange(&mut self, change: impl FnOnce(&mut Arrangement) -> Result<()>) {
        let (Some(arrangement), Some(sidestack)) = (&mut self.arrangement, &self.sidestack) else { return };
        let mut changed = arrangement.clone();
        match change(&mut changed).and_then(|()| changed.save(sidestack.data())) {
            Ok(()) => *arrangement = changed,
            Err(e) => self.error = Some(format!("Can't arrange your projects: {e:#}")),
        }
    }

    /// Shows a field for the name of a group.
    pub fn start_naming(&mut self, naming: Naming) {
        let name = match &naming {
            Naming::New { .. } => {
                // That's where the field is.
                self.arrange(|a| a.by_group = true);
                String::new()
            }
            Naming::Rename(name) => name.clone(),
        };
        self.name = TextEdit::new(name);
        (self.name.anchor, self.name.focus, self.name.focused) = (0, self.name.text.len(), true);
        self.naming = Some(naming);
    }

    /// Applies the name typed. Without one, nothing changes.
    pub fn finish_naming(&mut self) {
        let Some(naming) = self.naming.take() else { return };
        let name = self.name.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.try_arrange(|arrangement| {
            match naming {
                Naming::New { project: Some(project) } => arrangement.put(&project, Some(&name)),
                Naming::New { project: None } => drop(arrangement.add(&name)),
                Naming::Rename(old) => arrangement.rename(&old, &name)?,
            }
            Ok(())
        });
    }

    pub fn can_notify(&self) -> bool {
        self.outside.notify.is_some()
    }

    /// Only an installed app can.
    pub fn can_start_at_login(&self) -> bool {
        self.login.is_some_and(|l| !matches!(l, LoginItemStatus::NotFound | LoginItemStatus::Unsupported))
    }

    pub fn show_settings(&mut self) {
        let Some(handle) = &self.handle else { return };
        match &self.settings_window {
            Some(window) if !window.is_closed() => window.open(),
            _ => {
                self.reminder_answer = None;
                self.settings_window = Some(handle.open_shared_window(settings::window()));
            }
        }
        self.check_notifications();
    }

    fn check_notifications(&self) {
        let (outbox, waker) = (self.outbox.clone(), self.waker.clone());
        rune_notify::permission(move |permission| deliver(&outbox, waker, News::Notifications(permission)));
    }

    /// Saves `changes` to the config file and applies them.
    pub fn change_settings(&mut self, changes: Value) {
        let Some(sidestack) = &self.sidestack else { return };
        match sidestack.change_config(changes) {
            Ok(changed) => {
                self.settings_problem = None;
                let rescheduled = changed.config.reminder != sidestack.config.reminder;
                self.welcome |= changed.config.has_no_places();
                self.sidestack = Some(Arc::new(changed));
                if rescheduled {
                    self.restart_reminders();
                }
                self.scan();
            }
            Err(e) => self.settings_problem = Some(format!("Can't save this change: {e:#}")),
        }
    }

    fn restart_reminders(&mut self) {
        self.reminders.restart(Timestamp::now());
        self.save_reminders();
    }

    fn save_reminders(&mut self) {
        if let Some(sidestack) = &self.sidestack
            && let Err(e) = self.reminders.save(sidestack.data())
        {
            self.error = Some(format!("Can't note that a reminder was sent: {e:#}"));
        }
    }

    /// Ticks until the app ends.
    fn watch_time(&mut self) {
        let (outbox, waker) = (self.outbox.clone(), self.waker.clone());
        let ticks = move || {
            while outbox.send(News::Tick).is_ok() {
                if let Some(wake) = &waker {
                    wake();
                }
                thread::sleep(TICK);
            }
        };
        if let Err(e) = thread::Builder::new().name("reminder clock".into()).spawn(ticks) {
            self.error = Some(format!("Reminders are off: {e}"));
        }
    }

    pub fn remind_now(&mut self) {
        self.reminder_answer = None;
        self.remind = Some(Remind::Asked);
        self.scan();
    }

    pub fn tick(&mut self, now: &ZonedDateTime) {
        let Some(config) = self.config() else { return };
        match reminder::is_due(&config.reminder, &self.reminders, now) {
            Ok(true) if self.remind.is_none() => {
                self.remind = Some(Remind::Due);
                self.scan();
            }
            Ok(_) => {}
            Err(e) => self.error = Some(format!("Can't tell when the next reminder is due: {e:#}")),
        }
    }

    /// Sends the reminder that was waiting for current facts.
    fn send_reminder(&mut self) {
        let (Some(why), Some(notify), Some(all)) = (self.remind.take(), self.outside.notify, &self.projects)
        else {
            return;
        };
        let chosen = reminder::choose(all, &self.reminders, self.now);
        let message = reminder::message(&chosen, all, self.now);
        if let Some(message) = &message {
            notify(message);
        }
        if why == Remind::Asked {
            // Doesn't count: the weekly one still comes, with the same projects.
            self.reminder_answer = Some(match message {
                Some(_) => "Sent. If nothing appears, check notifications in System Settings.".into(),
                None => "Nothing is left hanging right now.".into(),
            });
            self.check_notifications();
        } else {
            self.reminders.record(chosen.iter().map(|f| &f.project), self.now);
            self.save_reminders();
        }
    }

    /// Lets the state change the window and the menu bar.
    pub fn control(&mut self, handle: AppHandle<App>) {
        self.handle = Some(handle);
    }

    pub fn attach(&mut self, tray: Tray) {
        self.tray = Some((tray, Vec::new()));
        if let Some(handle) = self.handle.clone() {
            self.watch(handle);
        }
        self.update_tray();
    }

    /// Brings the window back when it is closed: the menu bar is still there then.
    pub fn show_window(&self) {
        if let Some(handle) = self.handle.as_ref().filter(|handle| !handle.is_visible()) {
            handle.open();
        }
    }

    pub fn menu_is_outdated(&self) -> bool {
        self.handle.is_some() && self.menu != menu::Shown::of(self)
    }

    fn update_menu(&mut self) {
        let shown = menu::Shown::of(self);
        if let Some(handle) = self.handle.as_ref().filter(|_| self.menu != shown) {
            if let Err(e) = handle.set_menu(menu::items(&shown)) {
                eprintln!("sidestack: can't change the menu bar: {e}");
            }
            self.menu = shown;
        }
    }

    /// Keeps an eye on agents and the project shown while the window can be seen. Coming back to it
    /// reads everything anew.
    fn watch(&mut self, handle: AppHandle<App>) {
        let watch = move || {
            for look in (1..=LOOKS).cycle() {
                thread::sleep(SEARCH / LOOKS);
                if handle.is_visible() && handle.is_minimized() != Some(true) {
                    handle.update_if(move |s, _| {
                        s.search |= look == LOOKS;
                        s.look();
                        false
                    });
                }
            }
        };
        if let Err(e) = thread::Builder::new().name("watch".into()).spawn(watch) {
            self.error = Some(format!("Can't keep an eye on your projects: {e}"));
        }
    }

    /// Looks for agents that came or went, after the look under way.
    fn find_agents(&mut self) {
        self.search = true;
        self.look();
    }

    /// Looks at what the known agents do and whether the project shown changed.
    pub fn look(&mut self) {
        let Some(sidestack) = self.sidestack.clone().filter(|_| !self.looking) else { return };
        let Outside { agents, programs, .. } = self.outside;
        let (known, before) = (self.agents.clone(), self.programs.clone());
        let shown = self.project().cloned();
        let search = std::mem::take(&mut self.search);
        self.looking = self.background("look for changes", move || {
            let programs = programs();
            // What started or ended in tmux may be an agent.
            let search = search || programs != before;
            let agents = if search { agents(&sidestack) } else { Ok(sidestack.look_at(known)) };
            Some(News::Looked { agents, programs, outdated: shown.filter(|facts| facts.is_outdated()) })
        });
    }

    #[cfg(test)]
    pub fn is_looking(&self) -> bool {
        self.looking
    }

    /// The running agent to go to from the project shown.
    pub fn agent(&self) -> Option<&Agent> {
        self.agents_here().next()
    }

    pub fn agents_here(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().filter(|a| self.selected.as_ref() == Some(&a.project))
    }

    /// The agent that seems to be running this session of the project shown: continuing it would open
    /// it twice.
    pub fn agent_in(&self, session: &Session) -> Option<&Agent> {
        let mut open: Vec<&Session> = Vec::new();
        for agent in self.agents_here() {
            // An agent's newest session in its folder is most likely the one it has open.
            let sessions = self.project().into_iter().flat_map(|f| &f.sessions);
            let mut own = sessions.filter(|s| s.tool == agent.tool && s.cwd == agent.cwd);
            let Some(own) = own.find(|s| !open.iter().any(|o| std::ptr::eq(*o, *s))) else { continue };
            if std::ptr::eq(own, session) {
                return Some(agent);
            }
            open.push(own);
        }
        None
    }

    /// What [`App::resume`] does, in a few words. `None` when there is no agent for it.
    pub fn way_back(&self) -> Option<String> {
        if let Some(agent) = self.agent() {
            return Some(format!("Go to {}", agent.tool.label()));
        }
        let last = self.project()?.sessions.first().filter(|session| session.id.is_some());
        match last {
            Some(last) => Some(format!("Continue in {}", last.tool.label())),
            None => self.tools.first().map(|tool| format!("Start {}", tool.label())),
        }
    }

    /// Goes to the project's running agent, continues its last session or starts a new one.
    pub fn resume(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let start = self.tools.first().copied();
        let Outside { agents, go_to, open, .. } = self.outside;
        self.show_in_terminal("Can't continue", move |key| {
            // Looked up anew: with one that has just been started, this would open it twice.
            let mut running = agents(&sidestack)?;
            agents::settle(&mut running, std::slice::from_ref(&facts));
            if let Some(agent) = running.iter().find(|a| a.project == key) {
                return go_to(agent);
            }
            let last = facts.sessions.first().and_then(|s| Some((&s.cwd, s.tool, s.resume()?)));
            let start = || start.map(|tool| (&facts.project.path, tool, tool.command().into()));
            let (dir, tool, command) = last.or_else(start).context("no coding agent is installed")?;
            open(key, dir, Some(&tool.with_rules(&command, &sidestack.ticket_rules()?)))
        });
    }

    /// Shows what happened in a session. `headline` is the key of what was clicked.
    pub fn show_details(&mut self, source: PathBuf, headline: String) {
        self.details = Some(Details::new(source, headline));
        self.read_details();
    }

    /// The session shown in detail.
    pub fn detailed(&self) -> Option<&Session> {
        let source = &self.details.as_ref()?.source;
        self.project()?.sessions.iter().find(|session| session.sources.contains(source))
    }

    /// Reads what came of the session shown. Until that is done, the page stays as it is.
    fn read_details(&mut self) {
        let (Some(sidestack), Some(session)) = (self.sidestack.clone(), self.detailed().cloned()) else {
            return;
        };
        let Some(facts) = self.project().cloned() else { return };
        self.requests += 1;
        let request = self.requests;
        self.background("read the session", move || {
            Some(News::Reviewed { request, review: sidestack.review(&facts, &session) })
        });
    }

    /// Reads what the code of the project shown tells. Until that is done, the page stays as it is.
    fn read_insights(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.insights.get_or_insert_default().request = request;
        self.background("read the code", move || {
            Some(News::Measured { request, read: sidestack.insights(&facts).map(Box::new) })
        });
    }

    /// Shows what a commit changed. `from` is the key of what was clicked.
    pub fn show_commit(&mut self, commit: Commit, from: String) {
        let Some(facts) = self.project() else { return };
        let (dir, hash) = (facts.project.path.clone(), commit.hash.clone());
        self.error = None;
        self.close_commit();
        self.commit = Some(Opened { commit, from, about: None });
        self.background("read the commit", move || {
            Some(News::Shown { shown: commit::read(&dir, &hash), hash })
        });
    }

    pub fn close_commit(&mut self) {
        self.commit = None;
        self.diff = DiffState::default();
    }

    /// Whether a commit is on screen, in place of the project's page.
    pub fn shows_commit(&self) -> bool {
        let is_history = |facts: &Arc<Facts>| tabs::shown(self, facts) == Tab::History;
        self.commit.is_some() && self.project().is_some_and(is_history)
    }

    pub fn continue_session(&mut self, dir: PathBuf, tool: Tool, command: String) {
        self.open_agent("Can't continue the session", dir, move |rules| tool.with_rules(&command, rules));
    }

    pub fn start_agent(&mut self, tool: Tool) {
        let Some(facts) = self.project() else { return };
        self.open_agent("Can't start the agent", facts.project.path.clone(), move |rules| {
            tool.with_rules(tool.command(), rules)
        });
    }

    /// Runs an agent in `dir`. Its `command` is made from the file that tells it how to do tickets.
    fn open_agent(
        &mut self,
        failure: &'static str,
        dir: PathBuf,
        command: impl FnOnce(&Path) -> String + Send + 'static,
    ) {
        let Some(sidestack) = self.sidestack.clone() else { return };
        let open = self.outside.open;
        self.show_in_terminal(failure, move |key| {
            open(key, &dir, Some(&command(&sidestack.ticket_rules()?)))
        });
    }

    pub fn edit(&mut self) {
        self.open(Some("nvim .".into()));
    }

    /// Edits a file of the project, by its path in there.
    pub fn edit_file(&mut self, path: &str) {
        // A name with a plus in front would be a command for nvim.
        self.open(Some(format!("nvim -- {}", quote(path))));
    }

    /// Edits a file of the project from this line on.
    pub fn edit_line(&mut self, path: &str, line: usize) {
        self.open(Some(format!("nvim +{line} -- {}", quote(path))));
    }

    /// Edits two files of the project side by side.
    pub fn edit_both(&mut self, paths: &[String; 2]) {
        let [one, other] = paths.each_ref().map(|path| quote(path));
        self.open(Some(format!("nvim -O -- {one} {other}")));
    }

    pub fn tickets(&self) -> impl Iterator<Item = &Ticket> {
        let plans = self.project().into_iter().flat_map(|facts| &facts.plans);
        let ideas = self.ideas.iter().filter(|_| self.ideas_shown);
        ideas.chain(plans.flat_map(|plan| &plan.tickets).flatten())
    }

    /// The tickets on screen, each with an id that stays while it is moved. The one deleted last is among
    /// them, where [`App::restore_ticket`] would put it; see [`App::is_deleted`].
    pub fn shown_tickets(&self) -> Vec<(String, &Ticket)> {
        let mut tickets: Vec<&Ticket> = self.tickets().collect();
        if let Some((deleted, before)) = &self.deleted {
            let before = before.as_ref().and_then(|before| tickets.iter().position(|t| *t == before));
            let last = || tickets.iter().rposition(|t| t.section == deleted.section);
            let at = before.or_else(|| Some(last()? + 1)).unwrap_or(0);
            tickets.insert(at, deleted);
        }
        let mut shown: Vec<(String, &Ticket)> = Vec::new();
        for ticket in tickets.into_iter().filter(|t| !t.done || self.ticked.contains(t)) {
            let same = shown.iter().filter(|(_, t)| t.title == ticket.title).count();
            let id = if same == 0 { ticket.title.clone() } else { format!("{} #{}", ticket.title, same + 1) };
            shown.push((id, ticket));
        }
        shown
    }

    /// Whether this one of [`App::shown_tickets`] is there only to be put back. Another one may say the same.
    pub fn is_deleted(&self, ticket: &Ticket) -> bool {
        self.deleted.as_ref().is_some_and(|(deleted, _)| std::ptr::eq(deleted, ticket))
    }

    /// Moves a ticket to a place among those on screen in a list, or to its end.
    pub fn move_ticket(&mut self, id: &str, to: todo::Section, index: usize) {
        let shown = self.shown_tickets();
        let Some((_, ticket)) = shown.iter().find(|(i, _)| i == id) else { return };
        let others = shown.iter().filter(|(i, t)| i != id && t.section == to);
        let before = others.skip(index).find(|(_, t)| !self.is_deleted(t));
        let (ticket, before) = ((*ticket).clone(), before.map(|(_, ticket)| (*ticket).clone()));
        self.change_tickets(&Change::Move { ticket, to, before });
    }

    pub fn tick_ticket(&mut self, ticket: Ticket) {
        let known: Vec<Ticket> = self.tickets().filter(|t| t.done).cloned().collect();
        let (title, done) = (ticket.title.clone(), !ticket.done);
        self.change_tickets(&Change::Tick { ticket, done });
        let new = self.tickets().filter(|t| t.done && t.title == title && !known.contains(t)).cloned();
        let new: Vec<Ticket> = new.collect();
        self.ticked.extend(new);
    }

    pub fn add_ticket(&mut self) {
        let title = self.ticket.text.trim().to_owned();
        let to = if self.ideas_shown { todo::Section::Ideas } else { todo::Section::Next };
        let details = self.description.text.clone();
        if !title.is_empty() && self.change_tickets(&Change::Add { to, title, details }) {
            // Keeps the focus, for the next one.
            self.ticket.clear();
            self.description.clear();
        }
    }

    /// Shows fields for the words of an idea, with the keys in the one that is likely wanted.
    pub fn edit_idea(&mut self, id: String, idea: Ticket) {
        let mut title = TextEdit::new(idea.title.clone());
        let mut description = TextEdit::new(idea.details.clone());
        let first = if idea.details.is_empty() { &mut description } else { &mut title };
        first.focused = true;
        self.editing = Some(Editing { id, idea, title, description });
    }

    /// Writes the idea as it was worded. Without a title, nothing happens.
    pub fn save_idea(&mut self) {
        let Some(Editing { idea, title, description, .. }) = &self.editing else { return };
        let (title, details) = (title.text.trim().to_owned(), description.text.clone());
        if !title.is_empty() && self.change_tickets(&Change::Edit { ticket: idea.clone(), title, details }) {
            self.editing = None;
        }
    }

    pub fn delete_ticket(&mut self, ticket: Ticket) {
        let next = self.tickets().skip_while(|t| **t != ticket).nth(1);
        // Behind the last one of a list comes the first one of the other.
        let next = next.filter(|t| t.section == ticket.section).cloned();
        if self.change_tickets(&Change::Delete { ticket: ticket.clone() }) {
            self.deleted = Some((ticket, next));
        }
    }

    /// Takes back the last [`App::delete_ticket`].
    pub fn restore_ticket(&mut self) {
        let Some((ticket, before)) = self.deleted.clone() else { return };
        if self.change_tickets(&Change::Restore { ticket, before }) {
            self.deleted = None;
        }
    }

    /// Changes the project's `TODO.md`, or the list of ideas, and shows it as it is then. True when that
    /// worked.
    fn change_tickets(&mut self, change: &Change) -> bool {
        let (file, changed) = match (self.project(), &self.sidestack) {
            (Some(facts), _) => (todo::FILE, todo::change(&todo::TICKETS, &facts.project.path, change)),
            (None, Some(sidestack)) if self.ideas_shown => (todo::IDEAS.file, sidestack.change_ideas(change)),
            _ => return false,
        };
        self.error = match &changed {
            Ok(true) => None,
            Ok(false) => Some(format!("{file} was changed meanwhile, so nothing was written. Try again.")),
            Err(e) => Some(format!("Can't change {file}: {e:#}")),
        };
        if self.ideas_shown {
            self.read_ideas();
        } else {
            self.read_plans();
        }
        // A scan under way may have read it before.
        self.scan_again |= self.scanning;
        changed.is_ok_and(|changed| changed)
    }

    fn read_ideas(&mut self) {
        if let Some(sidestack) = &self.sidestack {
            let ideas = sidestack.ideas();
            self.take_ideas(ideas);
        }
    }

    fn take_ideas(&mut self, ideas: Result<Vec<Ticket>>) {
        match ideas {
            Ok(ideas) => self.ideas = ideas,
            Err(e) => self.error = Some(format!("Can't read your ideas: {e:#}")),
        }
    }

    fn read_docs(&mut self, key: &str) {
        let mut projects = self.projects.iter_mut().flatten();
        let Some(facts) = projects.find(|f| f.project.key() == key) else { return };
        if let Err(e) = Arc::make_mut(facts).read_docs() {
            self.error = Some(format!("Can't read the documents: {e:#}"));
        }
    }

    fn read_plans(&mut self) {
        let key = self.selected.clone();
        let mut projects = self.projects.iter_mut().flatten();
        let Some(facts) = projects.find(|f| Some(f.project.key()) == key) else { return };
        if let Err(e) = Arc::make_mut(facts).read_plans() {
            self.error = Some(format!("Can't read the plan: {e:#}"));
        }
    }

    /// The ticket to do next, which is the first that doesn't wait for the user, and the agent for it:
    /// the one used last in the project, if it is still installed.
    pub fn next_ticket(&self) -> Option<(&Ticket, Tool)> {
        let mut next = self.tickets().filter(|t| t.section == todo::Section::Next && !t.done);
        let ticket = next.find(|t| !t.is_waiting())?;
        let last = self.project()?.sessions.first().map(|session| session.tool);
        let last = last.filter(|tool| self.tools.contains(tool));
        Some((ticket, last.or(self.tools.first().copied())?))
    }

    pub fn start_ticket(&mut self) {
        // The agent may have been faster than the last look.
        self.read_plans();
        let (Some((ticket, tool)), Some(facts)) = (self.next_ticket(), self.project()) else { return };
        let (message, dir) = (todo::message(ticket), facts.project.path.clone());
        self.open_agent("Can't start the agent", dir, move |rules| tool.command_with(&message, rules));
    }

    pub fn open_terminal(&mut self) {
        self.open(None);
    }

    fn open(&mut self, command: Option<String>) {
        let Some(facts) = self.project().cloned() else { return };
        let open = self.outside.open;
        self.show_in_terminal("Can't open a terminal", move |key| {
            open(key, &facts.project.path, command.as_deref())
        });
    }

    /// What a terminal opens for: the project shown, by key, or the ideas.
    fn place(&self) -> Option<&str> {
        if self.ideas_shown { Some(IDEAS) } else { self.selected.as_deref() }
    }

    /// Runs `work` with the key of what is shown, and shows the tmux session it returns.
    fn show_in_terminal(
        &mut self,
        failure: &'static str,
        work: impl FnOnce(&str) -> Result<String> + Send + 'static,
    ) {
        let Some(project) = self.place().map(str::to_owned) else { return };
        self.error = None;
        self.background("run this", move || {
            Some(match work(&project) {
                Ok(session) => News::Session { project, session },
                Err(e) => News::Failed(format!("{failure}: {e:#}")),
            })
        });
    }

    /// The tmux session to show for the selected project: what was opened last, or its own.
    pub fn session(&self) -> Option<String> {
        let runs = |session: &String| self.programs.iter().any(|(open, _)| open == session);
        let own = || self.selected.as_deref().map(tmux::session).filter(runs);
        self.session.clone().or_else(own)
    }

    pub fn split_is_open(&self) -> bool {
        self.split.open && self.session().is_some() && self.project().is_some()
    }

    fn terminal_is_shown(&self) -> bool {
        let tab = || self.project().is_some_and(|facts| tabs::shown(self, facts) == Tab::Terminal);
        self.edits_ideas() || self.split_is_open() || tab()
    }

    /// Whether the file with the ideas is open here, in place of the list.
    pub fn edits_ideas(&self) -> bool {
        self.ideas_shown && self.session.is_some()
    }

    pub fn edit_ideas(&mut self) {
        let Some(sidestack) = &self.sidestack else { return };
        let Outside { open, programs, .. } = self.outside;
        let (dir, file) = (sidestack.data().to_owned(), todo::IDEAS.file);
        self.show_in_terminal("Can't open a terminal", move |key| {
            // It may be open since the page was left.
            let session = tmux::session(key);
            if programs().iter().any(|(open, _)| *open == session) {
                return Ok(session);
            }
            // The list is back when it ends.
            // Without nvim, the shell stays and says so.
            open(key, &dir, Some(&format!("nvim {file} && exit")))
        });
    }

    /// Shows the list again. The file stays open in tmux.
    pub fn list_ideas(&mut self) {
        self.leave_terminal();
        self.read_ideas();
    }

    /// Shows the terminal on `side` of the page, or closes the split when it is there already.
    pub fn toggle_split(&mut self, side: Side) {
        if self.split_is_open() && self.split.side == side {
            self.split.open = false;
            return;
        }
        if self.project().is_none_or(|facts| facts.status == Status::Gone) {
            return;
        }
        (self.split.side, self.split.open, self.split.preferred) = (side, true, true);
        if self.tab == Tab::Terminal {
            self.tab = Tab::default();
        }
        if self.session().is_some() {
            self.focus = Some(terminal::KEY.into());
        } else {
            self.open(None);
        }
    }

    /// Shows a tab. The terminal's takes it out of the split.
    pub fn show_tab(&mut self, tab: Tab) {
        if tab == Tab::Terminal {
            (self.split.open, self.split.preferred) = (false, false);
            self.focus = Some(terminal::KEY.into());
        }
        self.leave_tickets();
        if let Some(opened) =
            self.commit.as_ref().filter(|_| tab == Tab::History && self.tab == Tab::Terminal)
        {
            // Back from nvim, which one of its files was opened in.
            self.focus = Some(commit::diff_key(&opened.commit.hash));
            self.tab = tab;
            return;
        }
        self.open_tab(tab);
    }

    /// Opens a tab as it is at first.
    fn open_tab(&mut self, tab: Tab) {
        (self.tab, self.details) = (tab, None);
        self.close_commit();
        if self.tab == Tab::Insights {
            self.read_insights();
        }
    }

    /// Forgets what was going on in the Plan tab. A field that is gone can't tell that it lost the keys.
    fn leave_tickets(&mut self) {
        self.sorting = SortableState::new();
        self.typing_ticket = false;
        self.ticked.clear();
        self.description = TextEdit::default();
        (self.editing, self.deleted) = (None, None);
    }

    /// Shows the project's session in an area of this size.
    pub fn fit_terminal(&mut self, width: f32, height: f32) {
        self.terminal_size = Some(Screen::fitting(width, height));
        self.prepare_terminal();
    }

    fn prepare_terminal(&mut self) {
        let (Some(size), Some(waker), Some(session)) =
            (self.terminal_size, self.waker.clone(), self.session())
        else {
            return;
        };
        if let Some(screen) = self.screen.as_mut().filter(|screen| screen.session == session) {
            screen.resize(size);
            screen.refresh();
            return;
        }
        let home = std::env::home_dir().unwrap_or("/".into());
        let command = (self.outside.attach)(&session);
        match Screen::run(&command, &session, &home, size, self.dark.get(), waker) {
            Ok(screen) => {
                self.screen = Some(screen);
                self.focus = Some(terminal::KEY.into());
            }
            Err(e) => self.error = Some(format!("Can't show the terminal: {e:#}")),
        }
    }

    /// Takes in what was printed. True when that changed more of the window than the terminal's rows.
    fn refresh_terminal(&mut self) -> bool {
        let Some(screen) = &mut self.screen else { return false };
        screen.set_dark(self.dark.get());
        let had_caret = screen.has_caret();
        let changed = screen.refresh();
        let caret_changed = screen.has_caret() != had_caret;
        let over = screen.ended;
        if over {
            if self.ideas_shown {
                self.read_ideas();
            } else {
                // Its tab goes with it, unless the session goes on: then it is there to show again.
                self.split.open = false;
            }
            let ended = self.screen.take().map(|screen| screen.session);
            self.programs.retain(|(session, _)| Some(session) != ended.as_ref());
            self.session = None;
            self.find_agents();
        }
        // Output behind another tab changes nothing on screen.
        let shown = changed && self.terminal_is_shown();
        self.redraw_terminal |= shown;
        over || shown && caret_changed
    }

    /// Whether a menu or a field gets what is typed.
    fn keys_are_taken(&self) -> bool {
        let menu = self.open_select.is_some() || self.project_menu.is_some() || self.group_menu.is_some();
        menu || self.naming.is_some() || self.new_project.is_some() || self.typing_ticket
    }

    /// Gives a key to the terminal while it is shown, whatever has the focus. Those with ⌘ stay with the app.
    pub fn terminal_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !self.terminal_is_shown() || self.keys_are_taken() {
            return false;
        }
        let Some(screen) = &mut self.screen else { return false };
        if event.is_command('c') {
            if tx.text_selection().is_some() {
                // Text of the page, next to the terminal.
                return false;
            }
            if let Some(text) = screen.selected() {
                tx.copy(text);
            }
        } else if event.is_command('v') {
            tx.read_clipboard(|s: &mut App, content, _| {
                if let Some(screen) = &mut s.screen {
                    screen.paste(content.text());
                }
            });
        } else if event.mods.cmd {
            return false;
        } else {
            screen.key(event);
        }
        self.refresh_terminal();
        true
    }

    /// Text of an input method, such as an accented letter.
    pub fn terminal_text(&mut self, text: &str) -> bool {
        let shown = self.terminal_is_shown() && !self.keys_are_taken();
        let Some(screen) = self.screen.as_mut().filter(|_| shown) else { return false };
        screen.text(text);
        true
    }

    pub fn browse(&mut self) {
        if let Some(page) = self.project().and_then(|f| f.git.as_ref()?.page.clone()) {
            self.browse_to(page);
        }
    }

    /// Opens a link in `doc`, a document by its path in the project: a page in the browser, a file in its tab
    /// or in nvim.
    pub fn follow(&mut self, doc: &str, link: &str) {
        if is_address(link) {
            return self.browse_to(link.to_owned());
        }
        let Some(facts) = self.project() else { return };
        match docs::linked(&facts.project.path, doc, link) {
            Ok(path) if facts.docs.iter().any(|doc| doc.path == path) => {
                let is_readme = facts.readme().is_some_and(|doc| doc.path == path);
                self.error = None;
                self.show_tab(if is_readme { Tab::Readme } else { Tab::Doc(path) });
            }
            Ok(path) => self.edit_file(&path),
            Err(e) => self.error = Some(format!("Can't open {link}: {e:#}")),
        }
    }

    pub fn browse_to(&mut self, address: String) {
        let browse = self.outside.browse;
        self.error = None;
        self.background("open this", move || {
            browse(&address).err().map(|e| News::Failed(format!("Can't open {address}: {e:#}")))
        });
    }

    fn update_tray(&mut self) {
        let menu = tray::menu(self);
        if let Some((tray, shown)) = &mut self.tray
            && *shown != menu
        {
            tray.set_menu(menu.clone());
            *shown = menu;
        }
    }

    pub fn toggle_login(&mut self) {
        let enable = !self.login.is_some_and(LoginItemStatus::is_enabled);
        self.background("change login items", move || Some(News::Login(login_item::set_enabled(enable))));
    }

    pub fn quit(&mut self) {
        let Some(sidestack) = &self.sidestack else { return };
        let placed = self.placement.as_ref().map(|p| placement::save(sidestack.data(), p));
        for saved in placed.into_iter().chain([split::save(sidestack.data(), &self.split)]) {
            if let Err(e) = saved {
                eprintln!("sidestack: {e:#}");
            }
        }
    }

    /// Has the window take in news soon.
    pub fn wake(&self) {
        if let Some(wake) = &self.waker {
            wake();
        }
    }

    pub fn outbox(&self) -> Sender<News> {
        self.outbox.clone()
    }

    pub fn model(&self) -> &str {
        self.sidestack.as_ref().map_or("", |s| &s.config.llm.model)
    }

    pub fn project(&self) -> Option<&Arc<Facts>> {
        let key = self.selected.as_ref()?;
        self.projects.as_ref()?.iter().find(|f| f.project.key() == *key)
    }

    pub fn select(&mut self, key: String) {
        self.leave_page();
        self.welcome = false;
        self.selected = Some(key);
        self.fill_split();
        self.look();
    }

    pub fn show_ideas(&mut self) {
        self.leave_page();
        self.ideas_shown = true;
        self.read_ideas();
    }

    /// Where the ideas are kept.
    pub fn ideas_file(&self) -> String {
        let file = |s: &Arc<Sidestack>| s.shorten(&s.data().join(todo::IDEAS.file));
        self.sidestack.as_ref().map(file).unwrap_or_default()
    }

    /// Shows the ideas, with the keys in the field for a new one.
    pub fn start_new_idea(&mut self) {
        self.show_ideas();
        self.ticket.focused = true;
    }

    fn leave_page(&mut self) {
        (self.selected, self.ideas_shown) = (None, false);
        self.insights = None;
        self.open_tab(Tab::default());
        self.whole_plans.clear();
        self.leave_tickets();
        self.ticket = TextEdit::default();
        self.error = None;
        self.path_copied.reset();
        self.leave_terminal();
    }

    pub fn toggle_whole_plan(&mut self, path: &str) {
        if !self.whole_plans.remove(path) {
            self.whole_plans.insert(path.to_owned());
        }
    }

    /// Shows the project's session in a split that is open already: its size won't change.
    fn fill_split(&mut self) {
        if self.screen.is_none() && self.split_is_open() {
            self.prepare_terminal();
        }
    }

    /// Stops showing a session. It goes on in tmux.
    fn leave_terminal(&mut self) {
        (self.session, self.screen) = (None, None);
    }

    pub fn scan(&mut self) {
        self.find_agents();
        self.tools = (self.outside.tools)();
        if self.welcome {
            self.missing = (self.outside.missing)();
        }
        let Some(sidestack) = self.sidestack.clone() else { return };
        if self.scanning {
            self.scan_again = true;
            return;
        }
        self.scanning = self.background("scan projects", move || Some(News::Scanned(scan(&sidestack))));
    }

    /// Has the LLM write the selected project's README.
    pub fn write_readme(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let key = facts.project.key();
        if self.writing.contains(&key) {
            return;
        }
        self.failed.remove(&key);
        let work = {
            let key = key.clone();
            move || Some(News::Written { key, result: sidestack.write_readme(&facts) })
        };
        if self.background("write a README", work) {
            self.writing.insert(key);
        }
    }

    /// Runs `work` off the UI thread and delivers its news. False when it could not start.
    fn background(&mut self, name: &str, work: impl FnOnce() -> Option<News> + Send + 'static) -> bool {
        let (outbox, waker) = (self.outbox.clone(), self.waker.clone());
        let started = rune::task::spawn(name.to_owned(), move || {
            if let Some(news) = work() {
                deliver(&outbox, waker, news);
            }
        });
        if let Err(e) = &started {
            self.error = Some(format!("Can't {name}: {e}"));
        }
        started.is_ok()
    }

    /// [`App::receive`], and what of it needs the window.
    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let mut changed = self.receive();
        changed |= self.path_copied.poll(tx.clock());
        self.update_menu();
        if std::mem::take(&mut self.redraw_terminal)
            && let Some(screen) = &self.screen
        {
            changed |= !screen.redraw(tx);
        }
        if let Some(text) = self.screen.as_mut().and_then(Screen::copied) {
            tx.copy(text);
        }
        if let Some(key) = self.reveal.take() {
            tx.scroll_into_view(key);
        }
        if let Some(key) = self.focus.take() {
            tx.focus(key, false);
        }
        changed
    }

    /// Takes in what the background work found. True when something other than the terminal's rows changed.
    pub fn receive(&mut self) -> bool {
        let mut changed = self.refresh_terminal();
        while let Ok(mut news) = self.inbox.try_recv() {
            if let News::Looked { agents: Ok(agents), .. } = &mut news {
                agents::settle(agents, self.projects.as_deref().unwrap_or_default());
            }
            // Most of these change nothing worth drawing.
            changed |= match &news {
                News::Tick => false,
                News::Looked { agents: Ok(agents), programs, .. } => {
                    *agents != self.agents || *programs != self.programs
                }
                _ => true,
            };
            match news {
                News::Tick => self.tick(&ZonedDateTime::now()),
                News::Notifications(permission) => self.notifications = Some(permission),
                News::Focused if !self.scanning => self.scan(),
                News::Focused => {}
                News::Session { project, session } => {
                    if self.place() == Some(&project) {
                        self.session = Some(session);
                        if self.ideas_shown {
                            // The field for a new one is gone, and can't tell that it lost the keys.
                            self.typing_ticket = false;
                        } else if self.split.preferred {
                            self.split.open = true;
                        } else {
                            self.tab = Tab::Terminal;
                        }
                        self.focus = Some(terminal::KEY.into());
                        self.prepare_terminal();
                    }
                }
                News::Looked { agents, programs, outdated } => {
                    self.looking = false;
                    self.programs = programs;
                    self.fill_split();
                    let states = |agents: &[Agent]| -> Vec<_> {
                        agents.iter().map(|agent| (agent.pid, agent.state)).collect()
                    };
                    let before = states(&self.agents);
                    match agents {
                        Ok(agents) => self.agents = agents,
                        Err(e) => self.error = Some(format!("Can't look for running agents: {e:#}")),
                    }
                    // Its sessions, and what is left of one, change when an agent stops or goes on.
                    let shows_sessions = self.tab == Tab::History || self.details.is_some();
                    let turned = shows_sessions && states(&self.agents) != before;
                    // It may have been read again meanwhile.
                    let still = |old: &Arc<Facts>| self.project().is_some_and(|now| Arc::ptr_eq(now, old));
                    if (turned || outdated.as_ref().is_some_and(still)) && !self.scanning {
                        self.scan();
                    } else if self.search {
                        self.look();
                    }
                }
                News::Reviewed { request, review } => {
                    if let Some(details) = self.details.as_mut().filter(|_| request == self.requests) {
                        details.review = Some(review.map_err(|e| format!("{e:#}")));
                    }
                }
                News::Measured { request, read } => {
                    if let Some(page) = self.insights.as_mut().filter(|page| page.request == request) {
                        page.read = Some(read.map(|read| *read).map_err(|e| format!("{e:#}")));
                    }
                }
                News::Shown { hash, shown } => {
                    let terminal_is_shown = self.terminal_is_shown();
                    if let Some(opened) = self.commit.as_mut().filter(|opened| opened.commit.hash == hash) {
                        let shown = shown.map(|shown| {
                            self.diff = shown.diff.into_state();
                            // For its keys. The terminal gets them all while it is shown.
                            if !terminal_is_shown {
                                self.focus = Some(commit::diff_key(&hash));
                            }
                            shown.about
                        });
                        opened.about = Some(shown.map_err(|e| format!("{e:#}")));
                    }
                }
                News::Failed(why) => self.error = Some(why),
                News::Login(result) => {
                    let asked = self.login.is_some();
                    let problem = match result {
                        Ok(status) => {
                            self.login = Some(status);
                            (status == LoginItemStatus::RequiresApproval).then(|| {
                                "Allow Sidestack in System Settings under General, Login Items.".to_owned()
                            })
                        }
                        Err(e) => Some(format!("Can't change login items: {e}")),
                    };
                    // The menu can't show it, and the window may be closed.
                    if let Some(problem) = problem.filter(|_| asked) {
                        self.error = Some(problem);
                        if let Some(handle) = &self.handle {
                            handle.open();
                        }
                    }
                }
                News::Written { key, result } => {
                    self.writing.remove(&key);
                    match result {
                        Ok(()) => {
                            // Shown at once, and a scan under way may not have seen it.
                            self.read_docs(&key);
                            self.scan();
                        }
                        Err(e) => {
                            self.failed.insert(key, format!("{e:#}"));
                        }
                    }
                }
                News::Scanned(result) => {
                    self.scanning = false;
                    let again = std::mem::take(&mut self.scan_again);
                    match result {
                        // It may show things as they were before the change.
                        Ok(_) if again => {}
                        Ok(scan) => {
                            self.show(scan);
                            self.send_reminder();
                        }
                        Err(e) => self.error = Some(format!("Can't read your projects: {e:#}")),
                    }
                    if again {
                        self.scan();
                    }
                }
            }
        }
        if changed {
            self.update_tray();
        }
        changed
    }

    fn show(&mut self, scan: Scan) {
        self.now = scan.time;
        agents::settle(&mut self.agents, &scan.facts);
        self.projects = Some(scan.facts);
        let there = |key: &mut String| self.projects.iter().flatten().any(|f| f.project.key() == *key);
        if let Some(key) = self.created.take_if(there) {
            self.reveal = Some(key.clone());
            self.select(key);
        }
        self.take_ideas(scan.ideas);
        if self.project().is_none() && !self.ideas_shown && !self.welcome {
            self.select_first();
        }
        self.read_details();
        if self.tab == Tab::Insights {
            self.read_insights();
        }
    }

    fn select_first(&mut self) {
        let first = self.projects.iter().flatten().next();
        self.selected = first.map(|f| f.project.key());
        self.insights = None;
        self.open_tab(Tab::default());
        self.leave_terminal();
    }
}

/// Whether a link is for the browser or the mail program.
fn is_address(link: &str) -> bool {
    ["https://", "http://", "mailto:"].iter().any(|start| link.starts_with(start))
}

/// Whether [`App::follow`] opens such a link. Not one to a heading of the same document, nor to another app.
pub fn can_follow(link: &str) -> bool {
    let names_app = link.split_once(':').is_some_and(|(start, _)| !start.contains(['/', '#', '?']));
    is_address(link) || !(link.starts_with('#') || names_app)
}

fn deliver(outbox: &Sender<News>, waker: Option<Waker>, news: News) {
    // Sending fails only when the app is gone.
    if outbox.send(news).is_ok()
        && let Some(wake) = waker
    {
        wake();
    }
}

fn scan(sidestack: &Sidestack) -> Result<Scan> {
    let facts = sidestack.scan()?.into_iter().map(Arc::new).collect();
    Ok(Scan { facts, ideas: sidestack.ideas(), time: Timestamp::now() })
}
