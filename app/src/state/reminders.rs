//! The weekly reminder: when it is due, and sending it.

use std::thread;
use std::time::Duration;

use jiff::{Timestamp, ZonedDateTime};
use sidestack_core::reminder;

use super::news::Setting;
use super::{App, News};

/// How often to check whether the weekly reminder is due.
const TICK: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Remind {
    Due,
    Asked,
}

impl App {
    pub fn can_notify(&self) -> bool {
        self.outside.notify.is_some()
    }

    pub(super) fn check_notifications(&self) {
        let outbox = self.mail.outbox.clone();
        rune_notify::permission(move |permission| {
            outbox.send(News::Setting(Setting::Notifications(permission)));
        });
    }

    pub(super) fn restart_reminders(&mut self) {
        self.reminders.restart(Timestamp::now());
        self.save_reminders();
    }

    fn save_reminders(&mut self) {
        if let Some(sidestack) = &self.sidestack
            && let Err(e) = self.reminders.save(sidestack.data())
        {
            self.error = Some(format!("Can't note that a reminder was sent: {e:#}"));
        }
    }

    /// Ticks until the app ends.
    pub(super) fn watch_time(&mut self) {
        let outbox = self.mail.outbox.clone();
        let ticks = move || {
            while outbox.send(News::Tick) {
                thread::sleep(TICK);
            }
        };
        if let Err(e) = thread::Builder::new().name("reminder clock".into()).spawn(ticks) {
            self.error = Some(format!("Reminders are off: {e}"));
        }
    }

    pub fn remind_now(&mut self) {
        self.reminder_answer = None;
        self.remind = Some(Remind::Asked);
        self.scan();
    }

    pub fn tick(&mut self, now: &ZonedDateTime) {
        let Some(config) = self.config() else { return };
        match reminder::is_due(&config.reminder, &self.reminders, now) {
            Ok(true) if self.remind.is_none() => {
                self.remind = Some(Remind::Due);
                self.scan();
            }
            Ok(_) => {}
            Err(e) => self.error = Some(format!("Can't tell when the next reminder is due: {e:#}")),
        }
    }

    /// Sends the reminder that was waiting for current facts.
    pub(super) fn send_reminder(&mut self) {
        let (Some(why), Some(notify), Some(all)) = (self.remind.take(), self.outside.notify, &self.projects)
        else {
            return;
        };
        let chosen = reminder::choose(all, &self.reminders, self.now);
        let message = reminder::message(&chosen, all, self.now);
        if let Some(message) = &message {
            notify(message);
        }
        if why == Remind::Asked {
            // Doesn't count: the weekly one still comes, with the same projects.
            self.reminder_answer = Some(match message {
                Some(_) => "Sent. If nothing appears, check notifications in System Settings.".into(),
                None => "Nothing is left hanging right now.".into(),
            });
            self.check_notifications();
        } else {
            self.reminders.record(chosen.iter().map(|f| &f.project), self.now);
            self.save_reminders();
        }
    }
}
