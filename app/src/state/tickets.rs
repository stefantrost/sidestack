//! The tickets of the project shown, or the user's ideas.

use std::sync::Arc;

use anyhow::Result;
use rune::TextEdit;
use rune_kit::SortableState;
use sidestack_core::todo::{self, Change, Ticket};
use sidestack_core::tools::Tool;

use super::App;

/// What the user is doing with the tickets or ideas on screen.
#[derive(Default)]
pub struct Planning {
    /// The ticket being dragged.
    pub sorting: SortableState,
    /// The ticket being written.
    pub ticket: TextEdit,
    /// Whether the keys go there.
    pub typing: bool,
    /// What the user writes about a new idea.
    pub description: TextEdit,
    /// The idea being worded anew.
    pub editing: Option<Editing>,
    /// The ticket deleted last since the plan is shown, and the one it was in front of.
    deleted: Option<(Ticket, Option<Ticket>)>,
    /// Tickets the user ticked since the plan is shown. They stay, so that a slip can be taken back.
    ticked: Vec<Ticket>,
}

/// An idea while its words are changed.
pub struct Editing {
    /// Which of those on screen it is.
    pub id: String,
    pub idea: Ticket,
    pub title: TextEdit,
    pub description: TextEdit,
}

impl App {
    pub fn tickets(&self) -> impl Iterator<Item = &Ticket> {
        let plans = self.project().into_iter().flat_map(|facts| &facts.plans);
        let ideas = self.ideas.iter().filter(|_| self.ideas_shown);
        ideas.chain(plans.flat_map(|plan| &plan.tickets).flatten())
    }

    /// The tickets on screen, each with an id that stays while it is moved. The one deleted last is among
    /// them, where [`App::restore_ticket`] would put it; see [`App::is_deleted`].
    pub fn shown_tickets(&self) -> Vec<(String, &Ticket)> {
        let mut tickets: Vec<&Ticket> = self.tickets().collect();
        if let Some((deleted, before)) = &self.planning.deleted {
            let before = before.as_ref().and_then(|before| tickets.iter().position(|t| *t == before));
            let last = || tickets.iter().rposition(|t| t.section == deleted.section);
            let at = before.or_else(|| Some(last()? + 1)).unwrap_or(0);
            tickets.insert(at, deleted);
        }
        let mut shown: Vec<(String, &Ticket)> = Vec::new();
        for ticket in tickets.into_iter().filter(|t| !t.done || self.planning.ticked.contains(t)) {
            let same = shown.iter().filter(|(_, t)| t.title == ticket.title).count();
            let id = if same == 0 { ticket.title.clone() } else { format!("{} #{}", ticket.title, same + 1) };
            shown.push((id, ticket));
        }
        shown
    }

    /// Whether this one of [`App::shown_tickets`] is there only to be put back. Another one may say the same.
    pub fn is_deleted(&self, ticket: &Ticket) -> bool {
        self.planning.deleted.as_ref().is_some_and(|(deleted, _)| std::ptr::eq(deleted, ticket))
    }

    /// Moves a ticket to a place among those on screen in a list, or to its end.
    pub fn move_ticket(&mut self, id: &str, to: todo::Section, index: usize) {
        let shown = self.shown_tickets();
        let Some((_, ticket)) = shown.iter().find(|(i, _)| i == id) else { return };
        let others = shown.iter().filter(|(i, t)| i != id && t.section == to);
        let before = others.skip(index).find(|(_, t)| !self.is_deleted(t));
        let (ticket, before) = ((*ticket).clone(), before.map(|(_, ticket)| (*ticket).clone()));
        self.change_tickets(&Change::Move { ticket, to, before });
    }

    pub fn tick_ticket(&mut self, ticket: Ticket) {
        let known: Vec<Ticket> = self.tickets().filter(|t| t.done).cloned().collect();
        let (title, done) = (ticket.title.clone(), !ticket.done);
        self.change_tickets(&Change::Tick { ticket, done });
        let new = self.tickets().filter(|t| t.done && t.title == title && !known.contains(t)).cloned();
        let new: Vec<Ticket> = new.collect();
        self.planning.ticked.extend(new);
    }

    pub fn add_ticket(&mut self) {
        let title = self.planning.ticket.text.trim().to_owned();
        let to = if self.ideas_shown { todo::Section::Ideas } else { todo::Section::Next };
        let details = self.planning.description.text.clone();
        if !title.is_empty() && self.change_tickets(&Change::Add { to, title, details }) {
            // Keeps the focus, for the next one.
            self.planning.ticket.clear();
            self.planning.description.clear();
        }
    }

