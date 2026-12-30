//! Fields for comments on a pull request, and the buttons that lead to them.

use rune::{El, Tx, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextArea};
use sidestack_core::describe::pulls as words;
use sidestack_core::github::pulls::Thread;
use sidestack_core::github::writing::Place;

use crate::state::{App, Draft, OpenedPull};
use crate::view::{paragraph, small};

/// A comment that isn't sent yet.
pub fn field(draft: &Draft, k: &Kit) -> El {
    let place = match &draft.place {
        Place::Lines(lines) => Some(small(&words::lines(lines), k)),
        Place::Thread { .. } | Place::Whole => None,
    };
    let problem = draft.problem.as_ref().map(|problem| {
        let key = format!("problem-{}", draft.id);
        paragraph(&format!("It wasn't sent: {problem}"), k.c.danger.fg, k).key(key)
    });
    let field = col().w_full().gap(8.0).key(draft.key());
    field.children(place).child(text(draft, k)).children(problem).child(ways_out(draft, k))
}

fn text(draft: &Draft, k: &Kit) -> El {
    let id = draft.id;
    TextArea::new(&draft.text)
        .label("Comment")
        .placeholder("Write a comment. Markdown works.")
        .width(None)
        // It never scrolls itself, as the wheel moves the page.
        .auto_grow(3, 1000)
        .return_inserts_newline(true)
        .on_edit_opt(move |s: &mut App| s.draft(id).map(|draft| &mut draft.text))
        .on_focus_change(move |s: &mut App, focused: bool, _: &mut Tx| {
            if let Some(draft) = s.draft(id) {
                draft.is_typing = focused;
            }
        })
        .build(k)
        .key(format!("write-{id}"))
}

/// The buttons that send a comment or drop it.
fn ways_out(draft: &Draft, k: &Kit) -> El {
    let id = draft.id;
    let send = if draft.is_sending { "Sending…" } else { "Send" };
    let send = button(send, ButtonVariant::Contrast)
        .disabled(draft.is_sending || draft.text.text.trim().is_empty())
        .on_press(move |s: &mut App| s.send_draft(id))
        .build(k)
        .help("Others see it on GitHub at once, in your name");
    let cancel = button("Discard", ButtonVariant::Ghost)
        .disabled(draft.is_sending)
        .on_press(move |s: &mut App| s.drop_draft(id))
        .build(k);
    let buttons = row().w_full().justify_end().gap(8.0);
    buttons.child(cancel.key(format!("discard-{id}"))).child(send.key(format!("send-{id}")))
}

/// What can be done with a thread: a field for an answer that was begun, or else the buttons.
pub fn below_thread(s: &App, opened: &OpenedPull, thread: &Thread, k: &Kit) -> Option<El> {
    if let Some(draft) = s.drafts().iter().find(|draft| draft.answers(&thread.id)) {
        return Some(field(draft, k));
    }
    let can_comment = opened.read.as_ref()?.as_ref().ok()?.can_comment;
    let first = thread.comments().first().and_then(|comment| comment.id.clone()).filter(|_| can_comment);
    let answer = first.map(|first| {
        let place = Place::Thread { id: thread.id.clone(), first };
        let answer = button("Answer", ButtonVariant::Outline);
        let answer = answer.on_press(move |s: &mut App, tx: &mut Tx| s.write(place.clone(), tx)).build(k);
        answer.key(format!("answer-{}", thread.id))
    });
    let resolve = can_comment.then(|| resolve(opened, thread, k)).flatten();
    let has_any = answer.is_some() || resolve.is_some();
    has_any.then(|| row().gap(8.0).children(answer).children(resolve))
}

fn resolve(opened: &OpenedPull, thread: &Thread, k: &Kit) -> Option<El> {
    let is_resolved = thread.is_resolved;
    let (label, can) = match is_resolved {
        true => ("Open again", thread.can_reopen),
        false => ("Resolve", thread.can_resolve),
    };
    let id = thread.id.clone();
    let change = button(label, ButtonVariant::GhostMuted).disabled(opened.resolving.contains(&id));
    let change = change.on_press(move |s: &mut App| s.resolve_thread(&id, !is_resolved)).build(k);
    can.then(|| change.key(format!("resolve-{}", thread.id)))
}

/// A comment on the pull request as a whole.
pub fn whole(s: &App, can_comment: bool, k: &Kit) -> Option<El> {
    if let Some(draft) = s.drafts().iter().find(|draft| draft.place == Place::Whole) {
        return Some(field(draft, k));
    }
    let begin = button("Write a comment", ButtonVariant::Outline);
    let begin =
        begin.on_press(|s: &mut App, tx: &mut Tx| s.write(Place::Whole, tx)).build(k).key("comment-whole");
    can_comment.then(|| row().child(begin))
}

/// Why there is no way to comment, with the way to change that.
pub fn why_not(s: &App, k: &Kit) -> Option<El> {
    let connection = s.github.connection.as_ref()?;
    let page = connection.repositories.clone();
    let choose = button("Choose repositories…", ButtonVariant::Outline);
    let choose = choose.on_press(move |s: &mut App| s.browse_to(page.clone())).build(k);
    let why = small(&words::cannot_comment(&connection.app), k).grow(1.0).min_w(0.0);
    let line = row().w_full().items_center().gap(12.0).key("cannot-comment").child(why);
    Some(line.child(choose.key("choose-repositories")))
}

fn button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small)
}
