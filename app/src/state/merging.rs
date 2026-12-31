//! Approving and merging the pull request that is shown, both with a click of the user and in their name.

use anyhow::Result;
use sidestack_core::github::merging::{Merging, Wanted};

use super::page::Answer;
use super::pulls::{OpenedPull, Pulled};
use super::{App, News};

/// How far the user is with a click on “Approve” or “Merge”.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Step {
    #[default]
    None,
    /// Whether to merge it.
    Asked,
    Approving,
    Merging,
    /// GitHub has done it, but the page doesn't show that yet.
    Done,
}

impl OpenedPull {
    /// How it can be merged, once that is known.
    pub fn ways(&self) -> Option<&Merging> {
        self.merging.as_ref()?.as_ref().ok()
    }

    /// Whether merging it also approves it.
    pub fn approves(&self) -> bool {
        self.ways().is_some_and(|merging| merging.approves(self.about.decision))
    }
}

impl App {
    pub(super) fn opened(&mut self) -> Option<&mut OpenedPull> {
        self.pulls.as_mut()?.opened.as_mut()
    }

    /// Has the user confirm that it is to be merged, or doesn't ask anymore.
    pub fn ask_to_merge(&mut self, asks: bool) {
        self.error = None;
        if let Some(opened) = self.opened() {
            opened.step = if asks { Step::Asked } else { Step::None };
        }
    }

    pub fn approve_pull(&mut self) {
        self.fulfil(Step::Approving);
    }

    pub fn merge_pull(&mut self) {
        self.fulfil(Step::Merging);
    }

    /// Does it on GitHub, for the commits that the page shows.
    fn fulfil(&mut self, step: Step) {
        let (Some(sidestack), Some(at)) = (self.sidestack.clone(), self.repository()) else { return };
        self.error = None;
        let Some(opened) = self.opened().filter(|opened| opened.is_idle()) else { return };
        let (Some(Ok(pull)), Some(way)) = (&opened.read, opened.ways().map(|merging| merging.way)) else {
            return;
        };
        let merges = step == Step::Merging;
        let approve = !merges || opened.approves();
        let (number, commit) = (opened.about.number, pull.commit.clone());
        let wanted = Wanted { number, commit, approve, merge: merges.then_some(way) };
        opened.step = step;
        let starts = self.background("reach GitHub", move || {
            let result = sidestack.fulfil(&at, &wanted);
            Some(News::Answered(Answer::Pulls(Pulled::Done(step, number, result))))
        });
        if let Some(opened) = self.opened().filter(|_| !starts) {
            opened.step = Step::None;
        }
    }

    /// Reads it again also when it didn't work: it may be approved all the same, or have other commits by now.
    pub(super) fn take_done(&mut self, step: Step, number: u64, result: Result<()>) {
        if let Some(opened) = self.opened().filter(|opened| opened.about.number == number) {
            opened.step = if result.is_ok() { Step::Done } else { Step::None };
        }
        match result {
            Ok(()) if step == Step::Merging => self.clean_up(),
            Ok(()) => {}
            Err(e) => {
                let what = if step == Step::Merging { "merge" } else { "approve" };
                self.error = Some(format!("Can't {what} #{number}: {e:#}"));
            }
        }
        self.read_pulls_again();
    }
}

impl OpenedPull {
    pub fn is_idle(&self) -> bool {
        matches!(self.step, Step::None | Step::Asked)
    }
}
