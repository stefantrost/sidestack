//! The Security tab: what was found, and what the user is done with.

use std::path::PathBuf;

use anyhow::Result;
use sidestack_core::git::Commit;
use sidestack_core::security::secrets::Secrets;

use super::page::Answer;
use super::{App, News, Tab};

#[derive(Default)]
pub struct SecurityPage {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    /// `None` until the project was searched, or why it can't be.
    pub secrets: Option<Result<Secrets, String>>,
    /// Whether those that the user has revoked are shown, too.
    pub shows_revoked: bool,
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
        self.background("look for secrets", move || {
            Some(News::Answered(Answer::Secrets { request, read: sidestack.secrets(&facts) }))
        });
    }

    pub(super) fn take_secrets(&mut self, request: u32, read: Result<Secrets>) {
        if let Some(page) = self.security.as_mut().filter(|page| page.request == request) {
            page.secrets = Some(read.map_err(|e| format!("{e:#}")));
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
}
