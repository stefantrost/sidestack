//! The window's state. Everything slow runs in the background and reports back as [`News`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use jiff::{Timestamp, ZonedDateTime};
use rune::login_item::{self, LoginItemError, LoginItemStatus};
use rune::{AppHandle, Tray, TrayItem, Waker, WindowHandle, WindowPlacement};
use rune_kit::shell::PaneState;
use rune_notify::Permission;
use serde_json::{Value, json};
use sidestack_core::reminder::{self, Log};
use sidestack_core::sessions::{Session, Tool};
use sidestack_core::{Agent, Briefing, Config, Facts, Sidestack, Stored, Terminal};

use crate::outside::Outside;
use crate::tabs::Tab;
use crate::{placement, settings, tray};

/// How often to check whether the weekly reminder is due.
const TICK: Duration = Duration::from_secs(60);
/// How often to look for running agents while the window is open.
const WATCH: Duration = Duration::from_secs(4);

pub enum News {
    Scanned(Result<Scan>),
    Written {
        key: String,
        result: Result<Option<Briefing>>,
    },
    Agents(Result<Vec<Agent>>),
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
    /// By project key.
    stored: HashMap<String, Stored>,
    time: Timestamp,
}

pub struct App {
    pub sidebar: PaneState,
    /// `None` until the first scan is done. Most recently active first.
    pub projects: Option<Vec<Arc<Facts>>>,
    pub stored: HashMap<String, Stored>,
    /// Agents running in the projects, those that need the user first.
    pub agents: Vec<Agent>,
    /// Key of the project shown.
    pub selected: Option<String>,
    /// The tab chosen for that project; see [`crate::tabs::shown`].
    pub tab: Tab,
    /// Keys of projects whose summary is being written.
    pub writing: HashSet<String>,
    /// Why the last summary of a project failed, by key.
    pub failed: HashMap<String, String>,
    pub error: Option<String>,
    /// When the facts were read.
    pub now: Timestamp,
    /// Where the window is, to reopen it there.
    pub placement: Option<WindowPlacement>,
    /// Whether the app starts at login. `None` until known.
    pub login: Option<LoginItemStatus>,
    /// The icon in the top bar and the menu it shows. `None` in tests.
    tray: Option<(Tray, Vec<TrayItem>)>,
    /// Shows the window when something needs the user. `None` in tests.
    handle: Option<AppHandle<App>>,
    /// Whether the system shows our notifications. `None` until known.
    pub notifications: Option<Permission>,
    /// The menu that is open, by key.
    pub open_select: Option<&'static str>,
    /// The terminals installed.
    pub terminals: Vec<Terminal>,
    /// The coding agents installed, looked up with every scan.
    pub tools: Vec<Tool>,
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
    finding_agents: bool,
    /// Whether something changed during the current scan.
    scan_again: bool,
    outbox: Sender<News>,
    inbox: Receiver<News>,
    waker: Option<Waker>,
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
        let (outbox, inbox) = mpsc::channel();
        App {
            sidebar: PaneState::new(270.0).range(200.0, 420.0),
            projects: None,
            stored: HashMap::new(),
            agents: Vec::new(),
            selected: None,
            tab: Tab::default(),
            writing: HashSet::new(),
            failed: HashMap::new(),
            error,
            now: Timestamp::now(),
            placement: sidestack.as_ref().and_then(|s| placement::load(s.data())),
            login: None,
            tray: None,
            handle: None,
            notifications: None,
            open_select: None,
            terminals: (outside.terminals)(),
            tools: Vec::new(),
            settings_problem: None,
            reminder_answer: None,
            settings_window: None,
            reminders,
            remind: None,
            sidestack,
            outside,
            scanning: false,
            finding_agents: false,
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

    pub fn config_path(&self) -> String {
        self.sidestack.as_ref().map(|s| s.config_file().display().to_string()).unwrap_or_default()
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
                self.sidestack = Some(Arc::new(changed));
                if rescheduled {
                    self.restart_reminders();
                }
                // Whether a summary is current depends on who writes them.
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

    pub fn attach(&mut self, tray: Tray, handle: AppHandle<App>) {
        self.tray = Some((tray, Vec::new()));
        self.watch_agents(handle.clone());
        self.handle = Some(handle);
        self.update_tray();
    }

    /// Looks for running agents while the window is open.
    fn watch_agents(&mut self, handle: AppHandle<App>) {
        let watch = move || {
            loop {
                thread::sleep(WATCH);
                if handle.is_visible() {
                    handle.update_if(|s, _| {
                        s.find_agents();
                        false
                    });
                }
            }
        };
        if let Err(e) = thread::Builder::new().name("agent watch".into()).spawn(watch) {
            self.error = Some(format!("Can't keep an eye on running agents: {e}"));
        }
    }

    fn find_agents(&mut self) {
        let Some(sidestack) = self.sidestack.clone().filter(|_| !self.finding_agents) else { return };
        let agents = self.outside.agents;
        self.finding_agents =
            self.background("look for agents", move || Some(News::Agents(agents(&sidestack))));
    }

    /// The running agent to go to from the project shown.
    pub fn agent(&self) -> Option<&Agent> {
        self.agents_here().next()
    }

    pub fn agents_here(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().filter(|a| self.selected.as_ref() == Some(&a.project))
    }

    /// Where projects open: the user's choice while it is installed.
    pub fn terminal(&self) -> Option<Terminal> {
        let chosen = self.config().and_then(|c| c.terminal).filter(|t| self.terminals.contains(t));
        chosen.or(self.terminals.first().copied())
    }

    pub fn choose_terminal(&mut self, terminal: Terminal) {
        self.change_settings(json!({"terminal": terminal}));
        // Asked for in the main window, so that's where a problem shows.
        self.error = self.settings_problem.take();
    }

    /// Sessions of the project shown that seem to be running: continuing one would open it twice.
    pub fn open_sessions(&self) -> Vec<&Session> {
        let mut open: Vec<&Session> = Vec::new();
        for agent in self.agents_here() {
            // An agent's newest session in its folder is most likely the one it has open.
            let sessions = self.project().into_iter().flat_map(|f| &f.sessions);
            let mut own = sessions.filter(|s| Some(s.tool) == agent.tool && s.cwd == agent.cwd);
            open.extend(own.find(|s| !open.iter().any(|o| std::ptr::eq(*o, *s))));
        }
        open
    }

    /// Goes to the project's running agent, continues its last session or starts a new one.
    pub fn resume(&mut self) {
        let (Some(terminal), Some(sidestack), Some(facts)) =
            (self.terminal(), self.sidestack.clone(), self.project().cloned())
        else {
            return;
        };
        let start = self.tools.first().map(|tool| tool.command());
        let Outside { agents, go_to, open, .. } = self.outside;
        self.attempt("Can't continue", move || {
            // Looked up anew: with one that has just been started, this would open it twice.
            let key = facts.project.key();
            if let Some(agent) = agents(&sidestack)?.into_iter().find(|a| a.project == key) {
                return go_to(&agent, terminal);
            }
            let last = facts.sessions.first().and_then(|s| Some((&s.cwd, s.resume()?)));
            match (last, start) {
                (Some((dir, command)), _) => open(terminal, dir, Some(&command)),
                (None, Some(command)) => open(terminal, &facts.project.path, Some(command)),
                (None, None) => Ok(()),
            }
        });
    }

    pub fn continue_session(&mut self, dir: PathBuf, command: String) {
        let Some(terminal) = self.terminal() else { return };
        let open = self.outside.open;
        self.attempt("Can't continue the session", move || open(terminal, &dir, Some(&command)));
    }

    pub fn start_agent(&mut self, tool: Tool) {
        self.open(Some(tool.command()));
    }

    pub fn edit(&mut self) {
        self.open(Some("nvim ."));
    }

    pub fn open_terminal(&mut self) {
        self.open(None);
    }

    fn open(&mut self, command: Option<&'static str>) {
        let (Some(terminal), Some(facts)) = (self.terminal(), self.project().cloned()) else { return };
        let open = self.outside.open;
        self.attempt("Can't open a terminal", move || open(terminal, &facts.project.path, command));
    }

    pub fn browse(&mut self) {
        let Some(page) = self.project().and_then(|f| f.git.as_ref()?.page.clone()) else { return };
        let browse = self.outside.browse;
        self.attempt("Can't open the repository page", move || browse(&page));
    }

    fn attempt(&mut self, failure: &'static str, work: impl FnOnce() -> Result<()> + Send + 'static) {
        self.error = None;
        self.background("run this", move || work().err().map(|e| News::Failed(format!("{failure}: {e:#}"))));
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
        if let (Some(sidestack), Some(placement)) = (&self.sidestack, &self.placement)
            && let Err(e) = placement::save(sidestack.data(), placement)
        {
            eprintln!("sidestack: {e:#}");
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
        self.selected = Some(key);
        self.tab = Tab::default();
        self.error = None;
    }

    pub fn scan(&mut self) {
        self.find_agents();
        self.tools = (self.outside.tools)();
        let Some(sidestack) = self.sidestack.clone() else { return };
        if self.scanning {
            self.scan_again = true;
            return;
        }
        self.scanning = self.background("scan projects", move || Some(News::Scanned(scan(&sidestack))));
    }

    /// Writes a new summary of the selected project, even when nothing changed.
    pub fn write_summary(&mut self) {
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
            move || Some(News::Written { key, result: sidestack.briefing(&facts, true) })
        };
        if self.background("write summary", work) {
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

    /// Takes in what the background work found. True when something changed.
    pub fn receive(&mut self) -> bool {
        let mut changed = false;
        while let Ok(news) = self.inbox.try_recv() {
            // Most of these change nothing worth drawing.
            changed |= match &news {
                News::Tick => false,
                News::Agents(Ok(agents)) => *agents != self.agents,
                _ => true,
            };
            match news {
                News::Tick => self.tick(&ZonedDateTime::now()),
                News::Notifications(permission) => self.notifications = Some(permission),
                News::Focused if !self.scanning => self.scan(),
                News::Focused => {}
                News::Agents(result) => {
                    self.finding_agents = false;
                    match result {
                        Ok(agents) => self.agents = agents,
                        Err(e) => self.error = Some(format!("Can't look for running agents: {e:#}")),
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
                        Ok(Some(briefing)) => {
                            self.stored.insert(key, Stored { briefing, current: true });
                            // A scan under way may bring back the summary this one replaced.
                            self.scan();
                        }
                        Ok(None) => {}
                        Err(e) => {
                            self.failed.insert(key, format!("{e:#}"));
                        }
                    }
                }
                News::Scanned(result) => {
                    self.scanning = false;
                    match result {
                        Ok(scan) => {
                            self.show(scan);
                            self.send_reminder();
                        }
                        Err(e) => self.error = Some(format!("Can't read your projects: {e:#}")),
                    }
                    if std::mem::take(&mut self.scan_again) {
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
        self.stored = scan.stored;
        self.projects = Some(scan.facts);
        if self.project().is_none() {
            let first = self.projects.iter().flatten().next();
            self.selected = first.map(|f| f.project.key());
            self.tab = Tab::default();
        }
    }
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
    let facts: Vec<Arc<Facts>> = sidestack.scan()?.into_iter().map(Arc::new).collect();
    let mut stored = HashMap::new();
    for facts in &facts {
        if let Some(briefing) = sidestack.stored_briefing(facts)? {
            stored.insert(facts.project.key(), briefing);
        }
    }
    Ok(Scan { facts, stored, time: Timestamp::now() })
}
