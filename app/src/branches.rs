//! What is under way on branches of its own, in the Plan tab.

use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe;
use sidestack_core::worktrees::Worktree;

use crate::sidebar::{icon_button, mark_of};
use crate::state::App;
use crate::view::{BIN, section, small};

/// Each folder that was made for a branch, with the way to its agent. `None` without any.
pub fn view(s: &App, k: &Kit) -> Option<El> {
    let rows: Vec<El> = s.worktrees().iter().map(|tree| item(s, tree, k)).collect();
    (!rows.is_empty()).then(|| section("On branches of their own", rows, k).key("branches"))
}

fn item(s: &App, tree: &Worktree, k: &Kit) -> El {
    let agent = s.agent_at(tree);
    let title = text(describe::name_of_worktree(tree)).font(k.ty.body).color(k.c.text_base).wrap();
    let about = small(&describe::worktree(tree, agent, s.now), k);
    let words = col().grow(1.0).min_w(0.0).gap(2.0).child(title).child(about);
    let line = row().w_full().items_center().gap(10.0).px(6.0).py(4.0).key(format!("branch-{}", tree.name));
    let line = line.child(words).children(agent.and_then(|agent| mark_of(agent, s.now, k)));
    line.child(go_on(s, tree, k)).children(agent.is_none().then(|| remove(tree, k)))
}

fn go_on(s: &App, tree: &Worktree, k: &Kit) -> El {
    let label = match (s.agent_at(tree), s.session_at(tree)) {
        (Some(agent), _) => format!("Go to {}", agent.tool.label()),
        (None, Some(_)) => "Continue".into(),
        (None, None) => "Open terminal".into(),
    };
    let name = tree.name.clone();
    let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    button.on_press(move |s: &mut App| s.go_on_at(&name)).build(k).key(format!("go-on-{}", tree.name))
}

fn remove(tree: &Worktree, k: &Kit) -> El {
    let name = tree.name.clone();
    let help = match tree.branch {
        Some(_) => "Delete the folder. Its branch stays, unless the main branch has all of it.",
        None => "Delete the folder.",
    };
    icon_button(&BIN, help, move |s: &mut App| s.remove_worktree(&name), k)
        .key(format!("remove-{}", tree.name))
}
