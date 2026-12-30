//! What the page of a project shows: its tabs, a session, the insights or a commit, and links in documents.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;
use rune::Tx;
use rune_kit::diff::{DiffRowKind, DiffState};
use sidestack_core::git::Commit;
use sidestack_core::insights::Insights;
use sidestack_core::map::Map;
use sidestack_core::review::Review;
use sidestack_core::sessions::Session;
use sidestack_core::{Facts, docs};

use super::commit::{self, Opened, diff_key};
use super::pulls::Pulled;
use super::security::Finding;
use super::{App, MapPage, News, PULL_PAGE, Tab, pull_key};
use crate::terminal;

/// A session shown in detail.
pub struct Details {
    /// One of the session's transcripts, which tells it from others.
    pub source: PathBuf,
    /// Key of the headline that was clicked.
    pub headline: String,
    /// `None` until it was read, or why it can't be.
    pub review: Option<Result<Review, String>>,
    pub shows_messages: bool,
    pub shows_conversation: bool,
    /// Turns to show in full, by time.
    pub whole: HashSet<Timestamp>,
}

#[derive(Default)]
pub struct InsightsPage {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    /// `None` until the code was read, or why it can't be.
    pub read: Option<Result<Insights, String>>,
    /// Lists to show in full, by key.
    pub whole: HashSet<&'static str>,
    pub map: MapPage,
}

/// What was read for the page shown.
pub enum Answer {
    /// What came of a session, by the number of the request.
    Session { request: u32, review: Result<Review> },
    /// What the project's code tells, by the number of the request.
    Code { request: u32, read: Result<Box<Insights>> },
    /// How it is divided, by the number of the request.
    Map { request: u32, read: Result<Box<Map>> },
    /// Something for the Security tab.
    Security(Finding),
    /// Something for the PRs tab.
    Pulls(Pulled),
    /// What a commit changed, by its hash.
    Commit { hash: String, shown: Result<Box<commit::Shown>> },
}

impl App {
    /// Shows a tab. The terminal's takes it out of the split.
    pub fn show_tab(&mut self, tab: Tab) {
        if tab == Tab::Terminal {
            (self.split.open, self.split.preferred) = (false, false);
            self.focus = Some(terminal::KEY.into());
        }
        self.leave_tickets();
        if let Some(key) = self.changes_on(&tab).filter(|_| self.tab == Tab::Terminal) {
            // Back from nvim, which one of its files was opened in.
            self.focus = Some(key);
            self.tab = tab;
            return;
        }
        self.open_tab(tab);
    }

    /// Key of the changes that are open on a tab, in place of it.
    fn changes_on(&self, tab: &Tab) -> Option<String> {
        match tab {
            Tab::History => self.commit.as_ref().map(|opened| diff_key(&opened.commit.hash)),
            Tab::Pulls => Some(pull_key(self.pulls.as_ref()?.opened.as_ref()?.about.number)),
            _ => None,
        }
    }

    /// Stays on the tab that takes the place of the terminal's, also when another one comes before it later.
    pub(super) fn replace_terminal_tab(&mut self) {
        let Some(tab) = self.project().map(|facts| self.shown_tab(facts)) else { return };
        // Coming from the terminal is how `show_tab` knows that open changes are to be shown again.
        if ![Tab::History, Tab::Pulls].iter().any(|tab| self.changes_on(tab).is_some()) {
            self.tab = tab;
        }
        // What ran there may have changed the code.
        self.read_code();
    }

    /// Opens a tab as it is at first.
    pub(super) fn open_tab(&mut self, tab: Tab) {
        (self.tab, self.details) = (tab, None);
        self.close_commit();
        self.forget_pulls();
        self.read_code();
    }

    /// Reads what the tab shown is about, if that is the code, where secrets are, or something on GitHub.
    pub(super) fn read_code(&mut self) {
        let Some(tab) = self.project().map(|facts| self.shown_tab(facts)) else { return };
        match tab {
            Tab::Insights => self.read_insights(),
            Tab::Map => self.read_map(),
            Tab::Security => self.read_security(),
            Tab::Pulls => self.read_pulls(),
            _ => {}
        }
    }

    pub fn toggle_whole_plan(&mut self, path: &str) {
        if !self.whole_plans.remove(path) {
            self.whole_plans.insert(path.to_owned());
        }
    }

    /// Shows what happened in a session. `headline` is the key of what was clicked.
    pub fn show_details(&mut self, source: PathBuf, headline: String) {
        self.details = Some(Details {
            source,
            headline,
            review: None,
            shows_messages: false,
            shows_conversation: false,
            whole: HashSet::new(),
        });
        self.read_details();
    }

    /// The session shown in detail.
    pub fn detailed(&self) -> Option<&Session> {
        let source = &self.details.as_ref()?.source;
        self.project()?.sessions.iter().find(|session| session.sources.contains(source))
    }

    /// Reads what came of the session shown. Until that is done, the page stays as it is.
    pub(super) fn read_details(&mut self) {
        let (Some(sidestack), Some(session)) = (self.sidestack.clone(), self.detailed().cloned()) else {
            return;
        };
        let Some(facts) = self.project().cloned() else { return };
        self.requests += 1;
        let request = self.requests;
        self.background("read the session", move || {
            Some(News::Answered(Answer::Session { request, review: sidestack.review(&facts, &session) }))
        });
    }

    pub(super) fn take_answer(&mut self, answer: Answer) {
        match answer {
            Answer::Session { request, review } => self.take_review(request, review),
            Answer::Code { request, read } => self.take_insights(request, read),
            Answer::Map { request, read } => self.take_map(request, read),
            Answer::Security(finding) => self.take_finding(finding),
            Answer::Pulls(pulled) => self.take_pulled(pulled),
            Answer::Commit { hash, shown } => self.take_commit(&hash, shown),
        }
    }

