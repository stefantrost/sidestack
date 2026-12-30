//! The user's tickets in the Plan tab: `TODO.md` as two lists to drag tickets around in.

use rune::{El, Tx, col, row, text};
use rune_kit::{
    Button, ButtonVariant, Checkbox, CheckboxColors, ControlSize, Kit, Markdown, SortableGroup, SortableItem,
    SortableList, SortableMove, TextInput,
};
use sidestack_core::Facts;
use sidestack_core::todo::{Section, Ticket};
use sidestack_core::turns::State;

use crate::branches;
use crate::sidebar::icon_button;
use crate::state::{App, Tab};
use crate::view::{BIN, LISTS, page_key, small};

/// The field for a new ticket, and the lists once there are any.
pub fn view(s: &App, facts: &Facts, k: &Kit) -> El {
    let tickets = facts.plans.iter().find_map(|plan| plan.tickets.as_ref());
    let below = match tickets {
        Some(tickets) => lists(s, tickets, page_key(s, facts, &Tab::Plan), k),
        None => small("Tickets are done from top to bottom. The first one creates the list in TODO.md.", k),
    };
    let top = col().w_full().gap(18.0).children(start(s, k)).children(branches::view(s, k));
    top.child(field(s, k)).child(below.key("ticket-lists"))
}

/// `page` is the key of what they scroll with.
fn lists(s: &App, tickets: &[Ticket], page: String, k: &Kit) -> El {
    let shown = s.shown_tickets();
    let boxes = boxes(k);
    let group = |section: Section, empty: &str| {
        let items = shown.iter().filter(|(_, t)| t.section == section).map(|(id, t)| match s.is_deleted(t) {
            true => deleted(id, t, k),
            false => item(id, t, k, &boxes),
        });
        SortableGroup::new(section.title(), section.title())
            .header(header(tickets, section, k))
            .empty_placeholder(small(empty, k).py(6.0))
            .items(items)
    };
    let lists = SortableList::<App>::new(LISTS)
        .label("Tickets")
        .gap(2.0)
        .group_gap(22.0)
        .scroll_viewport_key(page)
        .state(&s.planning.sorting, |s: &mut App| &mut s.planning.sorting)
        .group(group(Section::Next, "Nothing is next. Add a ticket, or drag one here."))
        .group(group(Section::New, "Tasks that agents find go here, until you move them to Next."))
        .on_move(put_where_dropped);
    col().w_full().child(lists.build(k))
}

/// The title of a list, and how many of its tickets are done.
fn header(tickets: &[Ticket], section: Section, k: &Kit) -> El {
    let own = || tickets.iter().filter(|t| t.section == section);
    let done = own().filter(|t| t.done).count();
    let title = text(section.title()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    let progress = (done > 0).then(|| small(&format!("{done} of {} done", own().count()), k));
    row().w_full().items_center().gap(10.0).pb(4.0).child(title).children(progress)
}

fn put_where_dropped(s: &mut App, moved: SortableMove) {
    let to = match moved.to_group.as_deref() {
        Some(group) if group == Section::New.title() => Section::New,
        _ => Section::Next,
    };
    s.move_ticket(&moved.item_id, to, moved.to_index);
}

/// The kit for checkboxes: its own border is hardly visible in the dark.
pub fn boxes(k: &Kit) -> Kit {
    let mut boxes = k.clone();
    boxes.metrics.checkbox =
        Some(CheckboxColors { unchecked_border: Some(k.c.text_faint), ..CheckboxColors::kit(k) });
    boxes
}

fn field(s: &App, k: &Kit) -> El {
    add_field(s, "New ticket", "Add a ticket", k)
}

/// The field for a new ticket or idea.
pub fn add_field(s: &App, label: &str, placeholder: &str, k: &Kit) -> El {
    TextInput::new(&s.planning.ticket)
        .label(label)
        .placeholder(placeholder)
        .width(None)
        .on_edit(|s: &mut App| &mut s.planning.ticket)
        .on_submit(|s: &mut App, _: &mut Tx| s.add_ticket())
        .on_focus_change(|s: &mut App, focused: bool, _: &mut Tx| s.planning.typing = focused)
        .build(k)
        .key("new-ticket")
}

/// Has an agent do the next ticket. Where it can't have a folder of its own, not while one works in the project: they would
/// get in each other's way.
fn start(s: &App, k: &Kit) -> Option<El> {
    let (_, tool) = s.next_ticket()?;
    let mut working = s.agents_here().filter(|_| !s.can_branch());
    let working = working.find(|agent| agent.state == State::Working);
    let button = Button::new("Start next ticket")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .disabled(working.is_some())
        .on_press(App::start_ticket)
        .build(k)
        .key("start-ticket");
    let which = next_one(s);
    let name = tool.label();
    let note = match working {
        Some(agent) => format!("{} is still working in this project.", agent.tool.label()),
        None if s.can_branch() => {
            format!("{name} does {which}, on a branch of its own. Others can work meanwhile.")
        }
        None => format!("Opens {name}, which does {which} and stops."),
    };
    Some(row().w_full().items_center().gap(10.0).child(button).child(small(&note, k).shrink()))
}

/// Which ticket an agent would do.
fn next_one(s: &App) -> &'static str {
    let mut open = s.tickets().filter(|t| t.section == Section::Next && !t.done);
    match open.find_map(|t| s.is_under_way(t).then_some(true).or(t.is_waiting().then_some(false))) {
        Some(true) => "the first ticket that nobody is at",
        Some(false) => "the first ticket that isn't waiting for you",
        None => "the first ticket",
    }
}

