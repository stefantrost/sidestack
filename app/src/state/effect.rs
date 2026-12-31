//! What the pull request that is shown does to the insights. That is only read when the user wants to see it, as its commits
//! may have to come from GitHub first.

use std::ops::RangeInclusive;

use anyhow::Result;
use rune::Tx;
use rune_kit::diff::{FileDiff, LineKind, LineRef, Side};
use sidestack_core::effect::{Commits, Effect};
use sidestack_core::github::pulls::Pull;

use super::page::Answer;
use super::pulls::{PullPart, Pulled};
use super::{App, News, pull_key};

#[derive(Default)]
pub struct Comparison {
    /// What was compared last, or is being compared.
    of: Option<Commits>,
    /// `None` until that is done, or why it can't be.
    pub read: Option<Result<Effect, String>>,
}

impl Comparison {
    /// Whether there is nothing to do for these commits.
    fn has(&self, commits: &Commits) -> bool {
        self.of.as_ref() == Some(commits) && !matches!(self.read, Some(Err(_)))
    }
}

fn commits(pull: &Pull) -> Commits {
    Commits {
        number: pull.about.number,
        branch: pull.about.base.clone(),
        base: pull.base_commit.clone(),
        last: pull.commit.clone(),
    }
}

impl App {
    /// Compares the code before and after the pull request that is open, if that is the part that is shown. Until it is
    /// done, the page stays as it is.
    pub(super) fn read_effect(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let Some(opened) = self.opened().filter(|opened| opened.part == PullPart::Insights) else { return };
        let Some(Ok(pull)) = &opened.read else { return };
        let commits = commits(pull);
        if opened.comparison.has(&commits) {
            return;
        }
        opened.comparison.of = Some(commits.clone());
        self.background("compare the code", move || {
            let read = sidestack.effect(&facts, &commits).map(Box::new);
            Some(News::Answered(Answer::Pulls(Pulled::Compared(commits, read))))
        });
    }

    pub(super) fn take_effect(&mut self, commits: &Commits, read: Result<Box<Effect>>) {
        let comparison = self.opened().map(|opened| &mut opened.comparison);
        if let Some(comparison) = comparison.filter(|comparison| comparison.of.as_ref() == Some(commits)) {
            comparison.read = Some(read.map(|read| *read).map_err(|e| format!("{e:#}")));
        }
    }

    /// Shows the first of these places that is among the changes, each with its path and lines. When none is, it opens the
    /// first one in nvim. `is_old` is for code that is gone.
    pub fn show_change(&mut self, places: &[(String, RangeInclusive<usize>)], is_old: bool, tx: &mut Tx) {
        let files = self.diff.files();
        let mut found = places.iter().filter_map(|(path, lines)| {
            Some((files.iter().position(|file| file.path() == path)?, lines.clone()))
        });
        let Some((file, lines)) = found.next() else {
            if let Some((path, lines)) = places.first() {
                self.edit_line(path, *lines.start());
            }
            return;
        };
        let line = changed_line(&files[file], &lines, if is_old { Side::Old } else { Side::New });
        let number = self.shown_pull().map_or(0, |opened| opened.about.number);
        self.show_part(PullPart::Changes, tx);
        self.choose_file(file, &pull_key(number), tx);
        if let Some(line) = line {
            self.diff.scroll_to_line(file, line, tx);
        }
    }
}

/// The first of these lines that was changed, or else the first one that is shown.
fn changed_line(file: &FileDiff, lines: &RangeInclusive<usize>, side: Side) -> Option<LineRef> {
    let shown = || {
        let all = file.hunks.iter().flat_map(|hunk| &hunk.lines);
        all.filter_map(|line| Some((line, line.number(side)?)))
            .filter(|(_, number)| lines.contains(&(*number as usize)))
    };
    let changed = shown().find(|(line, _)| line.kind != LineKind::Context);
    changed.or_else(|| shown().next()).map(|(_, number)| LineRef::new(side, number))
}
