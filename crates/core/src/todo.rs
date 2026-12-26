//! The user's ordered list of tickets in a project's `TODO.md`. Tickets under `Next` are done from
//! top to bottom, those under `New` wait for the user. Changing this file, always for the user, is
//! the only thing Sidestack does to a project's files. It touches no line but those of the ticket.
//!
//! The user's ideas for projects are such a list too, in Sidestack's data folder.

use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use crate::git::Diff;
use crate::markdown::{Fences, checkbox, heading};
use crate::text::one_line;

pub const FILE: &str = "TODO.md";
/// How often to start over when someone else writes at the same moment.
const TRIES: usize = 5;
/// What notes below a ticket begin with, by [`RULES`].
const QUESTION: &str = "Question:";
const ANSWER: &str = "Answer:";
const ASSUMED: &str = "Assumed:";
const STARTED: &str = "Started on branch";
/// What agents that Sidestack starts are told about tickets.
pub const RULES: &str = include_str!("ticket-rules.md");

/// A kind of file with lists.
pub struct Kind {
    pub file: &'static str,
    /// What a new one starts as.
    empty: &'static str,
    sections: &'static [Section],
}

pub const TICKETS: Kind =
    Kind { file: FILE, empty: "# To do\n\n## Next\n\n## New\n", sections: &[Section::Next, Section::New] };
pub const IDEAS: Kind = Kind { file: "ideas.md", empty: "# Ideas\n", sections: &[Section::Ideas] };

impl Kind {
    /// The list under a heading.
    pub(crate) fn section(&self, heading: &str) -> Option<Section> {
        self.sections.iter().copied().find(|s| s.title().eq_ignore_ascii_case(heading))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// In the order they are to be done.
    Next,
    /// Suggested, mostly by agents. The user decides whether and when they are done.
    New,
    /// What could become a project, in the order the user likes them.
    Ideas,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Next => "Next",
            Section::New => "New",
            Section::Ideas => "Ideas",
        }
    }

    /// The other list in the same file.
    fn other(self) -> Option<Section> {
        match self {
            Section::Next => Some(Section::New),
            Section::New => Some(Section::Next),
            Section::Ideas => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub section: Section,
    pub done: bool,
    pub title: String,
    /// The lines below that belong to it, without their common indent.
    pub details: String,
    /// All of it as it is in the file, which tells whether it is still the same.
    source: String,
}

impl Ticket {
    /// `lines` are all of it, `done` and `title` what its first one says.
    fn new(section: Section, done: bool, title: &str, lines: &[&str]) -> Ticket {
        let below = &lines[1..];
        let common = below.iter().filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min();
        let details: Vec<&str> =
            below.iter().map(|l| l.get(common.unwrap_or(0)..).unwrap_or_default()).collect();
        Ticket {
            section,
            done,
            title: title.to_owned(),
            details: details.join("\n"),
            source: lines.join("\n"),
        }
    }

    /// Whether it is open and has a question that the user hasn't answered, as [`RULES`] describe it.
    pub fn is_waiting(&self) -> bool {
        !self.questions().is_empty()
    }

    /// Questions that the user hasn't answered. None once the ticket is done.
    pub fn questions(&self) -> Vec<Note<'_>> {
        let mut open = Vec::new();
        for note in self.notes().into_iter().filter(|_| !self.done) {
            match note.word {
                QUESTION => open.push(note),
                ANSWER => open.clear(),
                _ => {}
            }
        }
        open
    }

    /// What agents assumed instead of asking.
    pub fn assumptions(&self) -> Vec<Note<'_>> {
        self.notes().into_iter().filter(|note| note.word == ASSUMED).collect()
    }

    fn notes(&self) -> Vec<Note<'_>> {
        let mut notes: Vec<Note> = Vec::new();
        // Whether a line goes on with the note above it.
        let mut goes_on = false;
        for line in self.details.lines() {
            // It may be an item of a list, or bold.
            let bare = line.trim_start_matches(|c: char| !c.is_alphanumeric());
            let begins = |word: &&str| bare.get(..word.len()).is_some_and(|w| w.eq_ignore_ascii_case(word));
            if let Some(word) = [QUESTION, ANSWER, ASSUMED, STARTED].into_iter().find(begins) {
                let text =
                    bare[word.len()..].trim_matches(|c: char| c.is_whitespace() || c == '*').to_owned();
                notes.push(Note { word, line: line.trim(), text });
                goes_on = true;
            } else if line.trim().is_empty() || ["- ", "* "].iter().any(|i| line.trim_start().starts_with(i))
            {
                goes_on = false;
            } else if let Some(note) = notes.last_mut().filter(|_| goes_on) {
                note.text = format!("{} {}", note.text, line.trim()).trim_start().to_owned();
            }
        }
        notes
    }
}