    fn take_review(&mut self, request: u32, review: Result<Review>) {
        if let Some(details) = self.details.as_mut().filter(|_| request == self.requests) {
            details.review = Some(review.map_err(|e| format!("{e:#}")));
        }
    }

    /// Reads what the code of the project shown tells. Until that is done, the page stays as it is.
    fn read_insights(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        let page = self.insights.get_or_insert_default();
        page.request = request;
        // Earlier versions stay as they are, and reading them takes the longest.
        let known = page.read.as_ref().and_then(|read| Some(read.as_ref().ok()?.earlier.clone()));
        self.background("read the code", move || {
            let read = sidestack.insights(&facts, known.as_ref()).map(Box::new);
            Some(News::Answered(Answer::Code { request, read }))
        });
    }

    fn take_insights(&mut self, request: u32, read: Result<Box<Insights>>) {
        if let Some(page) = self.insights.as_mut().filter(|page| page.request == request) {
            page.read = Some(read.map(|read| *read).map_err(|e| format!("{e:#}")));
        }
    }

    /// Shows what a commit changed. `from` is the key of what was clicked.
    pub fn show_commit(&mut self, commit: Commit, from: String) {
        let Some(facts) = self.project() else { return };
        let (dir, hash) = (facts.project.path.clone(), commit.hash.clone());
        self.error = None;
        self.close_commit();
        self.commit = Some(Opened { commit, from, about: None });
        self.background("read the commit", move || {
            Some(News::Answered(Answer::Commit { shown: commit::read(&dir, &hash), hash }))
        });
    }

    fn take_commit(&mut self, hash: &str, shown: Result<Box<commit::Shown>>) {
        let terminal_is_shown = self.terminal_is_shown();
        let Some(opened) = self.commit.as_mut().filter(|opened| opened.commit.hash == hash) else { return };
        let shown = shown.map(|shown| {
            self.diff = shown.diff.into_state();
            // For its keys. The terminal gets them all while it is shown.
            if !terminal_is_shown {
                self.focus = Some(diff_key(hash));
            }
            shown.about
        });
        opened.about = Some(shown.map_err(|e| format!("{e:#}")));
    }

    /// Closes the commit or pull request that is shown.
    pub fn close_commit(&mut self) {
        self.commit = None;
        if let Some(page) = &mut self.pulls {
            page.opened = None;
        }
        (self.diff, self.chosen_file) = (DiffState::default(), None);
    }

    /// Scrolls the changes to a file. `changes` is their key.
    pub fn choose_file(&mut self, file: usize, changes: &str, tx: &mut Tx) {
        self.chosen_file = Some(file);
        self.diff.set_collapsed(file, false);
        self.diff.scroll_to_file(file, tx);
        // Does nothing for a commit.
        tx.scroll_to_bottom(PULL_PAGE);
        // They have keys of their own.
        tx.focus(changes, false);
    }

    /// The file to mark in the list: the one that was chosen while it can be seen, or else the one at the top. The last
    /// ones can't get to the top.
    pub fn marked_file(&self) -> usize {
        let is_seen = |file: &usize| {
            let rows = self.diff.visible_rows().filter_map(|row| self.diff.row_meta(row));
            rows.into_iter().any(|row| row.file == *file && row.kind == DiffRowKind::FileHeader)
        };
        self.chosen_file.filter(is_seen).unwrap_or(self.diff.visible_file())
    }

    /// Has the list of files follow when the changes are scrolled to another one. `key` is that of a file there.
    pub fn follow_changes(&mut self, key: fn(usize) -> String) {
        self.arranging.reveal = Some(key(self.marked_file()));
    }

    /// Whether a commit is on screen, in place of the project's page.
    pub fn shows_commit(&self) -> bool {
        let is_history = |facts: &Arc<Facts>| self.shown_tab(facts) == Tab::History;
        self.commit.is_some() && self.project().is_some_and(is_history)
    }

    /// Opens a link in `doc`, a document by its path in the project: a page in the browser, the README in its tab,
    /// and other files in nvim.
    pub fn follow(&mut self, doc: &str, link: &str) {
        if is_address(link) {
            return self.browse_to(link.to_owned());
        }
        let Some(facts) = self.project() else { return };
        match docs::linked(&facts.project.path, doc, link) {
            Ok(path) if facts.readme().is_some_and(|doc| doc.path == path) => {
                self.error = None;
                self.show_tab(Tab::Readme);
            }
            Ok(path) => self.edit_file(&path),
            Err(e) => self.error = Some(format!("Can't open {link}: {e:#}")),
        }
    }

    pub fn browse(&mut self) {
        if let Some(page) = self.project().and_then(|f| f.git.as_ref()?.page.clone()) {
            self.browse_to(page);
        }
    }

    pub fn browse_to(&mut self, address: String) {
        let browse = self.outside.browse;
        self.error = None;
        self.background("open this", move || {
            browse(&address).err().map(|e| News::Failed(format!("Can't open {address}: {e:#}")))
        });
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

    pub(super) fn take_readme(&mut self, key: String, result: Result<()>) {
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

    fn read_docs(&mut self, key: &str) {
        let mut projects = self.projects.iter_mut().flatten();
        let Some(facts) = projects.find(|f| f.project.key() == key) else { return };
        if let Err(e) = Arc::make_mut(facts).read_docs() {
            self.error = Some(format!("Can't read the documents: {e:#}"));
        }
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
