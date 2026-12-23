//! What the app does outside its windows. Tests replace it.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use rune_notify::Notification;
use sidestack_core::reminder::Message;
use sidestack_core::sessions::Tool;
use sidestack_core::terminals::ToShow;
use sidestack_core::{Agent, Sidestack, Terminal, terminals, tmux};

/// Where a click on the reminder finds the project to show.
pub const PROJECT: &str = "project";

#[derive(Clone, Copy)]
pub struct Outside {
    pub terminals: fn() -> Vec<Terminal>,
    /// The coding agents installed.
    pub tools: fn() -> Vec<Tool>,
    /// Opens a tab for a project in a folder and runs a command there.
    pub open: fn(Terminal, &str, &Path, Option<&str>) -> Result<ToShow>,
    pub agents: fn(&Sidestack) -> Result<Vec<Agent>>,
    /// What runs in tmux: session and program of each pane.
    pub programs: fn() -> Vec<(String, String)>,
    /// Shows a running agent; the terminal is for one that no terminal shows. Returns the same as `open`.
    pub go_to: fn(&Agent, Terminal) -> Result<ToShow>,
    pub browse: fn(&str) -> Result<()>,
    /// Shows a notification. `None` when this process can't, such as outside an app bundle.
    pub notify: Option<fn(&Message)>,
}

impl Outside {
    pub fn real() -> Outside {
        Outside {
            terminals: || Terminal::ALL.into_iter().filter(|t| t.is_installed()).collect(),
            tools: terminals::agents_installed,
            open: terminals::open,
            agents: Sidestack::agents,
            programs: tmux::programs,
            go_to: terminals::go_to,
            browse,
            notify: rune_notify::available().then_some(notify),
        }
    }
}

fn browse(page: &str) -> Result<()> {
    let command = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let status = Command::new(command).arg(page).status().with_context(|| format!("can't run {command}"))?;
    ensure!(status.success(), "no browser opened {page}");
    Ok(())
}

/// Replaces the reminder still in Notification Center, if any. The first one asks the user for
/// permission.
fn notify(message: &Message) {
    // With an earlier one still listed, macOS adds this one without a banner, even under a new id.
    let id = format!("reminder-{}", Timestamp::now().as_millisecond());
    let note = Notification::new(id, message.title.as_str())
        .body(message.body.as_str())
        .info(PROJECT, message.project.as_str());
    // Removing first keeps the new one safe. All our notifications are reminders.
    rune_notify::delivered(move |old| {
        let old: Vec<&str> = old.iter().map(|n| n.id.as_str()).collect();
        rune_notify::remove(&old);
        rune_notify::post(&note);
    });
}