    /// Shows fields for the words of an idea, with the keys in the one that is likely wanted.
    pub fn edit_idea(&mut self, id: String, idea: Ticket) {
        let mut title = TextEdit::new(idea.title.clone());
        let mut description = TextEdit::new(idea.details.clone());
        let first = if idea.details.is_empty() { &mut description } else { &mut title };
        first.focused = true;
        self.planning.editing = Some(Editing { id, idea, title, description });
    }

    /// Writes the idea as it was worded. Without a title, nothing happens.
    pub fn save_idea(&mut self) {
        let Some(Editing { idea, title, description, .. }) = &self.planning.editing else { return };
        let (title, details) = (title.text.trim().to_owned(), description.text.clone());
        if !title.is_empty() && self.change_tickets(&Change::Edit { ticket: idea.clone(), title, details }) {
            self.planning.editing = None;
        }
    }

    pub fn delete_ticket(&mut self, ticket: Ticket) {
        let next = self.tickets().skip_while(|t| **t != ticket).nth(1);
        // Behind the last one of a list comes the first one of the other.
        let next = next.filter(|t| t.section == ticket.section).cloned();
        if self.change_tickets(&Change::Delete { ticket: ticket.clone() }) {
            self.planning.deleted = Some((ticket, next));
        }
    }

    /// Takes back the last [`App::delete_ticket`].
    pub fn restore_ticket(&mut self) {
        let Some((ticket, before)) = self.planning.deleted.clone() else { return };
        if self.change_tickets(&Change::Restore { ticket, before }) {
            self.planning.deleted = None;
        }
    }

    /// Changes the project's `TODO.md`, or the list of ideas, and shows it as it is then. True when that
    /// worked.
    fn change_tickets(&mut self, change: &Change) -> bool {
        let (file, changed) = match (self.project(), &self.sidestack) {
            (Some(facts), _) => (todo::FILE, todo::change(&todo::TICKETS, &facts.project.path, change)),
            (None, Some(sidestack)) if self.ideas_shown => (todo::IDEAS.file, sidestack.change_ideas(change)),
            _ => return false,
        };
        self.error = match &changed {
            Ok(true) => None,
            Ok(false) => Some(format!("{file} was changed meanwhile, so nothing was written. Try again.")),
            Err(e) => Some(format!("Can't change {file}: {e:#}")),
        };
        if self.ideas_shown {
            self.read_ideas();
        } else {
            self.read_plans();
        }
        // A scan under way may have read it before.
        self.underway.scan_again |= self.underway.scanning;
        changed.is_ok_and(|changed| changed)
    }

    pub(super) fn read_ideas(&mut self) {
        if let Some(sidestack) = &self.sidestack {
            let ideas = sidestack.ideas();
            self.take_ideas(ideas);
        }
    }

    pub(super) fn take_ideas(&mut self, ideas: Result<Vec<Ticket>>) {
        match ideas {
            Ok(ideas) => self.ideas = ideas,
            Err(e) => self.error = Some(format!("Can't read your ideas: {e:#}")),
        }
    }

    fn read_plans(&mut self) {
        let key = self.selected.clone();
        let mut projects = self.projects.iter_mut().flatten();
        let Some(facts) = projects.find(|f| Some(f.project.key()) == key) else { return };
        if let Err(e) = Arc::make_mut(facts).read_plans() {
            self.error = Some(format!("Can't read the plan: {e:#}"));
        }
    }

    /// The ticket to do next, which is the first that neither waits for the user nor is under way, and the agent for it.
    pub fn next_ticket(&self) -> Option<(&Ticket, Tool)> {
        let mut next = self.tickets().filter(|t| t.section == todo::Section::Next && !t.done);
        let ticket = next.find(|t| !t.is_waiting() && !self.is_under_way(t))?;
        Some((ticket, self.usual_tool()?))
    }

    /// The agent used last in the project, if it is still installed, or else the first that is.
    pub fn usual_tool(&self) -> Option<Tool> {
        let last = self.project()?.sessions.first().map(|session| session.tool);
        last.filter(|tool| self.tools.contains(tool)).or(self.tools.first().copied())
    }

    pub fn start_ticket(&mut self) {
        // The agent may have been faster than the last look.
        self.read_plans();
        let (Some((ticket, tool)), Some(facts)) = (self.next_ticket(), self.project()) else { return };
        if self.can_branch() {
            let ticket = ticket.clone();
            return self.start_ticket_on_branch(&ticket, tool);
        }
        let (message, dir) = (todo::message(ticket), facts.project.path.clone());
        self.open_agent("Can't start the agent", dir, move |rules| tool.command_with(&message, rules));
    }

    /// Forgets what was going on in the Plan tab, but not a new ticket being written. A field that is gone can't
    /// tell that it lost the keys.
    pub(super) fn leave_tickets(&mut self) {
        let ticket = std::mem::take(&mut self.planning.ticket);
        self.planning = Planning { ticket, ..Planning::default() };
    }
}
