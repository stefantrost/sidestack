//! The weekly reminder of projects left hanging: when it is due and what it says.
//! Works from facts alone, so nothing is sent anywhere.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::civil::Weekday;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::config::Reminder;
use crate::describe::{ago, name, risks};
use crate::facts::{Facts, Status};
use crate::project::Project;
use crate::store;

const PROJECTS: usize = 3;
/// A project touched more recently than this isn't left hanging.
const QUIET_DAYS: i64 = 7;

/// What was sent so far.
#[derive(Default, Serialize, Deserialize)]
pub struct Log {
    /// The last reminder, or when reminders were last set up.
    last: Option<Timestamp>,
    /// When each project was last named, by key.
    named: BTreeMap<String, Timestamp>,
}

pub struct Message {
    pub title: String,
    pub body: String,
    /// Key of the first project named.
    pub project: String,
}

impl Log {
    pub fn load(data: &Path) -> Result<Log> {
        Ok(store::read(&file(data))?.unwrap_or_default())
    }

    pub fn save(&self, data: &Path) -> Result<()> {
        store::write(&file(data), self)
    }

    /// Counts from `now` on, so that a new day or time doesn't make a past one look missed.
    pub fn restart(&mut self, now: Timestamp) {
        self.last = Some(now);
    }

    pub fn is_new(&self) -> bool {
        self.last.is_none()
    }

    pub fn record<'a>(&mut self, projects: impl IntoIterator<Item = &'a Project>, now: Timestamp) {
        self.last = Some(now);
        self.named.extend(projects.into_iter().map(|p| (p.key(), now)));
    }
}

fn file(data: &Path) -> PathBuf {
    data.join("reminder.json")
}

/// Whether the latest scheduled time has passed without a reminder. However many weeks were
/// missed, one reminder makes up for them.
pub fn is_due(reminder: &Reminder, log: &Log, now: &ZonedDateTime) -> Result<bool> {
    let Some(last) = log.last.filter(|_| reminder.enabled) else { return Ok(false) };
    let days = i64::from(now.weekday().since(Weekday::from(reminder.day)));
    let mut scheduled = now.checked_sub(days.days())?.with().time(reminder.time).build()?;
    if scheduled > *now {
        scheduled = scheduled.checked_sub(7.days())?;
    }
    Ok(scheduled.timestamp() > last)
}

/// Up to three projects with unfinished work that nobody touched for a week. Those not named for
/// the longest time come first, so that every project gets its turn, then the most recent.
pub fn choose<'a, F: Borrow<Facts>>(all: &'a [F], log: &Log, now: Timestamp) -> Vec<&'a Facts> {
    let mut hanging: Vec<&Facts> = all.iter().map(Borrow::borrow).filter(|f| is_hanging(f, now)).collect();
    // `all` is sorted by activity, and sorting keeps that order among equals.
    hanging.sort_by_key(|f| log.named.get(&f.project.key()).copied());
    hanging.truncate(PROJECTS);
    hanging
}

fn is_hanging(facts: &Facts, now: Timestamp) -> bool {
    let quiet = facts.last_activity.is_some_and(|t| now.as_second() - t.as_second() >= QUIET_DAYS * 86_400);
    let planned = facts.plans.iter().any(|p| !p.frozen && p.open > 0);
    quiet && !matches!(facts.status, Status::Empty | Status::Gone) && (planned || !risks(facts).is_empty())
}

/// `None` when nothing is left hanging.
pub fn message<F: Borrow<Facts>>(chosen: &[&Facts], all: &[F], now: Timestamp) -> Option<Message> {
    let first = chosen.first()?;
    let lines: Vec<String> = chosen
        .iter()
        .map(|facts| {
            let mut about = vec![ago(facts.last_activity, now)];
            about.extend(risks(facts));
            format!("{}: {}", name(facts, all), about.join(", "))
        })
        .collect();
    let title = match chosen.len() {
        1 => "1 project left hanging".to_owned(),
        n => format!("{n} projects left hanging"),
    };
    Some(Message { title, body: lines.join("\n"), project: first.project.key() })
}
