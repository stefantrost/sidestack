//! The PRs tab: the connection to GitHub, the open pull requests, and the one that is shown.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};
use rune::{Key, KeyEvent, Tx, WheelEvent, WheelForward};
use rune_kit::diff::{DiffMode, PreparedDiff, parse};
use sidestack_core::effect::{Commits, Effect};
use sidestack_core::github::merging::Merging;
use sidestack_core::github::pulls::{Found, Pull, Summary, Thread};
use sidestack_core::github::{Connection, Repository, Visit};
use sidestack_core::{Facts, Sidestack, Status};

use super::commit::diff_key;
use super::effect::Comparison;
use super::merging::Step;
use super::page::Answer;
use super::writing::Whose;
use super::{App, News, Tab};

/// How long it is fine not to ask GitHub again, when only something on this computer has changed.
const FRESH: SignedDuration = SignedDuration::from_mins(5);

/// How Sidestack stands with GitHub.
#[derive(Default)]
pub struct GitHub {
    /// `None` until the user has connected it.
    pub connection: Option<Connection>,
    /// Whether an app that is created now gets the right to push.
    pub lets_push: bool,
    /// Set while the user is busy with that in the browser. False tells the one who waits for them to stop.
    waiting: Option<Arc<AtomicBool>>,
    /// Why it can't be connected.
    pub problem: Option<String>,
}

impl GitHub {
    pub fn load(sidestack: Option<&Sidestack>) -> GitHub {
        match sidestack.map(Sidestack::connection) {
            Some(Err(e)) => GitHub { problem: Some(format!("{e:#}")), ..GitHub::default() },
            Some(Ok(connection)) => GitHub { connection, ..GitHub::default() },
            None => GitHub::default(),
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub(super) fn is_signed_in(&self) -> bool {
        self.connection.as_ref().is_some_and(|connection| connection.user.is_some())
    }
}

#[derive(Default)]
pub struct PullsPage {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    /// When GitHub was asked. `None` when it should be asked again.
    asked: Option<Timestamp>,
    /// `None` until it answered, or why it can't be asked.
    pub list: Option<Result<Found, String>>,
    /// The one shown in place of the page.
    pub opened: Option<OpenedPull>,
}

/// What is shown of a pull request, below its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PullPart {
    #[default]
    Changes,
    /// All that was said.
    Talk,
    /// What it does to the insights.
    Insights,
}

pub struct OpenedPull {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    pub about: Summary,
    /// Key of what was clicked.
    pub from: String,
    /// `None` until it was read, or why it can't be. What it changes is in [`App::diff`].
    pub read: Option<Result<Pull, String>>,
    /// The same for how it can be merged.
    pub merging: Option<Result<Merging, String>>,
    pub step: Step,
    pub part: PullPart,
    pub comparison: Comparison,
    /// Resolved threads to show in full, by id.
    pub whole: HashSet<String>,
    /// Threads that are being resolved or opened again.
    pub resolving: HashSet<String>,
    /// How far the page can be scrolled until the bar with the switch is at its top, as of the last frame.
    pub left: Rc<Cell<f32>>,
}

impl OpenedPull {
    /// Lets go of what GitHub has done, as it was read again since.
    fn settle(&mut self) {
        self.resolving.clear();
        if self.step == Step::Done {
            self.step = Step::None;
        }
    }

    fn show(&mut self, pull: Pull, merging: Result<Merging, String>) {
        let is_same = matches!(&self.read, Some(Ok(before)) if before.commit == pull.commit);
        // The user was asked about other commits.
        if self.step == Step::Asked && !is_same {
            self.step = Step::None;
        }
        self.about = pull.about.clone();
        (self.read, self.merging) = (Some(Ok(pull)), Some(merging));
    }
}

/// A pull request as it was read.
pub struct ReadPull {
    pull: Pull,
    diff: PreparedDiff,
    merging: Result<Merging, String>,
}

/// Something about GitHub that was asked in the background.
pub enum Pulled {
    /// By the number of the request.
    List(u32, Result<Found>),
    /// The same.
    One(u32, Result<Box<ReadPull>>),
    /// A comment was sent, by the number of its draft.
    Written(u32, Result<()>),
    /// A thread was resolved or opened again, by its id.
    Resolved(String, Result<()>),
    /// What one does to the insights.
    Compared(Commits, Result<Box<Effect>>),
    /// One was approved or merged, by its number.
    Done(Step, u64, Result<()>),
    /// The agent for a review was started.
    Started(Whose, Result<()>),
    /// The user has signed in.
    Connected(Result<()>),
}

/// Key of what scrolls the page of a pull request.
pub const PULL_PAGE: &str = "pull-page";

/// Key of the pull request shown. Another one for each, so that its changes start at the top.
pub fn pull_key(number: u64) -> String {
    diff_key(&format!("pull-{number}"))
}

/// Whether a project has its pull requests on GitHub.
pub fn has_pulls(facts: &Facts) -> bool {
    facts.status != Status::Gone && Repository::of(facts).is_some()
}

impl App {
    /// The repository of the project shown.
    pub(super) fn repository(&self) -> Option<Repository> {
        Repository::of(self.project()?)
    }