/// A question or the like below a ticket.
#[derive(Debug, PartialEq)]
pub struct Note<'a> {
    word: &'static str,
    /// The line it begins with, without space around it.
    pub line: &'a str,
    pub text: String,
}

/// Titles of the tickets that a change of the file ticked.
pub fn ticked(diff: &Diff) -> Vec<&str> {
    fn done(line: &str) -> Option<&str> {
        // What is indented is a step of a ticket.
        let (done, title) = checkbox(line).filter(|_| indent(line) == 0)?;
        done.then_some(title)
    }
    // One that was only moved had its tick before.
    let before: Vec<&str> = diff.removed.iter().filter_map(|line| done(line)).collect();
    diff.added.iter().filter_map(|line| done(line)).filter(|title| !before.contains(title)).collect()
}

#[derive(Debug, Clone)]
pub enum Change {
    /// Puts a ticket in front of another one, or behind all others.
    Move {
        ticket: Ticket,
        to: Section,
        before: Option<Ticket>,
    },
    Tick {
        ticket: Ticket,
        done: bool,
    },
    /// Adds a ticket at the end of a list.
    Add {
        to: Section,
        title: String,
        details: String,
    },
    /// Words a ticket anew.
    Edit {
        ticket: Ticket,
        title: String,
        details: String,
    },
    Delete {
        ticket: Ticket,
    },
    /// Puts a deleted ticket back as it was: in front of another one while that is there, or behind
    /// all others.
    Restore {
        ticket: Ticket,
        before: Option<Ticket>,
    },
}

/// The tickets in `text`, or `None` when it has neither list.
pub fn read(text: &str) -> Option<Vec<Ticket>> {
    let list = List::read(&TICKETS, text);
    (!list.sections.is_empty()).then(|| list.tickets.into_iter().map(|(ticket, _)| ticket).collect())
}

/// The ideas in the file for them in `dir`. None when there is no such file.
pub fn ideas(dir: &Path) -> Result<Vec<Ticket>> {
    let Some(file) = find(&IDEAS, dir)? else { return Ok(Vec::new()) };
    let text = fs::read_to_string(&file)?;
    Ok(List::read(&IDEAS, &text).tickets.into_iter().map(|(idea, _)| idea).collect())
}

/// The file with the tickets of the project in `dir`: its name and text.
pub fn file(dir: &Path) -> Result<Option<(String, String)>> {
    let Some(file) = find(&TICKETS, dir)? else { return Ok(None) };
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Some((name, fs::read_to_string(&file)?)))
}

const DO: &str = "Do this ticket from TODO.md: \"";
/// What comes after the title. Up to 2026-12-24, messages went on with the last one.
const AFTER: [&str; 3] = ["\". The lines below it ", "\". Do only this one", "\". When it is done "];

/// What an agent is told to do `ticket`, in one line. The rest is in [`RULES`].
pub fn message(ticket: &Ticket) -> String {
    let title = crate::text::clean(&ticket.title);
    let more = if ticket.details.is_empty() { "" } else { " The lines below it in the file belong to it." };
    format!("{DO}{title}\".{more} Do only this one, and keep to Sidestack's instructions for tickets.")
}

/// The title of the ticket in a [`message`].
pub fn asked_for(message: &str) -> Option<&str> {
    let rest = message.strip_prefix(DO)?;
    let end = AFTER.iter().filter_map(|after| rest.find(after)).min()?;
    Some(&rest[..end])
}

