//! The window's state. Everything slow runs in the background and reports back as [`News`].

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use anyhow::Result;
use jiff::Timestamp;
use rune::login_item::{self, LoginItemError, LoginItemStatus};
use rune::{AppHandle, Tray, TrayItem, Waker, WindowPlacement};
use rune_kit::shell::PaneState;
use sidestack_core::{Briefing, Facts, Sidestack, Stored};

use crate::{placement, tray};

pub type Launch = fn(&Path) -> io::Result<()>;

pub enum News {
    Scanned(Result<Scan>),
    Written {
        key: String,
        result: Result<Option<Briefing>>,
    },
    TerminalFailed(io::Error),
    Login(Result<LoginItemStatus, LoginItemError>),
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
    /// Key of the project shown.
    pub selected: Option<String>,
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
    sidestack: Option<Arc<Sidestack>>,
    open_terminal: Launch,
    scanning: bool,
    /// Whether something changed during the current scan.
    scan_again: bool,
    outbox: Sender<News>,
    inbox: Receiver<News>,
    waker: Option<Waker>,
}

impl App {
    pub fn new(sidestack: Result<Sidestack>, open_terminal: Launch) -> App {
        let (sidestack, error) = match sidestack {
            Ok(sidestack) => (Some(Arc::new(sidestack)), None),
            Err(e) => (None, Some(format!("Can't start: {e:#}"))),
        };
        let (outbox, inbox) = mpsc::channel();
        App {
            sidebar: PaneState::new(270.0).range(200.0, 420.0),
            projects: None,
            stored: HashMap::new(),
            selected: None,
            writing: HashSet::new(),
            failed: HashMap::new(),
            error,
            now: Timestamp::now(),
            placement: sidestack.as_ref().and_then(|s| placement::load(s.data())),
            login: None,
            tray: None,
            handle: None,
            sidestack,
            open_terminal,
            scanning: false,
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
    }

    pub fn attach(&mut self, tray: Tray, handle: AppHandle<App>) {
        self.tray = Some((tray, Vec::new()));
        self.handle = Some(handle);
        self.update_tray();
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
        self.error = None;
    }

    pub fn scan(&mut self) {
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

    pub fn launch_terminal(&mut self) {
        let Some(facts) = self.project().cloned() else { return };
        let open = self.open_terminal;
        self.error = None;
        self.background("open terminal", move || open(&facts.project.path).err().map(News::TerminalFailed));
    }

    /// Runs `work` off the UI thread and delivers its news. False when it could not start.
    fn background(&mut self, name: &str, work: impl FnOnce() -> Option<News> + Send + 'static) -> bool {
        let (outbox, waker) = (self.outbox.clone(), self.waker.clone());
        let started = rune::task::spawn(name.to_owned(), move || {
            // Sending fails only when the window is gone.
            if let Some(news) = work()
                && outbox.send(news).is_ok()
                && let Some(wake) = waker
            {
                wake();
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
            changed = true;
            match news {
                News::Focused if !self.scanning => self.scan(),
                News::Focused => {}
                News::TerminalFailed(e) => self.error = Some(format!("Can't open a terminal: {e}")),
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
                        Ok(scan) => self.show(scan),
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
        }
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
