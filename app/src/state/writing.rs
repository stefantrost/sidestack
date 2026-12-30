//! Comments that the user writes on pull requests. Each stays here until it is sent or taken back, also when the page is
//! left or read again.

use std::collections::HashMap;

use anyhow::Result;
use rune::{TextEdit, Tx};
use rune_kit::diff::{Annotation, FileDiff, LineRange, LineRef, Side};
use sidestack_core::github::pulls::{Pull, Side as Part};
use sidestack_core::github::writing::{Lines, Place};

use super::page::Answer;
use super::pulls::{PULL_PAGE, Pulled};
use super::{App, News};

/// A pull request, by the key of its project and its number.
pub type Whose = (String, u64);

#[derive(Default)]
pub struct Drafts {
    by_pull: HashMap<Whose, Vec<Draft>>,
    /// How many were begun.
    count: u32,
}

/// A comment that isn't on GitHub yet.
pub struct Draft {
    pub id: u32,
    pub place: Place,
    pub text: TextEdit,
    /// Whether its field has the focus.
    pub is_typing: bool,
    /// From the click until the page has the comment.
    pub is_sending: bool,
    /// Whether GitHub has it.
    is_sent: bool,
    pub problem: Option<String>,
}

impl Draft {
    pub fn key(&self) -> String {
        format!("draft-{}", self.id)
    }

    /// Whether it goes on with this thread.
    pub fn answers(&self, thread: &str) -> bool {
        matches!(&self.place, Place::Thread { id, .. } if id == thread)
    }
}

/// Where in the changes something belongs. `None` when that line isn't in there.
fn at_line(files: &[FileDiff], path: &str, (part, line): (Part, u32), id: String) -> Option<Annotation> {
    let at = LineRef::new(if part == Part::Left { Side::Old } else { Side::New }, line);
    let file = files.iter().position(|file| file.path() == path)?;
    files[file].line_text(at)?;
    Some(Annotation::new(file, at, id))
}

/// From the upper to the lower line. They come as the user has chosen them.
fn in_order(file: &FileDiff, lines: LineRange) -> [LineRef; 2] {
    let row = |at: LineRef| {
        let mut all = file.hunks.iter().flat_map(|hunk| &hunk.lines);
        all.position(|line| line.number(at.side) == Some(at.line))
    };
    let LineRange { start, end, .. } = lines;
    if row(start) <= row(end) { [start, end] } else { [end, start] }
}

impl App {
    fn opened_pull(&self) -> Option<Whose> {
        Some((self.selected.clone()?, self.pulls.as_ref()?.opened.as_ref()?.about.number))
    }

    /// Those on the pull request that is open.
    pub fn drafts(&self) -> &[Draft] {
        self.opened_pull().map_or(&[], |whose| self.drafts.by_pull.get(&whose).map_or(&[], Vec::as_slice))
    }

    /// How many there are on a pull request of the project shown.
    pub fn unsent(&self, number: u64) -> usize {
        let whose = self.selected.clone().map(|key| (key, number));
        whose.and_then(|whose| self.drafts.by_pull.get(&whose)).map_or(0, Vec::len)
    }

    pub fn draft(&mut self, id: u32) -> Option<&mut Draft> {
        self.drafts.by_pull.values_mut().flatten().find(|draft| draft.id == id)
    }

    /// Whether one of their fields gets what is typed.
    pub(super) fn is_writing(&self) -> bool {
        self.shown_pull().is_some() && self.drafts().iter().any(|draft| draft.is_typing)
    }

    fn read_of_opened(&self) -> Option<&Pull> {
        self.pulls.as_ref()?.opened.as_ref()?.read.as_ref()?.as_ref().ok()
    }

    /// Begins a comment on lines of the changes.
    pub fn write_on_lines(&mut self, lines: LineRange, tx: &mut Tx) {
        let (Some(file), Some(pull)) = (self.diff.files().get(lines.file), self.read_of_opened()) else {
            return;
        };
        let [from, to] = in_order(file, lines).map(|at| {
            let part = if at.side == Side::Old { Part::Left } else { Part::Right };
            (part, at.line)
        });
        let lines = Lines { commit: pull.commit.clone(), path: file.path().to_owned(), from, to };
        self.diff.set_selection(None);
        self.write(Place::Lines(lines), tx);
    }

