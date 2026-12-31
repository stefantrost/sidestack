//! What runs in the background, and what comes of it when it reports back.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use jiff::{Timestamp, ZonedDateTime};
use rune::login_item::{LoginItemError, LoginItemStatus};
use rune::{AppHandle, Waker};
use rune_notify::Permission;
use sidestack_core::hook::CommitCheck;
use sidestack_core::todo::Ticket;
use sidestack_core::{Agent, Facts, Sidestack, agents};

use super::page::Answer;
use super::{App, Review, Tab};
use crate::outside::Outside;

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
    /// Something the page shown asked for.
    Answered(Answer),
    /// Something the user asked for didn't work.
    Failed(String),
    /// Something they asked for has changed a project.
    Changed,
    Setting(Setting),
    /// Time has passed: the reminder may be due.
    Tick,
    /// The window came to the front: projects may have changed meanwhile.
    Focused,
}

/// How something is set outside of Sidestack's own config, after looking or changing it.
pub enum Setting {
    Login(Result<LoginItemStatus, LoginItemError>),
    /// Whether git has commits checked.
    CommitCheck(Result<CommitCheck>),
    Notifications(Permission),
}

pub struct Scan {
    facts: Vec<Arc<Facts>>,
    ideas: Result<Vec<Ticket>>,
    time: Timestamp,
}

/// The way to the window, for what runs in the background.
#[derive(Clone)]
pub struct Outbox {
    pub(super) news: Sender<News>,
    /// `None` until the window is there.
    pub(super) waker: Option<Waker>,
}

impl Outbox {
    /// False when the app is gone.
    pub fn send(&self, news: News) -> bool {
        let sent = self.news.send(news).is_ok();
        if sent {
            self.wake();
        }
        sent
    }

    /// Has the window take in news soon.
    pub(super) fn wake(&self) {
        if let Some(wake) = &self.waker {
            wake();
        }
    }
}

/// Where news from the background arrive, and the way there.
pub(super) struct Mail {
    pub outbox: Outbox,
    inbox: Receiver<News>,
}

impl Default for Mail {
    fn default() -> Mail {
        let (news, inbox) = mpsc::channel();
        Mail { outbox: Outbox { news, waker: None }, inbox }
    }
}

/// What the background is at, and what to do after that.
#[derive(Default)]
pub(super) struct Underway {
    pub scanning: bool,
    /// Whether something changed during the current scan.
    pub scan_again: bool,
    looking: bool,
    /// Whether the next look is for agents that came or went, too.
    search: bool,
    /// Held while what merges have left is being deleted.
    pub cleaning: Arc<Mutex<()>>,
}