/// Changes the file of this kind in `dir`, or creates it for its first ticket. False when the ticket
/// isn't there anymore as the user saw it; then nothing was written.
pub fn change(kind: &Kind, dir: &Path, change: &Change) -> Result<bool> {
    for _ in 0..TRIES {
        let Some(file) = find(kind, dir)? else {
            let Some(text) = apply(kind, kind.empty, change) else { return Ok(false) };
            let new = OpenOptions::new().write(true).create_new(true).open(dir.join(kind.file));
            match new.and_then(|mut file| file.write_all(text.as_bytes())) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                done => done.with_context(|| format!("can't create {}", kind.file))?,
            }
            return Ok(true);
        };
        let seen = fs::symlink_metadata(&file)?;
        // Another file may be anywhere, even in a project Sidestack must not touch.
        ensure!(seen.is_file(), "it is a link to another file");
        let text = String::from_utf8(fs::read(&file)?).context("it isn't plain text")?;
        let Some(new) = apply(kind, &text, change) else { return Ok(false) };
        if new == text || replace(&file, &seen, &new)? {
            return Ok(true);
        }
    }
    bail!("something else keeps writing to it")
}

fn find(kind: &Kind, dir: &Path) -> Result<Option<PathBuf>> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().eq_ignore_ascii_case(kind.file) {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

/// Replaces `file` in one step, so that nobody reads half of it. False when it changed since `seen`.
fn replace(file: &Path, seen: &Metadata, text: &str) -> Result<bool> {
    let temp = file.with_file_name(format!(".{FILE}.{}.tmp", std::process::id()));
    let state = |m: &Metadata| Ok::<_, io::Error>((m.modified()?, m.len()));
    let replaced = || -> io::Result<bool> {
        fs::write(&temp, text)?;
        fs::set_permissions(&temp, seen.permissions())?;
        let same = state(&fs::symlink_metadata(file)?)? == state(seen)?;
        if same {
            fs::rename(&temp, file)?;
        }
        Ok(same)
    };
    let replaced = replaced();
    if !matches!(replaced, Ok(true)) {
        // What went wrong before says more.
        let _ = fs::remove_file(&temp);
    }
    Ok(replaced?)
}

/// `text` with the change, or `None` when it doesn't have the ticket as the user saw it.
fn apply(kind: &Kind, text: &str, change: &Change) -> Option<String> {
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines = text.split_inclusive('\n').map(str::to_owned).collect();
    let mut draft = Draft { list: List::read(kind, text), lines, end };
    let last = draft.lines.last_mut().filter(|line| !line.ends_with('\n'));
    let unended = last.map(|line| line.push_str(end));
    match change {
        Change::Tick { ticket, done } => draft.tick(ticket, *done)?,
        Change::Add { to, title, details } => draft.add(*to, title, details),
        Change::Delete { ticket } => draft.remove(draft.list.find(ticket)?),
        Change::Restore { ticket, before } => draft.restore(ticket, before.as_ref()),
        Change::Edit { ticket, title, details } => draft.edit(ticket, title, details)?,
        Change::Move { ticket, to, before } => draft.move_to(ticket, *to, before.as_ref())?,
    }
    let mut text = draft.lines.concat();
    if unended.is_some() {
        text.truncate(text.trim_end_matches(['\r', '\n']).len());
    }
    Some(text)
}

/// The lines for `details` below a ticket that is indented by `indent`.
fn below(details: &str, indent: usize, end: &str) -> impl Iterator<Item = String> {
    details.trim_end().lines().map(move |line| match line.trim_end() {
        "" => end.to_owned(),
        line => format!("{:1$}{line}{end}", "", indent + 2),
    })
}

/// A file while it is changed. Changes that need a ticket give `None` when it isn't there.
struct Draft {
    /// Each with its end.
    lines: Vec<String>,
    /// What the file ends its lines with.
    end: &'static str,
    /// What was where before the change.
    list: List,
}

impl Draft {
    fn tick(&mut self, ticket: &Ticket, done: bool) -> Option<()> {
        let line = &mut self.lines[self.list.find(ticket)?.start];
        let mark = line.find('[')? + 1;
        line.replace_range(mark..=mark, if done { "x" } else { " " });
        Some(())
    }

    fn add(&mut self, to: Section, title: &str, details: &str) {
        let mut ticket = vec![format!("- [ ] {}{}", one_line(title), self.end)];
        ticket.extend(below(details, 0, self.end));
        self.insert(to, None, ticket);
    }

    fn restore(&mut self, ticket: &Ticket, before: Option<&Ticket>) {
        let before = before.and_then(|ticket| self.list.find(ticket)).map(|range| range.start);
        let source = ticket.source.lines().map(|line| format!("{line}{}", self.end)).collect();
        self.insert(ticket.section, before, source);
    }

    fn edit(&mut self, ticket: &Ticket, title: &str, details: &str) -> Option<()> {
        let range = self.list.find(ticket)?;
        let first = &mut self.lines[range.start];
        let mark = first.find('[')? + "[ ]".len();
        let indent = indent(first);
        first.replace_range(mark.., &format!(" {}{}", one_line(title), self.end));
        if details != ticket.details {
            self.lines.splice(range.start + 1..range.end, below(details, indent, self.end));
        }
        Some(())
    }

    fn move_to(&mut self, ticket: &Ticket, to: Section, before: Option<&Ticket>) -> Option<()> {
        let from = self.list.find(ticket)?;
        let before = match before {
            Some(ticket) => Some(self.list.find(ticket)?.start),
            None => None,
        };
        let count = self.lines.len();
        let at = self.insert(to, before, self.lines[from.clone()].to_vec());
        let shift = if at <= from.start { self.lines.len() - count } else { 0 };
        self.remove(from.start + shift..from.end + shift);
        Some(())
    }

    /// Puts `ticket` into a list, in front of the line `before` or behind its other tickets. Returns the
    /// line where something was added.
    fn insert(&mut self, to: Section, before: Option<usize>, mut ticket: Vec<String>) -> usize {
        let all: Vec<&Range<usize>> =
            self.list.tickets.iter().filter(|(t, _)| t.section == to).map(|(_, range)| range).collect();
        // Some lists have a blank line between their items.
        let is_loose = all.windows(2).any(|pair| pair[0].end < pair[1].start);
        let space = is_loose.then(|| self.end.to_owned());
        let at = match (before, all.last()) {
            (Some(before), _) => {
                ticket.extend(space);
                before
            }
            (None, Some(last)) => {
                ticket.splice(..0, space);
                last.end
            }
            (None, None) => {
                let at = self.place_of_first(to);
                ticket = self.first(to, at, ticket);
                at
            }
        };
        self.lines.splice(at..at, ticket);
        at
    }

    /// Where the first ticket of a list goes, with the heading if that isn't there yet.
    fn place_of_first(&self, to: Section) -> usize {
        // Behind what is written there, but in front of the blank lines at its end.
        let behind = |text: Range<usize>| {
            let last = text.clone().rev().find(|line| !self.is_blank(*line));
            last.map_or(text.start, |line| line + 1)
        };
        if let Some(section) = self.list.section(to) {
            return behind(section.clone());
        }
        match to.other().and_then(|other| self.list.section(other)) {
            // In front of the other heading.
            Some(other) if to == Section::Next => other.start - 1,
            Some(other) => behind(0..other.end),
            None => behind(0..self.lines.len()),
        }
    }

    /// The first ticket of a list as it is written at the line `at`: with blank lines around it, and with
    /// the heading if that isn't there yet.
    fn first(&self, to: Section, at: usize, ticket: Vec<String>) -> Vec<String> {
        let blank = || self.end.to_owned();
        let mut new = Vec::new();
        if self.list.section(to).is_none() {
            new.extend((at > 0 && !self.is_blank(at - 1)).then(blank));
            new.push(format!("## {}{}", to.title(), self.end));
        }
        new.push(blank());
        new.extend(ticket);
        new.extend((!self.is_blank(at)).then(blank));
        new
    }

    fn remove(&mut self, mut range: Range<usize>) {
        if range.start > 0 && self.is_blank(range.start - 1) {
            // Otherwise two blank lines would be left, or one at the end of the file.
            if range.end == self.lines.len() {
                range.start -= 1;
            } else if self.is_blank(range.end) {
                range.end += 1;
            }
        }
        self.lines.drain(range);
    }

    /// Whether nothing is written in a line. Also behind the last one.
    fn is_blank(&self, line: usize) -> bool {
        self.lines.get(line).is_none_or(|line| line.trim().is_empty())
    }
}

/// The lists of a file with where they are, by line.
struct List {
    sections: Vec<(Section, Range<usize>)>,
    tickets: Vec<(Ticket, Range<usize>)>,
}

impl List {
    fn read(kind: &Kind, text: &str) -> List {
        let lines: Vec<&str> = text.lines().collect();
        let mut list = List { sections: Vec::new(), tickets: Vec::new() };
        let mut section = None;
        let mut fences = Fences::default();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            i += 1;
            if fences.hide(line) {
                // Neither a heading nor a ticket.
            } else if let Some((_, title)) = heading(line) {
                section = kind.section(&title).filter(|s| list.section(*s).is_none());
                list.sections.extend(section.map(|section| (section, i..i)));
            } else if let (Some(section), Some((done, title))) = (section, checkbox(line)) {
                let start = i - 1;
                i += count_below(line, &lines[i..]);
                list.tickets.push((Ticket::new(section, done, title, &lines[start..i]), start..i));
            }
            // The one it is in was found last.
            if let (Some(_), Some((_, range))) = (section, list.sections.last_mut()) {
                range.end = i;
            }
        }
        list
    }

    fn section(&self, section: Section) -> Option<&Range<usize>> {
        self.sections.iter().find(|(s, _)| *s == section).map(|(_, range)| range)
    }

    fn find(&self, ticket: &Ticket) -> Option<Range<usize>> {
        self.tickets.iter().find(|(t, _)| t == ticket).map(|(_, range)| range.clone())
    }
}

