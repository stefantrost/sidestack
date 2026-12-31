//! The window's state. Everything slow runs in the background and reports back as [`News`].

mod branches;
mod checking;
mod commit;
mod effect;
mod map;
mod menus;
mod merging;
mod news;
mod page;
mod projects;
mod pulls;
mod reminders;
mod reviewing;
mod river;
mod security;
mod tabs;
mod terminal;
mod tickets;
mod writing;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;
use rune::login_item::{self, LoginItemError, LoginItemStatus};
use rune::{AppHandle, SharedWindowSpec, Tray, TrayItem, Tx, Waker, WindowHandle, WindowPlacement};
use rune_kit::CopyButtonState;
use rune_kit::diff::DiffState;
use rune_kit::shell::PaneState;
use rune_notify::Permission;
use serde_json::Value;
use sidestack_core::config::Provider;
use sidestack_core::describe::Sign;
use sidestack_core::reminder::Log;
use sidestack_core::todo::{self, Ticket};
use sidestack_core::tools::Tool;
use sidestack_core::{Agent, Arrangement, Config, Facts, Sidestack};

use crate::outside::Outside;
use crate::placement;
use crate::split::{self, Split};
use crate::terminal::{Screen, Size};

use checking::Checking;
use news::{Mail, Outbox, Setting, Underway};
use projects::Arranging;
use reminders::Remind;
use tickets::Planning;

use branches::Starting;
pub use commit::{Opened, diff_key};
pub use map::{Direction, FlowPage, Lens, MapPage, TracePage};
pub use menus::Offers;
pub use merging::Step;
pub use news::News;
pub use page::{Details, InsightsPage, can_follow};
pub use projects::{Naming, NewProject};
pub use pulls::{GitHub, OpenedPull, PULL_PAGE, PullPart, PullsPage, has_pulls, pull_key};
pub use reviewing::Review;
pub use river::{RiverPage, Room, Zoom};
pub use security::SecurityPage;
pub use tabs::Tab;
pub use tickets::Editing;
pub use writing::{Draft, Drafts};

#[derive(Default)]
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
    pub planning: Planning,
    /// Tickets and reviews whose agents aren't seen yet.
    starting: Starting,
    /// The tab chosen for that project; see [`App::shown_tab`].
    pub tab: Tab,
    /// The session shown in the History tab in place of the list.
    pub details: Option<Details>,
    /// What the project's code tells, since one of those tabs was first opened.
    pub insights: Option<InsightsPage>,
    /// What was found in the project, since the Security tab was first opened.
    pub security: Option<SecurityPage>,
    pub github: GitHub,
    /// The pull requests of the project, since the PRs tab was first opened.
    pub pulls: Option<PullsPage>,
    /// What the user writes on them.
    drafts: Drafts,
    /// By the keys of projects, when it was last looked for something that can't wait, and what there is.
    alarms: HashMap<String, (Timestamp, Option<Sign>)>,
    /// Whether the lists of known holes are being downloaded.
    pub is_downloading: bool,
    /// How often a session or the code was read.
    requests: u32,
    /// The commit shown in place of the page.
    pub commit: Option<Opened>,
    /// What it changed, or the pull request that is shown.
    pub diff: DiffState,
    /// The file of these changes that the user chose last.
    chosen_file: Option<usize>,
    /// Paths of that project's plans to show in full.
    pub whole_plans: HashSet<String>,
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
    pub checking: Checking,
    /// The icon in the top bar and the menu it shows. `None` in tests.
    tray: Option<(Tray, Vec<TrayItem>)>,
    /// What the menu bar was made for.
    offers: Offers,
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
    pub arranging: Arranging,
    pub new_project: Option<NewProject>,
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
    underway: Underway,
    mail: Mail,
}

/// Which reminders were sent and how the project list is arranged, from the app's data folder. With what to
/// tell the user when that can't be read.
fn remembered(data: Option<&Path>) -> (Log, Option<Arrangement>, Option<String>) {
    let Some(data) = data else { return (Log::default(), Some(Arrangement::default()), None) };
    let mut error = None;
    let reminders = Log::load(data).unwrap_or_else(|e| {
        error = Some(format!("Can't tell which reminders were sent: {e:#}"));
        Log::default()
    });
    let arrangement = Arrangement::load(data);
    let arrangement = arrangement.map_err(|e| error = Some(format!("Can't read your groups: {e:#}"))).ok();
    (reminders, arrangement, error)
}