    /// Has the user create an app on GitHub, or sign in again when there is one.
    pub fn connect_github(&mut self) {
        let (Some(sidestack), Some(at)) = (self.sidestack.clone(), self.repository()) else { return };
        self.stop_connecting();
        self.github.problem = None;
        let waiting = Arc::new(AtomicBool::new(true));
        let (browse, is_awaited) = (self.outside.browse, waiting.clone());
        let can_push = self.github.lets_push;
        let connects = self.background("connect GitHub", move || {
            let is_awaited = || is_awaited.load(Ordering::Relaxed);
            let visit = Visit { owner: &at.owner, can_push, browse: &browse, is_awaited: &is_awaited };
            let result = sidestack.connect(&visit);
            is_awaited().then_some(News::Answered(Answer::Pulls(Pulled::Connected(result))))
        });
        self.github.waiting = connects.then_some(waiting);
    }

    /// Doesn't wait for the user anymore.
    pub fn stop_connecting(&mut self) {
        if let Some(waiting) = self.github.waiting.take() {
            waiting.store(false, Ordering::Relaxed);
        }
    }

    pub fn disconnect_github(&mut self) {
        self.stop_connecting();
        let Some(sidestack) = &self.sidestack else { return };
        let result = sidestack.disconnect();
        self.pulls = None;
        self.close_commit();
        self.look_at_github();
        if let Err(e) = result {
            self.github.problem = Some(format!("{e:#}"));
        }
    }

    /// Finds out whether GitHub still accepts the login.
    fn look_at_github(&mut self) {
        let (waiting, lets_push) = (self.github.waiting.take(), self.github.lets_push);
        self.github = GitHub { waiting, lets_push, ..GitHub::load(self.sidestack.as_deref()) };
    }

    /// Asks GitHub for the pull requests of the project shown, unless it was asked lately. Until it answers, the page stays
    /// as it is.
    pub(super) fn read_pulls(&mut self) {
        let (Some(sidestack), Some(at)) = (self.sidestack.clone(), self.repository()) else { return };
        if !self.github.is_signed_in() {
            return;
        }
        let page = self.pulls.get_or_insert_default();
        let now = Timestamp::now();
        if page.asked.is_some_and(|asked| now.duration_since(asked) < FRESH) {
            return;
        }
        self.requests += 1;
        let request = self.requests;
        (page.request, page.asked) = (request, Some(now));
        self.background("read the pull requests", move || {
            Some(News::Answered(Answer::Pulls(Pulled::List(request, sidestack.pulls(&at)))))
        });
        self.read_pull();
    }

    /// Reads them at once, after something was changed there.
    pub(super) fn read_pulls_again(&mut self) {
        self.forget_pulls();
        self.read_pulls();
    }

    /// Has GitHub asked again the next time.
    pub(super) fn forget_pulls(&mut self) {
        if let Some(page) = &mut self.pulls {
            page.asked = None;
        }
    }

    /// Shows what a pull request changes. `from` is the key of what was clicked.
    pub fn show_pull(&mut self, about: Summary, from: String) {
        self.close_commit();
        let Some(page) = &mut self.pulls else { return };
        page.opened = Some(OpenedPull {
            request: 0,
            about,
            from,
            read: None,
            merging: None,
            step: Step::None,
            part: PullPart::default(),
            comparison: Comparison::default(),
            whole: HashSet::new(),
            resolving: HashSet::new(),
            left: Rc::default(),
        });
        self.error = None;
        self.read_pull();
    }

    /// The pull request that is on screen, in place of the project's page.
    pub fn shown_pull(&self) -> Option<&OpenedPull> {
        let is_shown = self.project().is_some_and(|facts| self.shown_tab(facts) == Tab::Pulls);
        self.pulls.as_ref().filter(|_| is_shown && self.github.is_signed_in())?.opened.as_ref()
    }

    /// How many threads on lines of this file aren't resolved, when a pull request is shown.
    pub fn open_threads_in(&self, path: &str) -> usize {
        let pull = self.shown_pull().and_then(|opened| opened.read.as_ref()?.as_ref().ok());
        let threads = pull.into_iter().flat_map(|pull| &pull.threads);
        let is_there = |thread: &&Thread| !thread.is_resolved && thread.line.is_some() && thread.path == path;
        threads.filter(is_there).count()
    }

