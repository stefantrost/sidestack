//! The Security tab: what was found, and what the user is done with.

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;
use jiff::Timestamp;
use rune::TextEdit;
use serde_json::json;
use sidestack_core::git::Commit;
use sidestack_core::security::packages::{Ecosystem, Use};
use sidestack_core::security::requests::Requests;
use sidestack_core::security::secrets::Secrets;
use sidestack_core::security::updates::Updates;

use super::page::Answer;
use super::{App, News, Tab};

#[derive(Default)]
pub struct SecurityPage {
    /// Number of the request whose answers are awaited or shown.
    request: u32,
    /// `None` until the project was searched, or why it can't be.
    pub secrets: Option<Result<Secrets, String>>,
    /// Whether those that the user has revoked are shown, too.
    pub shows_revoked: bool,
    /// The same for its packages.
    pub updates: Option<Result<Updates, String>>,
    /// Why the lists of known holes can't be downloaded.
    pub problem: Option<String>,
    /// The requests of the project, by what runs before them.
    pub requests: Option<Result<Requests, String>>,
    /// Lines whose list was opened, or closed if it is open at first. By their keys.
    pub open: HashSet<String>,
    pub shows_all_updates: bool,
    /// The name of a package to look for in all projects.
    pub search: TextEdit,
    /// Whether that field has the focus.
    pub is_typing: bool,
    /// The name that was looked for, and what has it.
    pub uses: Option<(String, Result<Vec<Use>, String>)>,
}

/// Something that the tab shows.
pub enum Finding {
    /// By the number of the request, like the next one.
    Secrets(u32, Result<Secrets>),
    Updates(u32, Result<Updates>),
    Requests(u32, Result<Requests>),
    /// Whether the lists of known holes were downloaded.
    Lists(Result<()>),
    /// The projects that are built from a package, by its name.
    Uses(String, Result<Vec<Use>>),
}

/// Where the way back from a session or commit leads. It isn't in the list that comes after.
const FROM: &str = "security";

impl App {
    /// Searches the project shown. Until that is done, the page stays as it is.
    pub(super) fn read_security(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.security.get_or_insert_default().request = request;
        let (other, code) = (sidestack.clone(), facts.clone());
        self.find("look for secrets", move || Finding::Secrets(request, sidestack.secrets(&facts)));
        self.find("read the requests", move || Finding::Requests(request, other.requests(&code)));
        self.read_updates();
    }

    fn read_updates(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let Some(request) = self.security.as_ref().map(|page| page.request) else { return };
        self.find("read the lockfiles", move || Finding::Updates(request, sidestack.updates(&facts)));
    }

    fn find(&mut self, name: &str, look: impl FnOnce() -> Finding + Send + 'static) -> bool {
        self.background(name, move || Some(News::Answered(Answer::Security(look()))))
    }

    pub(super) fn take_finding(&mut self, finding: Finding) {
        let page = self.security.as_mut();
        let of = |request: u32| move |page: &&mut SecurityPage| page.request == request;
        match finding {
            Finding::Secrets(request, read) => {
                if let Some(page) = page.filter(of(request)) {
                    page.secrets = Some(read.map_err(|e| format!("{e:#}")));
                }
            }
            Finding::Updates(request, read) => {
                if let Some(page) = page.filter(of(request)) {
                    page.updates = Some(read.map_err(|e| format!("{e:#}")));
                    self.keep_lists_fresh();
                }
            }
            Finding::Requests(request, read) => {
                if let Some(page) = page.filter(of(request)) {
                    page.requests = Some(read.map_err(|e| format!("{e:#}")));
                }
            }
            Finding::Lists(result) => self.take_lists(result),
            Finding::Uses(package, found) => {
                if let Some(page) = page {
                    page.uses = Some((package, found.map_err(|e| format!("{e:#}"))));
                }
            }
        }
    }

    /// Downloads the lists that the project shown needs, when they are missing or old and the user has allowed it.
    fn keep_lists_fresh(&mut self) {
        let is_allowed = self.config().is_some_and(|config| config.known_holes) && !self.is_downloading;
        let page = self.security.as_ref().filter(|page| is_allowed && page.problem.is_none());
        let read = page.and_then(|page| page.updates.as_ref()?.as_ref().ok());
        let Some(read) = read.filter(|read| read.is_outdated(Timestamp::now())) else { return };
        self.download_lists(read.ecosystems.clone());
    }

    fn download_lists(&mut self, ecosystems: Vec<Ecosystem>) {
        let Some(sidestack) = self.sidestack.clone() else { return };
        let work = move || Finding::Lists(sidestack.refresh_lists(&ecosystems));
        self.is_downloading = self.find("download the lists of known holes", work);
    }

    fn take_lists(&mut self, result: Result<()>) {
        self.is_downloading = false;
        match (result, &mut self.security) {
            // The project shown can be another one by now, and need others.
            (Ok(()), Some(_)) => self.read_updates(),
            (Err(e), Some(page)) => page.problem = Some(format!("{e:#}")),
            _ => {}
        }
    }

    /// Has the lists of known holes downloaded, now and from then on each day.
    pub fn allow_lists(&mut self) {
        if let Some(page) = &mut self.security {
            page.problem = None;
        }
        if self.config().is_some_and(|config| !config.known_holes) {
            self.change_settings(json!({"known_holes": true}));
        }
        self.keep_lists_fresh();
    }

    /// Looks for the package that was typed in all projects.
    pub fn look_for_package(&mut self) {
        let Some(sidestack) = self.sidestack.clone() else { return };
        let Some(page) = &mut self.security else { return };
        let package = page.search.text.trim().to_owned();
        page.uses = None;
        if !package.is_empty() {
            self.find("look for the package", move || {
                let found = sidestack.uses(&package);
                Finding::Uses(package, found)
            });
        }
    }

    /// Takes a secret off the list because the user has revoked it, or puts it back.
    pub fn revoke(&mut self, mark: &str, is_revoked: bool) {
        let Some(sidestack) = &self.sidestack else { return };
        if let Err(e) = sidestack.revoke(mark, is_revoked) {
            self.error = Some(format!("Can't note this: {e:#}"));
            return;
        }
        // At once, and in its place among the others as soon as that is known.
        if let Some(Ok(read)) = self.security.as_mut().and_then(|page| page.secrets.as_mut()) {
            let Secrets { leaks, revoked, .. } = read;
            let (from, to) = if is_revoked { (leaks, revoked) } else { (revoked, leaks) };
            to.extend(from.extract_if(.., |leak| leak.mark == mark));
        }
        self.read_security();
    }

    /// Shows a session that a secret is in.
    pub fn open_session(&mut self, source: PathBuf) {
        self.show_tab(Tab::History);
        self.show_details(source, FROM.into());
    }

    /// Shows a commit that brought a secret.
    pub fn open_commit(&mut self, commit: Commit) {
        self.show_tab(Tab::History);
        self.show_commit(commit, FROM.into());
    }

    /// Lists what is below a line, such as the holes that an update closes, or hides it again.
    pub fn toggle_list(&mut self, key: &str) {
        if let Some(page) = &mut self.security
            && !page.open.remove(key)
        {
            page.open.insert(key.to_owned());
        }
    }
}
