//! What the app does outside its windows. Tests replace it.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use rune_notify::Notification;
use sidestack_core::reminder::Message;
use sidestack_core::tools::Tool;
use sidestack_core::{Agent, Sidestack, agents, terminals, tmux};

/// Where a click on the reminder finds the project to show.
pub const PROJECT: &str = "project";

#[derive(Clone, Copy)]
pub struct Outside {
    /// The coding agents installed.
    pub tools: fn() -> Vec<Tool>,
    /// What to tell the user about other programs that aren't.
    pub missing: fn() -> Vec<&'static str>,
    /// Where this version's `sidestack` command is, for git to run it.
    pub command: fn() -> Result<PathBuf>,
    /// Opens a folder in the tmux session of a project and runs a command there. Returns the session.
    pub open: fn(&str, &Path, Option<&str>) -> Result<String>,
    /// What to run to show a tmux session, as words.
    pub attach: fn(&str) -> Vec<String>,
    pub agents: fn(&Sidestack) -> Result<Vec<Agent>>,
    /// What runs in tmux: session and program of each pane.
    pub programs: fn() -> Vec<(String, String)>,
    /// Brings a running agent to the front of its tmux session, which it returns.
    pub go_to: fn(&Agent) -> Result<String>,
    pub browse: fn(&str) -> Result<()>,
    /// Shows a notification. `None` when this process can't, such as outside an app bundle.
    pub notify: Option<fn(&Message)>,
}

impl Outside {
    pub fn real() -> Outside {
        Outside {
            tools: terminals::agents_installed,
            missing: terminals::missing,
            command: || Ok(env::current_exe()?.with_file_name("sidestack")),
            open: tmux::open,
            attach: tmux::attach,
            agents: Sidestack::agents,
            programs: tmux::programs,
            go_to: agents::go_to,
            browse,
            notify: rune_notify::available().then_some(notify),
        }
    }
}

impl Default for Outside {
    fn default() -> Outside {
        Outside::real()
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
