//! The Security tab: what was found, and what the user is done with.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};
use rune::TextEdit;
use serde_json::json;
use sidestack_core::describe::Sign;
use sidestack_core::describe::security::urgent;
use sidestack_core::git::Commit;
use sidestack_core::security::packages::{Ecosystem, Packages, Use};
use sidestack_core::security::requests::Requests;
use sidestack_core::security::rights::Right;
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
    /// What may do a lot without asking.
    pub rights: Vec<Right>,
    /// Lines whose list was opened, or closed if it is open at first. By their keys.
    pub open: HashSet<String>,
    pub shows_all_updates: bool,
    /// All that the project is built from.
    pub packages: Option<Result<Packages, String>>,
    pub shows_all_packages: bool,
    /// Where the list of them was saved, or why it can't be.
    pub saved: Option<Result<String, String>>,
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
    Rights(u32, Result<Vec<Right>>),
    Packages(u32, Result<Packages>),
    /// Where the SBOM was saved.
    Saved(Result<String>),
    /// Whether the lists of known holes were downloaded.
    Lists(Result<()>),
    /// The projects that are built from a package, by its name.
    Uses(String, Result<Vec<Use>>),
}

/// Where the way back from a session or commit leads. It isn't in the list that comes after.
const FROM: &str = "security";
/// How long it is fine not to look again for what can't wait.
const FRESH: SignedDuration = SignedDuration::from_hours(1);

/// With the reason in words when it failed.
fn shown<T>(read: Result<T>) -> Result<T, String> {
    read.map_err(|e| format!("{e:#}"))
}

impl App {
    /// Searches the project shown. Until that is done, the page stays as it is.
    pub(super) fn read_security(&mut self) {
        self.read_harm();
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let request = self.requests;
        let with = || (sidestack.clone(), facts.clone());
        let (core, facts_here) = with();
        self.find("read the requests", move || Finding::Requests(request, core.requests(&facts_here)));
        let (core, facts_here) = with();
        self.find("read the workflows", move || Finding::Rights(request, core.rights(&facts_here)));
        self.find("read the packages", move || Finding::Packages(request, sidestack.packages(&facts)));
    }

    /// The part of it that can't wait at times.
    fn read_harm(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.security.get_or_insert_default().request = request;
        self.alarms.entry(facts.project.key()).or_default().0 = Timestamp::now();
        self.find("look for secrets", move || Finding::Secrets(request, sidestack.secrets(&facts)));
        self.read_updates();
    }

    /// Looks for something that can't wait in the project shown, unless that was done lately.
    pub(super) fn look_for_harm(&mut self) {
        let Some(facts) = self.project().filter(|_| self.tab != Tab::Security) else { return };
        let known = self.alarms.get(&facts.project.key());
        if known.is_none_or(|(time, _)| Timestamp::now().duration_since(*time) > FRESH) {
            self.read_harm();
        }
    }

    /// What can't wait in the project shown.
    pub fn alarm(&self) -> Option<&Sign> {
        self.alarms.get(self.selected.as_ref()?)?.1.as_ref()
    }

    /// Notes what can't wait, once that is known.
    fn note_alarm(&mut self) {
        let Some(page) = &self.security else { return };
        let (Some(Ok(secrets)), Some(updates), Some(key)) = (&page.secrets, &page.updates, &self.selected)
        else {
            return;
        };
        if let Some((_, alarm)) = self.alarms.get_mut(key) {
            *alarm = urgent(secrets, updates.as_ref().ok());
        }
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
        let request = match &finding {
            Finding::Secrets(request, _)
            | Finding::Updates(request, _)
            | Finding::Requests(request, _)
            | Finding::Rights(request, _)
            | Finding::Packages(request, _) => Some(*request),
            Finding::Lists(_) | Finding::Uses(..) | Finding::Saved(_) => None,
        };
        let is_awaited = |page: &&mut SecurityPage| request.is_none_or(|request| page.request == request);
        let page = self.security.as_mut().filter(is_awaited);
        match (finding, page) {
            (Finding::Lists(result), _) => self.take_lists(result),
            (_, None) => {}
            (Finding::Secrets(_, read), Some(page)) => page.secrets = Some(shown(read)),
            (Finding::Updates(_, read), Some(page)) => {
                page.updates = Some(shown(read));
                self.keep_lists_fresh();
            }
            (Finding::Requests(_, read), Some(page)) => page.requests = Some(shown(read)),
            // The other parts say it when the project can't be read.
            (Finding::Rights(_, read), Some(page)) => page.rights = read.unwrap_or_default(),
            (Finding::Packages(_, read), Some(page)) => page.packages = Some(shown(read)),
            (Finding::Saved(result), Some(page)) => page.saved = Some(shown(result)),
            (Finding::Uses(package, found), Some(page)) => page.uses = Some((package, shown(found))),
        }
        self.note_alarm();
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

    /// Has licenses read where Cargo and Go keep the packages that they download. The project is read again for that.
    pub fn allow_package_folders(&mut self) {
        self.change_settings(json!({"package_folders": true}));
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

    /// Writes the list of all packages to a file that the user has chosen.
    pub fn save_sbom(&mut self, file: PathBuf) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        if let Some(page) = &mut self.security {
            page.saved = None;
        }
        self.find("save the SBOM", move || {
            let write = || {
                fs::write(&file, sidestack.sbom(&facts)?)?;
                Ok(sidestack.shorten(&file))
            };
            Finding::Saved(write())
        });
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