fn item(id: &str, ticket: &Ticket, k: &Kit, boxes: &Kit) -> SortableItem {
    let note = "Waiting for you. Edit the file and add a line “Answer: …” below the question.";
    let note = ticket.is_waiting().then(|| small(note, k).color(k.c.warning.fg));
    let mut line = line(id, ticket, note, k, boxes);
    if ticket.section == Section::New && !ticket.done {
        let id = id.to_owned();
        let accept = Button::new("To Next")
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press({
                let id = id.clone();
                move |s: &mut App| s.move_ticket(&id, Section::Next, usize::MAX)
            })
            .build(k);
        line = line.child(accept.key(format!("accept-{id}")));
    }
    line = line.child(delete(id, ticket, "Delete ticket", k));
    SortableItem::new(id, ticket.title.as_str(), line).draggable(!ticket.done)
}

/// The button that deletes a ticket or idea.
pub fn delete(id: &str, ticket: &Ticket, label: &str, k: &Kit) -> El {
    let ticket = ticket.clone();
    let press = move |s: &mut App| s.delete_ticket(ticket.clone());
    icon_button(&BIN, label, press, k).key(format!("delete-{id}"))
}

/// Takes the place of a deleted ticket or idea, and offers to put it back.
pub fn deleted(id: &str, ticket: &Ticket, k: &Kit) -> SortableItem {
    let undo = Button::new("Undo").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let undo = undo.on_press(App::restore_ticket).build(k).key("undo-delete");
    let note = format!("Deleted “{}”.", ticket.title);
    let line = row().w_full().items_center().gap(10.0).px(6.0).py(6.0);
    let line = line.child(small(&note, k).shrink()).child(undo);
    SortableItem::new(id, note, line).draggable(false)
}

/// The checkbox and the words of a ticket or idea with a note below, and room for buttons behind them.
pub fn line(id: &str, ticket: &Ticket, note: Option<El>, k: &Kit, boxes: &Kit) -> El {
    let toggle = {
        let ticket = ticket.clone();
        move |s: &mut App| s.tick_ticket(ticket.clone())
    };
    let tick = Checkbox::new(ticket.done).label(ticket.title.as_str()).hide_label().on_toggle(toggle);
    // Not selectable: the text is what the ticket is dragged by.
    let words = |text: &str| Markdown::new(text).selectable(false).build(k);
    let mut content = col().grow(1.0).min_w(0.0).gap(4.0);
    if ticket.done {
        content = content.child(words(&format!("~~{}~~", ticket.title))).opacity(0.6);
    } else {
        content = content.child(words(&ticket.title));
        if !ticket.details.is_empty() {
            content = content.child(words(&ticket.details).opacity(0.7));
        }
    }
    let line = row().w_full().items_start().gap(10.0).px(6.0).py(6.0);
    line.child(tick.build(boxes).pt(3.0).key(format!("tick-{id}"))).child(content.children(note))
}
