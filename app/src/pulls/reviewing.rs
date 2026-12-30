//! The button that has an agent review a pull request, and how far that is.

use rune::{El, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant};
use sidestack_core::describe::pulls as words;
use sidestack_core::github::pulls::State;

use crate::state::{App, OpenedPull, Review};

/// `None` when nobody can write there, or no agent is installed.
pub fn button(s: &App, opened: &OpenedPull, k: &Kit) -> Option<El> {
    let can_write = opened.read.as_ref()?.as_ref().ok()?.can_comment && opened.about.state == State::Open;
    let tool = s.usual_tool().filter(|_| can_write)?;
    let (label, help) = match s.review() {
        Review::Running(agent) => (format!("Go to {}", agent.tool.label()), String::new()),
        Review::Starting => ("Starting…".into(), String::new()),
        Review::None => ("Agent review".into(), words::reviewing(&opened.about, tool)),
    };
    let is_running = matches!(s.review(), Review::Running(_));
    let is_off = s.review() == Review::Starting || opened.about.is_from_fork;
    let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let button = button.disabled(is_off && !is_running);
    let button =
        button.on_press(move |s: &mut App| if is_running { s.go_to_reviewer() } else { s.start_review() });
    let button = button.build(k).key("agent-review");
    Some(if help.is_empty() { button } else { button.help(help) })
}

/// What the agent is doing, or how it ended. Leads to it.
pub fn note(s: &App, k: &Kit) -> Option<El> {
    let note = Link::new(words::reviewer(s.reviewer()?, s.now)).variant(LinkVariant::Muted).font(k.ty.small);
    Some(row().child(note.on_press(App::go_to_reviewer).build(k).key("reviewer")))
}
