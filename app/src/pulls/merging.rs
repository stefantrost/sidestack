//! The buttons that approve and merge a pull request, and what stands in the way of that.

use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::pulls as words;
use sidestack_core::github::merging::Merging;
use sidestack_core::github::pulls::State;

use crate::state::{App, OpenedPull, Step};
use crate::view::{paragraph, small};

/// `None` when it is closed, or the user can't do anything there.
fn ways(opened: &OpenedPull) -> Option<&Merging> {
    let can_write = opened.read.as_ref()?.as_ref().ok()?.can_comment;
    opened.ways().filter(|_| can_write && opened.about.state == State::Open)
}

/// Those that fit how it stands.
pub fn buttons(opened: &OpenedPull, k: &Kit) -> Vec<El> {
    let Some(merging) = ways(opened) else { return Vec::new() };
    let is_busy = !opened.is_idle();
    let approve = merging.approval.is_open().then(|| {
        let label = if opened.step == Step::Approving { "Approving…" } else { "Approve" };
        let approve = button(label, ButtonVariant::Outline).disabled(is_busy);
        let approve = approve.on_press(App::approve_pull).build(k).key("approve-pull");
        approve.help(
            "Others see it on GitHub at once, in your name. An agent can merge it then, when you tell it to",
        )
    });
    let merge = button("Merge…", ButtonVariant::Contrast)
        .disabled(merging.obstacle.is_some() || opened.step != Step::None)
        .on_press(|s: &mut App| s.ask_to_merge(true))
        .build(k)
        .key("ask-to-merge");
    approve.into_iter().chain([merge]).collect()
}

/// Whether to merge it, after a click on the button for that.
pub fn question(opened: &OpenedPull, k: &Kit) -> Option<El> {
    let merging = ways(opened).filter(|_| matches!(opened.step, Step::Asked | Step::Merging))?;
    let is_busy = !opened.is_idle();
    let what = words::merging(&opened.about, merging, opened.approves());
    let what = paragraph(&what, k.c.text_base, k).grow(1.0).min_w(0.0);
    let cancel = button("Cancel", ButtonVariant::Ghost).disabled(is_busy);
    let cancel = cancel.on_press(|s: &mut App| s.ask_to_merge(false)).build(k).key("cancel-merge");
    let merge = button(if is_busy { "Merging…" } else { "Merge" }, ButtonVariant::Contrast).disabled(is_busy);
    let merge = merge.on_press(App::merge_pull).build(k).key("merge-pull");
    let line = row().w_full().items_center().gap(12.0).child(what).child(cancel).child(merge);
    let card = col().w_full().padding(12.0).radius(8.0).fill(k.c.layer_01).border(1.0, k.c.border_weak);
    Some(card.key("merge-question").child(line))
}

/// What the user has said about it, and why it can't be merged.
pub fn notes(opened: &OpenedPull, k: &Kit) -> Vec<El> {
    let unknown = match &opened.merging {
        Some(Err(why)) if opened.about.state == State::Open => {
            Some(format!("Can't find out whether it can be merged: {why}"))
        }
        _ => None,
    };
    let said = ways(opened).and_then(|merging| words::approval(merging.approval)).map(String::from);
    let obstacle = ways(opened).and_then(|merging| merging.obstacle);
    let obstacle = obstacle.and_then(|obstacle| words::obstacle(obstacle, &opened.about));
    [unknown, said, obstacle].into_iter().flatten().map(|line| small(&line, k)).collect()
}

fn button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small)
}
