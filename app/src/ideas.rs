//! The page with the user's ideas for projects: a list to sort, with a way to start each one.

use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, SortableGroup, SortableItem, SortableList, SortableMove,
    TextArea, TextInput,
};
use sidestack_core::todo::{Section, Ticket};

use crate::state::App;
use crate::view::{WIDTH, paragraph, small, viewport};
use crate::{terminal, tickets};

const PAGE: &str = "page/ideas";

/// An idea while its words are changed.
pub struct Editing {
    /// Which of those on screen it is.
    pub id: String,
    pub idea: Ticket,
    pub title: TextEdit,
    pub description: TextEdit,
}

/// `top` stays in place while the list is scrolled.
pub fn page(s: &App, top: El, k: &Kit) -> El {
    let edits = s.edits_ideas();
    let (hint, label, press): (_, _, fn(&mut App)) = match edits {
        true => ("Quit nvim to get back to the list.", "Show the list", App::list_ideas),
        false => ("What you might build one day, your favorites first.", "Edit in nvim", App::edit_ideas),
    };
    let about = col().grow(1.0).min_w(0.0).gap(6.0);
    let about = about.child(small(&s.ideas_file(), k).selectable(true));
    let about = about.child(paragraph(hint, k.c.text_muted, k));
    let switch = button(label, ButtonVariant::Outline).on_press(press).build(k).key("edit-ideas");
    let about = row().w_full().items_center().gap(10.0).child(about).child(switch);
    let top = top.child(about.key("about"));
    if edits {
        return col().key("ideas-file").w_full().h_full().child(top.pb(12.0)).child(terminal::view(s));
    }
    let top = top.child(add(s, k));
    let content = viewport(PAGE.into()).child(col().w_full().max_w(WIDTH).padding(24.0).child(list(s, k)));
    let content = col().w_full().grow(1.0).min_h(0.0).child(k.scroll_bar(content));
    col().key("ideas-page").w_full().h_full().child(top).child(content)
}

/// The field for a new idea. Once something is in it, there is room for a description.
fn add(s: &App, k: &Kit) -> El {
    let fields = col().w_full().gap(8.0).child(tickets::add_field(s, "New idea", "Add an idea", k));
    if s.planning.ticket.text.trim().is_empty() && s.planning.description.text.is_empty() {
        return fields;
    }
    let description = TextArea::new(&s.planning.description)
        .label("Description")
        .placeholder("Description, if you like")
        .width(None)
        .auto_grow(3, 12)
        .return_inserts_newline(true)
        .on_edit(|s: &mut App| &mut s.planning.description)
        .build(k)
        .key("new-description");
    let add = button("Add idea", ButtonVariant::Contrast)
        .disabled(s.planning.ticket.text.trim().is_empty())
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.add_ticket();
            tx.focus("new-ticket", false);
        })
        .build(k)
        .key("add-idea");
    fields.child(description).child(row().w_full().justify_end().child(add))
}

fn button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small)
}

fn list(s: &App, k: &Kit) -> El {
    let boxes = tickets::boxes(k);
    let items = s.shown_tickets().into_iter().map(|(id, idea)| match &s.planning.editing {
        Some(editing) if editing.id == id => {
            SortableItem::new(id, idea.title.as_str(), form(editing, k)).draggable(false)
        }
        _ if s.is_deleted(idea) => tickets::deleted(&id, idea, k),
        _ => item(&id, idea, k, &boxes),
    });
    let empty = "No ideas yet. A few words are enough: a description can come later.";
    let title = Section::Ideas.title();
    // The page's title says it already.
    let group = SortableGroup::new(title, title).header(el()).empty_placeholder(small(empty, k).py(6.0));
    SortableList::<App>::new(tickets::LISTS)
        .label(title)
        .gap(2.0)
        .scroll_viewport_key(PAGE)
        .state(&s.planning.sorting, |s: &mut App| &mut s.planning.sorting)
        .group(group.items(items))
        .on_move(|s: &mut App, moved: SortableMove| {
            s.move_ticket(&moved.item_id, Section::Ideas, moved.to_index);
        })
        .build(k)
}

fn item(id: &str, idea: &Ticket, k: &Kit, boxes: &Kit) -> SortableItem {
    let mut line = tickets::line(id, idea, None, k, boxes);
    if !idea.done {
        let label = if idea.details.is_empty() { "Add description" } else { "Edit" };
        let edit = {
            let (id, idea) = (id.to_owned(), idea.clone());
            move |s: &mut App| s.edit_idea(id.clone(), idea.clone())
        };
        let start = {
            let idea = idea.clone();
            move |s: &mut App| s.start_idea(idea.clone())
        };
        let edit = button(label, ButtonVariant::GhostMuted).on_press(edit).build(k);
        let start = button("Start project", ButtonVariant::Outline).on_press(start).build(k);
        line = line.child(edit.key(format!("edit-{id}"))).child(start.key(format!("start-{id}")));
    }
    line = line.child(tickets::delete(id, idea, "Delete idea", k));
    SortableItem::new(id, idea.title.as_str(), line).draggable(!idea.done)
}

/// The fields for an idea's words, in its place.
fn form(editing: &Editing, k: &Kit) -> El {
    let cancel_with_escape = |s: &mut App, event: &KeyEvent, _: &mut Tx| {
        let cancel = event.key == Key::Escape;
        if cancel {
            s.planning.editing = None;
        }
        cancel
    };
    let title = TextInput::new(&editing.title)
        .label("Idea")
        .width(None)
        .on_edit_opt(|s: &mut App| s.planning.editing.as_mut().map(|editing| &mut editing.title))
        .on_submit(|s: &mut App, _: &mut Tx| s.save_idea())
        .on_key_preview(cancel_with_escape)
        .build(k)
        .key("idea-title");
    let description = TextArea::new(&editing.description)
        .label("Description")
        .placeholder("Description")
        .width(None)
        .auto_grow(3, 12)
        .return_inserts_newline(true)
        .on_edit_opt(|s: &mut App| s.planning.editing.as_mut().map(|editing| &mut editing.description))
        .on_key_preview(cancel_with_escape)
        .build(k)
        .key("idea-description");
    let cancel = button("Cancel", ButtonVariant::Ghost).on_press(|s: &mut App| s.planning.editing = None);
    let save = button("Save", ButtonVariant::Contrast)
        .disabled(editing.title.text.trim().is_empty())
        .on_press(|s: &mut App| s.save_idea());
    let buttons = row().w_full().justify_end().gap(8.0);
    let buttons = buttons.child(cancel.build(k).key("cancel-idea")).child(save.build(k).key("save-idea"));
    col().w_full().gap(8.0).px(6.0).py(8.0).child(title).child(description).child(buttons)
}