impl App {
    pub fn new(sidestack: Result<Sidestack>, outside: Outside) -> App {
        let (sidestack, problem) = match sidestack {
            Ok(sidestack) => (Some(Arc::new(sidestack)), None),
            Err(e) => (None, Some(format!("Can't start: {e:#}"))),
        };
        let data = sidestack.as_ref().map(|s| s.data());
        let (reminders, arrangement, error) = remembered(data);
        App {
            sidebar: PaneState::new(270.0).range(200.0, 420.0),
            split: data.map(split::load).unwrap_or_default(),
            dark: Cell::new(true),
            error: problem.or(error),
            now: Timestamp::now(),
            placement: data.and_then(placement::load),
            arrangement,
            github: GitHub::load(sidestack.as_deref()),
            welcome: sidestack.as_ref().is_some_and(|s| s.config.has_no_places()),
            reminders,
            sidestack,
            outside,
            ..App::default()
        }
    }

    pub fn start(&mut self, waker: Waker) {
        self.mail.outbox.waker = Some(waker);
        self.scan();
        let login = || Some(News::Setting(Setting::Login(Ok(login_item::status()))));
        self.background("check login items", login);
        self.look_at_commit_check();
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
        if self.checking.is_wanted() {
            self.check_commits(true);
        }
    }

    /// The folder that `text` stands for in the config.
    pub fn expand(&self, text: &str) -> PathBuf {
        self.sidestack.as_ref().map(|s| s.expand(text)).unwrap_or_default()
    }

    /// `path` as it is written in the config.
    pub fn shorten(&self, path: &Path) -> String {
        self.sidestack.as_ref().map(|s| s.shorten(path)).unwrap_or_default()
    }

    /// Shows `window`, which is the one for the settings, or the one that is open already.
    pub fn show_settings(&mut self, window: SharedWindowSpec<App>) {
        let Some(handle) = &self.handle else { return };
        match &self.settings_window {
            Some(open) if !open.is_closed() => open.open(),
            _ => {
                self.reminder_answer = None;
                self.settings_window = Some(handle.open_shared_window(window));
            }
        }
        self.check_notifications();
        self.look_at_commit_check();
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
                self.look_at_commit_check();
                self.scan();
            }
            Err(e) => self.settings_problem = Some(format!("Can't save this change: {e:#}")),
        }
    }

    /// Only an installed app can.
    pub fn can_start_at_login(&self) -> bool {
        self.login.is_some_and(|l| !matches!(l, LoginItemStatus::NotFound | LoginItemStatus::Unsupported))
    }

    pub fn toggle_login(&mut self) {
        let enable = !self.login.is_some_and(LoginItemStatus::is_enabled);
        let change = move || Some(News::Setting(Setting::Login(login_item::set_enabled(enable))));
        self.background("change login items", change);
    }

    fn take_login(&mut self, result: Result<LoginItemStatus, LoginItemError>) {
        let asked = self.login.is_some();
        let problem = match result {
            Ok(status) => {
                self.login = Some(status);
                (status == LoginItemStatus::RequiresApproval)
                    .then(|| "Allow Sidestack in System Settings under General, Login Items.".to_owned())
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

    /// Lets the state change the window and the menu bar.
    pub fn control(&mut self, handle: AppHandle<App>) {
        self.handle = Some(handle);
    }

    /// Brings the window back when it is closed: the menu bar is still there then.
    pub fn show_window(&self) {
        if let Some(handle) = self.handle.as_ref().filter(|handle| !handle.is_visible()) {
            handle.open();
        }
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
        self.mail.outbox.wake();
    }

    pub fn outbox(&self) -> Outbox {
        self.mail.outbox.clone()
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
        self.open_first_tab();
        self.fill_split();
        self.look();
        self.look_for_harm();
    }

    fn select_first(&mut self) {
        let first = self.projects.iter().flatten().next();
        self.selected = first.map(|f| f.project.key());
        (self.insights, self.security, self.pulls) = (None, None, None);
        self.leave_terminal();
        self.open_first_tab();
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
        self.planning.ticket.focused = true;
    }

    fn leave_page(&mut self) {
        (self.selected, self.ideas_shown) = (None, false);
        (self.insights, self.security, self.pulls) = (None, None, None);
        self.open_tab(Tab::default());
        self.whole_plans.clear();
        self.planning = Planning::default();
        self.error = None;
        self.path_copied.reset();
        self.leave_terminal();
    }

    /// [`App::receive`], and what of it needs the window.
    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        let mut changed = self.receive();
        changed |= self.path_copied.poll(tx.clock());
        if std::mem::take(&mut self.redraw_terminal)
            && let Some(screen) = &self.screen
        {
            changed |= !screen.redraw(tx);
        }
        if let Some(text) = self.screen.as_mut().and_then(Screen::copied) {
            tx.copy(text);
        }
        if let Some(key) = self.arranging.reveal.take() {
            tx.scroll_into_view(key);
        }
        if let Some(key) = self.focus.take() {
            tx.focus(key, false);
        }
        changed
    }
}
