//! What the app does outside its windows. Tests replace it.

use std::io;
use std::path::Path;

use jiff::Timestamp;
use rune_notify::Notification;
use sidestack_core::reminder::Message;

use crate::terminal;

/// Where a click on the reminder finds the project to show.
pub const PROJECT: &str = "project";

#[derive(Clone, Copy)]
pub struct Outside {
    pub open_terminal: fn(&Path) -> io::Result<()>,
    /// Shows a notification. `None` when this process can't, such as outside an app bundle.
    pub notify: Option<fn(&Message)>,
}

impl Outside {
    pub fn real() -> Outside {
        Outside { open_terminal: terminal::open, notify: rune_notify::available().then_some(notify) }
    }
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