impl App {
    /// Keeps an eye on agents and the project shown while the window can be seen. Coming back to it
    /// reads everything anew.
    pub(super) fn watch(&mut self, handle: AppHandle<App>) {
        let watch = move || {
            for look in (1..=LOOKS).cycle() {
                thread::sleep(SEARCH / LOOKS);
                if handle.is_visible() && handle.is_minimized() != Some(true) {
                    handle.update_if(move |s, _| {
                        s.underway.search |= look == LOOKS;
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
    pub(super) fn find_agents(&mut self) {
        self.underway.search = true;
        self.look();
    }

    /// Looks at what the known agents do and whether the project shown changed.
    pub fn look(&mut self) {
        let Some(sidestack) = self.sidestack.clone().filter(|_| !self.underway.looking) else { return };
        let Outside { agents, programs, .. } = self.outside;
        let (known, before) = (self.agents.clone(), self.programs.clone());
        let shown = self.project().cloned();
        let search = std::mem::take(&mut self.underway.search);
        self.underway.looking = self.background("look for changes", move || {
            let programs = programs();
            // What started or ended in tmux may be an agent.
            let search = search || programs != before;
            let agents = if search { agents(&sidestack) } else { Ok(sidestack.look_at(known)) };
            Some(News::Looked { agents, programs, outdated: shown.filter(|facts| facts.is_outdated()) })
        });
    }

    /// True when agents or programs changed.
    fn take_look(
        &mut self,
        agents: Result<Vec<Agent>>,
        programs: Vec<(String, String)>,
        outdated: Option<Arc<Facts>>,
    ) -> bool {
        self.underway.looking = false;
        let mut changed = programs != self.programs;
        self.programs = programs;
        self.fill_split();
        let states =
            |agents: &[Agent]| -> Vec<_> { agents.iter().map(|agent| (agent.pid, agent.state)).collect() };
        let before = states(&self.agents);
        changed |= self.take_agents(agents);
        // Its sessions, and what is left of one, change when an agent stops or goes on.
        let shows_sessions = self.tab == Tab::History || self.details.is_some();
        let turned = shows_sessions && states(&self.agents) != before;
        // It may have been read again meanwhile.
        let still = |old: &Arc<Facts>| self.project().is_some_and(|now| Arc::ptr_eq(now, old));
        if (turned || outdated.as_ref().is_some_and(still)) && !self.underway.scanning {
            self.scan();
        } else if self.underway.search {
            self.look();
        }
        changed
    }

    /// True when there is something new to show.
    fn take_agents(&mut self, agents: Result<Vec<Agent>>) -> bool {
        match agents {
            Ok(mut agents) => {
                agents::settle(&mut agents, self.projects.as_deref().unwrap_or_default());
                let changed = agents != self.agents;
                let was_reviewed = self.review() != Review::None;
                let before = std::mem::replace(&mut self.agents, agents);
                if changed {
                    self.clean_up_after(&before);
                }
                if was_reviewed && self.review() == Review::None {
                    // By now it has written what it found.
                    self.read_pulls_again();
                }
                changed
            }
            Err(e) => {
                self.error = Some(format!("Can't look for running agents: {e:#}"));
                true
            }
        }
    }

    #[cfg(test)]
    pub fn is_looking(&self) -> bool {
        self.underway.looking
    }

    pub fn scan(&mut self) {
        self.find_agents();
        self.tools = (self.outside.tools)();
        if self.welcome {
            self.missing = (self.outside.missing)();
        }
        let Some(sidestack) = self.sidestack.clone() else { return };
        if self.underway.scanning {
            self.underway.scan_again = true;
            return;
        }
        self.underway.scanning =
            self.background("scan projects", move || Some(News::Scanned(scan(&sidestack))));
    }

    /// Reads the projects again, unless that is under way, and what others may have written on GitHub.
    fn come_back(&mut self) {
        self.forget_pulls();
        if !self.underway.scanning {
            self.scan();
        }
        self.clean_up();
    }

    /// Reads all of it again because the user asked for it.
    pub fn refresh(&mut self) {
        self.forget_pulls();
        self.scan();
        self.clean_up();
    }

    fn take_scan(&mut self, result: Result<Scan>) {
        self.underway.scanning = false;
        let again = std::mem::take(&mut self.underway.scan_again);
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

    /// Runs `work` off the UI thread and delivers its news. False when it could not start.
    pub(super) fn background(
        &mut self,
        name: &str,
        work: impl FnOnce() -> Option<News> + Send + 'static,
    ) -> bool {
        let outbox = self.mail.outbox.clone();
        let started = rune::task::spawn(name.to_owned(), move || {
            if let Some(news) = work() {
                outbox.send(news);
            }
        });
        if let Err(e) = &started {
            self.error = Some(format!("Can't {name}: {e}"));
        }
        started.is_ok()
    }

    /// Takes in what the background work found. True when something other than the terminal's rows changed.
    pub fn receive(&mut self) -> bool {
        let mut changed = self.refresh_terminal();
        while let Ok(news) = self.mail.inbox.try_recv() {
            changed |= self.take(news);
        }
        changed
    }

    /// True when it may have changed something worth drawing.
    fn take(&mut self, news: News) -> bool {
        match news {
            // These come all the time, and mostly change nothing.
            News::Tick => {
                self.tick(&ZonedDateTime::now());
                return false;
            }
            News::Looked { agents, programs, outdated } => return self.take_look(agents, programs, outdated),
            News::Focused => self.come_back(),
            News::Scanned(result) => self.take_scan(result),
            News::Session { project, session } => self.take_session(&project, session),
            News::Answered(answer) => self.take_answer(answer),
            News::Written { key, result } => self.take_readme(key, result),
            News::Setting(setting) => self.take_setting(setting),
            News::Failed(why) => {
                self.error = Some(why);
                self.forget_starting();
            }
            News::Changed => self.scan(),
        }
        true
    }

    fn take_setting(&mut self, setting: Setting) {
        match setting {
            Setting::Login(result) => self.take_login(result),
            Setting::CommitCheck(result) => self.take_commit_check(result),
            Setting::Notifications(permission) => self.notifications = Some(permission),
        }
    }

    fn show(&mut self, scan: Scan) {
        let before = self.selected.clone();
        self.now = scan.time;
        agents::settle(&mut self.agents, &scan.facts);
        if self.projects.replace(scan.facts).is_none() {
            // Something may have been merged since the app was last open.
            self.clean_up();
        }
        let there = |key: &mut String| self.projects.iter().flatten().any(|f| f.project.key() == *key);
        if let Some(key) = self.arranging.created.take_if(there) {
            self.arranging.reveal = Some(key.clone());
            self.select(key);
        }
        self.take_ideas(scan.ideas);
        if self.project().is_none() && !self.ideas_shown && !self.welcome {
            self.select_first();
        }
        self.read_details();
        // Another project was read when it was selected.
        if self.selected == before {
            self.read_code();
        }
        self.look_for_harm();
    }
}

fn scan(sidestack: &Sidestack) -> Result<Scan> {
    let facts = sidestack.scan()?.into_iter().map(Arc::new).collect();
    Ok(Scan { facts, ideas: sidestack.ideas(), time: Timestamp::now() })
}
