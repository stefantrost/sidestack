//! What the app does outside its windows. Tests replace it.

use std::io;
use std::path::Path;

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

/// The first one asks the user for permission.
fn notify(message: &Message) {
    let note = Notification::new("weekly-reminder", message.title.as_str())
        .body(message.body.as_str())
        .info(PROJECT, message.project.as_str());
    rune_notify::post(&note);
}