/// How many of the lines that `follow` a ticket's first one belong to it: those with more indent, and the
/// blank ones between them.
fn count_below(first: &str, follow: &[&str]) -> usize {
    let below = follow.iter().take_while(|l| l.trim().is_empty() || indent(l) > indent(first)).count();
    follow[..below].iter().rposition(|l| !l.trim().is_empty()).map_or(0, |last| last + 1)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "# To do\n\nMine.\n\n## Next\n\n- [ ] a\n- [x] b\n- [ ] c\n      more\n\n      - [ ] sub\n\
                        - [ ] d\n\n## New\n\n- [ ] e\n\n## Later\n\n- [ ] f\n";

    fn ticket(text: &str, title: &str) -> Ticket {
        read(text).unwrap().into_iter().find(|t| t.title == title).unwrap()
    }

    fn apply(text: &str, change: &Change) -> Option<String> {
        super::apply(&TICKETS, text, change)
    }

    fn moved(text: &str, title: &str, to: Section, before: Option<&str>) -> String {
        let before = before.map(|title| ticket(text, title));
        apply(text, &Change::Move { ticket: ticket(text, title), to, before }).unwrap()
    }

    #[test]
    fn a_ticket_has_the_lines_indented_below_it() {
        let tickets = read(LIST).unwrap();
        let seen: Vec<_> = tickets.iter().map(|t| (t.section, t.done, t.title.as_str())).collect();
        let (next, new) = (Section::Next, Section::New);
        assert_eq!(
            seen,
            [
                (next, false, "a"),
                (next, true, "b"),
                (next, false, "c"),
                (next, false, "d"),
                (new, false, "e")
            ]
        );
        assert_eq!(tickets[2].details, "more\n\n- [ ] sub");
        assert_eq!(read("# Plan\n\n- [ ] a\n\n```\n## Next\n```\n"), None);
    }

    #[test]
    fn a_ticket_moves_with_its_lines_and_nothing_else_changes() {
        let c = "- [ ] c\n      more\n\n      - [ ] sub\n";
        let without = LIST.replace(c, "");
        assert_eq!(
            moved(LIST, "c", Section::Next, Some("a")),
            without.replace("- [ ] a\n", &format!("{c}- [ ] a\n"))
        );
        assert_eq!(
            moved(LIST, "c", Section::Next, None),
            without.replace("- [ ] d\n", &format!("- [ ] d\n{c}"))
        );
        assert_eq!(moved(LIST, "c", Section::Next, Some("d")), LIST, "it is there already");
        assert_eq!(moved(LIST, "c", Section::Next, Some("c")), LIST);
        assert_eq!(
            moved(LIST, "c", Section::New, Some("e")),
            without.replace("- [ ] e\n", &format!("{c}- [ ] e\n"))
        );
        let there = moved(LIST, "e", Section::Next, Some("a"));
        assert_eq!(
            there,
            LIST.replace("- [ ] e\n\n", "").replace("- [ ] a\n", "- [ ] e\n- [ ] a\n"),
            "the last one leaves its list empty"
        );
        assert_eq!(moved(&there, "e", Section::New, None), LIST);
        let last = "## Next\n\n- [ ] a\n\n## New\n\n- [ ] b\n";
        assert_eq!(moved(last, "b", Section::Next, None), "## Next\n\n- [ ] a\n- [ ] b\n\n## New\n");
    }

    #[test]
    fn line_ends_and_blank_lines_between_tickets_are_kept() {
        let loose = "## Next\n\n- [ ] a\n\n- [ ] b\n\n- [ ] c";
        assert_eq!(moved(loose, "c", Section::Next, Some("a")), "## Next\n\n- [ ] c\n\n- [ ] a\n\n- [ ] b");
        assert_eq!(moved(loose, "a", Section::Next, None), "## Next\n\n- [ ] b\n\n- [ ] c\n\n- [ ] a");
        let windows = "## Next\r\n- [ ] a\r\n- [ ] b\r\n";
        assert_eq!(moved(windows, "b", Section::Next, Some("a")), "## Next\r\n- [ ] b\r\n- [ ] a\r\n");
        assert_eq!(
            moved(windows, "a", Section::New, None),
            "## Next\r\n- [ ] b\r\n\r\n## New\r\n\r\n- [ ] a\r\n"
        );
    }

    #[test]
    fn a_missing_list_is_added() {
        let add = |text: &str| {
            let (title, details) = (" a \n b ".into(), String::new());
            apply(text, &Change::Add { to: Section::Next, title, details }).unwrap()
        };
        assert_eq!(add(TICKETS.empty), "# To do\n\n## Next\n\n- [ ] a b\n\n## New\n");
        assert_eq!(add("- [ ] old\n"), "- [ ] old\n\n## Next\n\n- [ ] a b\n");
        assert_eq!(add("# T\n\n## New\n\n- [ ] n\n"), "# T\n\n## Next\n\n- [ ] a b\n\n## New\n\n- [ ] n\n");
        assert_eq!(add("## Next\nIn order.\n## Other\n"), "## Next\nIn order.\n\n- [ ] a b\n\n## Other\n");
        assert_eq!(add(LIST), LIST.replace("- [ ] d\n", "- [ ] d\n- [ ] a b\n"));
        let next = "## Next\n\n- [ ] a\n- [ ] b\n\n## Other\n";
        let expected = "## Next\n\n- [ ] b\n\n## New\n\n- [ ] a\n\n## Other\n";
        assert_eq!(moved(next, "a", Section::New, None), expected);
    }

    #[test]
    fn a_tick_changes_one_character_and_can_be_taken_back() {
        let tick = |text: &str, title: &str, done| {
            apply(text, &Change::Tick { ticket: ticket(text, title), done }).unwrap()
        };
        let ticked = tick(LIST, "c", true);
        assert_eq!(ticked, LIST.replace("[ ] c", "[x] c"));
        assert_eq!(tick(&ticked, "c", false), LIST);
    }

    #[test]
    fn a_ticket_waits_from_a_question_to_its_answer() {
        let waits = |mark: &str, details: &str| {
            ticket(&format!("## Next\n- [{mark}] a\n{details}"), "a").is_waiting()
        };
        assert!(waits(" ", "  In PDF.\n  Question: one file, or many?\n  Started on branch `pdf`.\n"));
        assert!(waits(" ", "  - **Question:** one file?\n"));
        assert!(waits(" ", "  Question: one file?\n  Answer: yes\n  Question: how big?\n"));
        assert!(!waits(" ", "  Question: one file?\n  Started on branch `pdf`.\n  answer: yes\n"));
        assert!(!waits("x", "  Question: one file?\n"), "it is done");
        assert!(!waits(" ", "  The question: one file?\n  Fragé\n"));
    }

    #[test]
    fn a_ticket_that_changed_meanwhile_is_left_alone() {
        let now = LIST.replace("      more\n", "      much more\n");
        let (old, a) = (ticket(LIST, "c"), ticket(LIST, "a"));
        for change in [
            Change::Tick { ticket: old.clone(), done: true },
            Change::Move { ticket: old.clone(), to: Section::New, before: None },
            Change::Move { ticket: a, to: Section::Next, before: Some(old) },
        ] {
            assert_eq!(apply(&now, &change), None);
        }
    }

    #[test]
    #[cfg(unix)]
    fn only_a_plain_file_is_changed_and_stays_what_it_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let add = |title: &str| {
            let (title, details) = (title.into(), String::new());
            change(&TICKETS, dir.path(), &Change::Add { to: Section::Next, title, details })
        };
        assert!(add("a").unwrap());
        let file = dir.path().join(FILE);
        assert_eq!(fs::read_to_string(&file).unwrap(), "# To do\n\n## Next\n\n- [ ] a\n\n## New\n");

        // One the user made keeps its name and rights.
        fs::remove_file(&file).unwrap();
        let own = dir.path().join("todo.md");
        fs::write(&own, "## Next\n").unwrap();
        fs::set_permissions(&own, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(add("b").unwrap());
        assert_eq!(fs::metadata(&own).unwrap().permissions().mode() & 0o777, 0o640);
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["todo.md"]);

        // Someone else wrote after it was read.
        let seen = fs::symlink_metadata(&own).unwrap();
        fs::write(&own, "## Next\n- [ ] theirs\n").unwrap();
        assert!(!replace(&own, &seen, "ours").unwrap());
        assert_eq!(fs::read_to_string(&own).unwrap(), "## Next\n- [ ] theirs\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        fs::write(&own, b"## Next\n\xff\n").unwrap();
        assert!(add("c").is_err());
        assert_eq!(fs::read(&own).unwrap(), b"## Next\n\xff\n");
        fs::remove_file(&own).unwrap();
        let elsewhere = tempfile::NamedTempFile::new().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &own).unwrap();
        assert!(add("d").unwrap_err().to_string().contains("link"));
        assert_eq!(fs::read(elsewhere.path()).unwrap(), b"");
    }

    #[test]
    fn wording_a_ticket_anew_changes_only_its_own_lines() {
        let edit = |title: &str, new: &str, details: &str| {
            let ticket = ticket(LIST, title);
            apply(LIST, &Change::Edit { ticket, title: new.into(), details: details.into() }).unwrap()
        };
        assert_eq!(edit("b", " bee\n ", ""), LIST.replace("- [x] b\n", "- [x] bee\n"));
        let kept = edit("c", "sea", "more\n\n- [ ] sub");
        assert_eq!(kept, LIST.replace("- [ ] c\n", "- [ ] sea\n"), "the notes stay as they were written");
        let notes = "- [ ] c\n  less\n\n    - [ ] sub\n";
        let c = "- [ ] c\n      more\n\n      - [ ] sub\n";
        assert_eq!(edit("c", "c", "less\n\n  - [ ] sub \n\n"), LIST.replace(c, notes));
        assert_eq!(edit("c", "c", " "), LIST.replace(c, "- [ ] c\n"));
    }

    #[test]
    fn a_deleted_ticket_can_be_put_back_where_it_was() {
        let delete =
            |text: &str, title: &str| apply(text, &Change::Delete { ticket: ticket(text, title) }).unwrap();
        let restore = |text: &str, from: &str, title: &str, before: Option<&str>| {
            let before = before.map(|title| ticket(from, title));
            apply(text, &Change::Restore { ticket: ticket(from, title), before }).unwrap()
        };
        let without = delete(LIST, "c");
        assert_eq!(without, LIST.replace("- [ ] c\n      more\n\n      - [ ] sub\n", ""));
        assert_eq!(restore(&without, LIST, "c", Some("d")), LIST);
        assert_eq!(restore(&delete(LIST, "d"), LIST, "d", None), LIST);
        assert_eq!(restore(&delete(LIST, "e"), LIST, "e", None), LIST, "the only one in its list");
        // The one it was in front of is gone, too.
        let less = delete(&without, "d");
        let last = "- [x] b\n- [ ] c\n      more\n\n      - [ ] sub\n\n## New";
        assert!(restore(&less, LIST, "c", Some("d")).contains(last));
        assert_eq!(apply(&without, &Change::Delete { ticket: ticket(LIST, "c") }), None);
    }

    #[test]
    fn ideas_are_a_list_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(IDEAS.file);
        assert_eq!(ideas(dir.path()).unwrap(), []);
        let act = |act: Change| assert!(change(&IDEAS, dir.path(), &act).unwrap());
        for (title, details) in [("Timer", ""), ("Map", "Of places.\n\nOffline.\n")] {
            act(Change::Add { to: Section::Ideas, title: title.into(), details: details.into() });
        }
        let map = "- [ ] Map\n  Of places.\n\n  Offline.\n";
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("# Ideas\n\n- [ ] Timer\n{map}"));
        let [timer, second] = &ideas(dir.path()).unwrap()[..] else { panic!("two ideas") };
        assert_eq!(second.details, "Of places.\n\nOffline.");
        act(Change::Move { ticket: second.clone(), to: Section::Ideas, before: Some(timer.clone()) });
        act(Change::Edit { ticket: timer.clone(), title: "Timer".into(), details: "Loud.".into() });
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("# Ideas\n\n{map}- [ ] Timer\n  Loud.\n"));
        fs::write(&file, "- [ ] mine\n").unwrap();
        act(Change::Add { to: Section::Ideas, title: "Map".into(), details: String::new() });
        assert_eq!(fs::read_to_string(&file).unwrap(), "- [ ] mine\n\n## Ideas\n\n- [ ] Map\n");
    }

    #[test]
    fn notes_below_a_ticket_go_on_until_something_else_begins() {
        let text = "## Next\n\n- [ ] a\n  Assumed: it is\n  `blue`.\n  **Question:** one or\n  two?\n  - a step\n  \
                    Started on branch `a`.\n- [ ] b\n  Question: old?\n  Answer: yes\n- [x] c\n  Question: late?\n  \
                    Assumed: x\n";
        let all = read(text).unwrap();
        let texts = |notes: Vec<Note>| notes.into_iter().map(|note| note.text).collect::<Vec<_>>();
        let questions: Vec<_> = all.iter().map(|ticket| texts(ticket.questions())).collect();
        assert_eq!(questions, [vec!["one or two?"], vec![], vec![]]);
        let assumptions: Vec<_> = all.iter().map(|ticket| texts(ticket.assumptions())).collect();
        assert_eq!(assumptions, [vec!["it is `blue`."], vec![], vec!["x"]]);
        assert_eq!(all[0].questions()[0].line, "**Question:** one or");
    }

    #[test]
    fn a_ticket_is_finished_when_it_gets_its_tick() {
        let lines = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect();
        let diff = Diff {
            added: lines(&["- [x] done", "- [x] moved", "- [ ] new", "  - [x] a step", "- [x] did more"]),
            removed: lines(&["- [ ] done", "- [x] moved", "  - [ ] a step"]),
        };
        assert_eq!(ticked(&diff), ["done", "did more"]);
    }

    #[test]
    fn the_ticket_in_a_message_is_found_again() {
        for text in
            ["## Next\n\n- [ ] say \"hi\". Twice\n", "## Next\n\n- [ ] say \"hi\". Twice\n  Loudly.\n"]
        {
            let message = message(&read(text).unwrap()[0]);
            assert_eq!(asked_for(&message), Some("say \"hi\". Twice"));
            assert_eq!(asked_for(&format!("{message}\n\n# How to do tickets")), Some("say \"hi\". Twice"));
        }
        let old = "Do this ticket from TODO.md: \"a\". When it is done and checked, tick it there and stop.";
        assert_eq!(asked_for(old), Some("a"));
        assert_eq!(asked_for("Do this ticket from TODO.md, please"), None);
    }

    #[test]
    fn an_agent_gets_the_ticket_in_one_line() {
        let said = message(&ticket("## Next\n- [ ] Fix `it`\n  now\n", "Fix `it`"));
        assert!(said.contains("\"Fix `it`\". The lines below") && !said.contains('\n'));
        assert!(!message(&ticket(LIST, "a")).contains("lines below"));
    }
}