    /// Begins a comment, or goes on with the one at that place.
    pub fn write(&mut self, place: Place, tx: &mut Tx) {
        // Otherwise its field could be below the edge of a small window.
        tx.scroll_to_bottom(PULL_PAGE);
        let Some(whose) = self.opened_pull() else { return };
        let drafts = self.drafts.by_pull.entry(whose).or_default();
        if let Some(draft) = drafts.iter_mut().find(|draft| draft.place == place) {
            draft.text.focused = true;
            return;
        }
        self.drafts.count += 1;
        let mut text = TextEdit::default();
        text.focused = true;
        let id = self.drafts.count;
        drafts.push(Draft {
            id,
            place,
            text,
            is_typing: false,
            is_sending: false,
            is_sent: false,
            problem: None,
        });
        self.annotate();
    }

    /// Takes a comment back that wasn't sent.
    pub fn drop_draft(&mut self, id: u32) {
        self.keep_drafts(|draft| draft.id != id);
    }

    fn keep_drafts(&mut self, keep: impl Fn(&Draft) -> bool) {
        self.drafts.by_pull.retain(|_, drafts| {
            drafts.retain(&keep);
            !drafts.is_empty()
        });
        self.annotate();
    }

    pub fn send_draft(&mut self, id: u32) {
        let (Some(sidestack), Some(at), Some(whose)) =
            (self.sidestack.clone(), self.repository(), self.opened_pull())
        else {
            return;
        };
        let Some(draft) = self.draft(id).filter(|draft| !draft.is_sending) else { return };
        let (place, body) = (draft.place.clone(), draft.text.text.trim().to_owned());
        if body.is_empty() {
            return;
        }
        (draft.is_sending, draft.problem) = (true, None);
        let sends = self.background("send the comment", move || {
            let result = sidestack.comment(&at, whose.1, &place, &body);
            Some(News::Answered(Answer::Pulls(Pulled::Written(id, result))))
        });
        if let Some(draft) = self.draft(id).filter(|_| !sends) {
            draft.is_sending = false;
        }
    }

    /// Once GitHub has it, it stays until the page has it, too.
    pub(super) fn take_written(&mut self, id: u32, result: Result<()>) {
        let whose = self.opened_pull();
        let is_open = whose.and_then(|whose| self.drafts.by_pull.get(&whose));
        let is_open = is_open.is_some_and(|drafts| drafts.iter().any(|draft| draft.id == id));
        let Some(draft) = self.draft(id) else { return };
        match result {
            Ok(()) => {
                draft.is_sent = true;
                if is_open { self.read_pulls_again() } else { self.drop_draft(id) }
            }
            Err(e) => (draft.is_sending, draft.problem) = (false, Some(format!("{e:#}"))),
        }
    }

    /// Lets go of those that the page has by now.
    pub(super) fn drop_sent(&mut self) {
        self.keep_drafts(|draft| !draft.is_sent);
    }

    /// Marks a thread as resolved on GitHub, or opens it again.
    pub fn resolve_thread(&mut self, thread: &str, is_resolved: bool) {
        let Some(sidestack) = self.sidestack.clone() else { return };
        let Some(opened) = self.pulls.as_mut().and_then(|page| page.opened.as_mut()) else { return };
        if !opened.resolving.insert(thread.to_owned()) {
            return;
        }
        self.error = None;
        let thread = thread.to_owned();
        self.background("resolve the thread", move || {
            let result = sidestack.resolve(&thread, is_resolved);
            Some(News::Answered(Answer::Pulls(Pulled::Resolved(thread, result))))
        });
    }

    pub(super) fn take_resolved(&mut self, thread: &str, result: Result<()>) {
        match result {
            Ok(()) => self.read_pulls_again(),
            Err(e) => {
                self.error = Some(format!("Can't change the thread: {e:#}"));
                if let Some(opened) = self.pulls.as_mut().and_then(|page| page.opened.as_mut()) {
                    opened.resolving.remove(thread);
                }
            }
        }
    }

    /// Puts the threads and the fields for new ones below their lines.
    pub(super) fn annotate(&mut self) {
        let files = self.diff.files();
        let threads = self.read_of_opened().into_iter().flat_map(|pull| &pull.threads);
        let threads = threads.filter_map(|thread| {
            at_line(files, &thread.path, (thread.side, thread.line?), thread.id.clone())
        });
        let drafts = self.drafts().iter().filter_map(|draft| match &draft.place {
            Place::Lines(lines) => at_line(files, &lines.path, lines.to, draft.key()),
            Place::Thread { .. } | Place::Whole => None,
        });
        let all = threads.chain(drafts).collect();
        self.diff.set_annotations(all);
    }
}