    fn read_pull(&mut self) {
        let (Some(sidestack), Some(at)) = (self.sidestack.clone(), self.repository()) else { return };
        let Some(opened) = self.pulls.as_mut().and_then(|page| page.opened.as_mut()) else { return };
        self.requests += 1;
        let (request, number) = (self.requests, opened.about.number);
        opened.request = request;
        self.background("read the pull request", move || {
            let (pull, merging) = thread::scope(|scope| {
                let merging = scope.spawn(|| sidestack.merging(&at, number));
                (sidestack.pull(&at, number), merging.join().unwrap())
            });
            let read = pull.map(|pull| {
                let files = pull.patch.as_deref().map(parse).unwrap_or_default();
                let diff = PreparedDiff::with_options(files, DiffMode::Unified, true, None);
                Box::new(ReadPull { pull, diff, merging: merging.map_err(|e| format!("{e:#}")) })
            });
            Some(News::Answered(Answer::Pulls(Pulled::One(request, read))))
        });
    }

    pub(super) fn take_pulled(&mut self, pulled: Pulled) {
        match pulled {
            Pulled::Connected(result) => {
                self.github.waiting = None;
                self.look_at_github();
                self.github.problem = result.err().map(|e| format!("{e:#}"));
                self.forget_pulls();
                self.read_code();
            }
            Pulled::List(request, found) => {
                if found.is_err() {
                    self.look_at_github();
                }
                if let Some(page) = self.pulls.as_mut().filter(|page| page.request == request) {
                    page.list = Some(found.map_err(|e| format!("{e:#}")));
                }
            }
            Pulled::One(request, read) => self.take_pull(request, read),
            Pulled::Written(id, result) => self.take_written(id, result),
            Pulled::Resolved(thread, result) => self.take_resolved(&thread, result),
            Pulled::Compared(commits, read) => self.take_effect(&commits, read),
            Pulled::Done(step, number, result) => self.take_done(step, number, result),
            Pulled::Started(whose, result) => self.take_started(&whose, result),
        }
    }

    fn take_pull(&mut self, request: u32, read: Result<Box<ReadPull>>) {
        if read.is_err() {
            self.look_at_github();
        }
        let has_keys = self.terminal_is_shown();
        let opened = self.pulls.as_mut().and_then(|page| page.opened.as_mut());
        let Some(opened) = opened.filter(|opened| opened.request == request) else { return };
        opened.settle();
        let ReadPull { pull, diff, merging } = match read {
            Ok(read) => *read,
            Err(e) => {
                // What is there still tells more than nothing.
                if !matches!(opened.read, Some(Ok(_))) {
                    opened.read = Some(Err(format!("{e:#}")));
                }
                return self.drop_sent();
            }
        };
        let before = opened.read.as_ref().and_then(|read| Some(read.as_ref().ok()?.patch.as_ref()));
        // The same changes stay where they are scrolled to.
        if before != Some(pull.patch.as_ref()) {
            (self.diff, self.chosen_file) = (diff.into_state(), None);
        }
        // For its keys, as with a commit.
        if before.is_none() && !has_keys {
            self.focus = Some(pull_key(opened.about.number));
        }
        opened.show(pull, merging);
        // Also puts the threads below their lines.
        self.drop_sent();
        self.read_effect();
    }

    /// Has the wheel scroll the page of a pull request until its bar is at the top, and then what is `inside`, by its key.
    /// On the way back, that comes first, which is how Rune does it.
    pub fn scroll_pull(&self, wheel: WheelEvent, inside: &str, tx: &mut Tx) {
        // Such as long lines of code in a comment.
        if wheel.dx.abs() > wheel.dy.abs() {
            return;
        }
        let left = self.shown_pull().map_or(0.0, |opened| opened.left.get());
        let key = if wheel.dy <= 0.0 && left > 0.5 { PULL_PAGE } else { inside };
        // It may be the other one's turn before the fingers are lifted.
        tx.forward_wheel_with(key, WheelForward::new().keep_handler(true));
    }

    /// Gives the changes the whole page when a key moves through them.
    pub fn make_room(&self, event: &KeyEvent, tx: &mut Tx) {
        let moves = match &event.key {
            Key::Text(text) => ["j", "k", "[", "]"].contains(&&**text),
            key => matches!(key, Key::Down | Key::PageDown | Key::End),
        };
        if moves && !self.is_writing() {
            tx.scroll_to_bottom(PULL_PAGE);
        }
    }

    /// Goes from one part of the pull request to another.
    pub fn show_part(&mut self, part: PullPart, tx: &mut Tx) {
        if self.shown_pull().is_some_and(|opened| opened.left.get() <= 0.5) {
            // What is above the bar has another height then.
            tx.scroll_to_bottom_instant(PULL_PAGE);
        }
        if let Some(opened) = self.opened() {
            opened.part = part;
        }
        if part == PullPart::Insights {
            // It knows which lists are open.
            self.insights.get_or_insert_default();
            self.read_effect();
        }
    }

    /// Shows a resolved thread, or hides it again.
    pub fn toggle_thread(&mut self, id: &str) {
        let opened = self.pulls.as_mut().and_then(|page| page.opened.as_mut());
        if let Some(opened) = opened
            && !opened.whole.remove(id)
        {
            opened.whole.insert(id.to_owned());
        }
    }
}
