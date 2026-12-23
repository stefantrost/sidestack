//! Facts in words, shared by the command and the window.

use std::borrow::Borrow;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::agents::{Agent, State};
use crate::docs::Plan;
use crate::facts::{Facts, Status};
use crate::git::{Commit, Git};
use crate::sessions::{Session, Tool};

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Claude => "Claude Code",
            Tool::Omp => "omp",
            Tool::Pi => "pi",
            Tool::Opencode => "opencode",
            Tool::Hermes => "Hermes",
        }
    }
}

/// The agent's tool, to use within a sentence.
pub fn agent_name(agent: &Agent) -> &'static str {
    agent.tool.map_or("the agent", Tool::label)
}

/// A sentence about a running agent.
pub fn running(agent: &Agent, now: Timestamp) -> String {
    let name = agent.tool.map_or("An agent", Tool::label);
    let when = agent.since.map(|since| ago(Some(since), now));
    match (agent.state, when) {
        (State::Waiting | State::Asked, _) => format!("{name} is waiting for you."),
        (State::Working, _) => format!("{name} is working."),
        (State::Failed, Some(when)) => format!("{name} stopped with an error {when}."),
        (State::Failed, None) => format!("{name} stopped with an error."),
        (State::Done, Some(when)) => format!("{name} finished {when}."),
        (State::Done, None) => format!("{name} has finished."),
        (State::Idle, Some(when)) => format!("{name} is open, last active {when}."),
        (State::Idle, None) | (State::Unknown, _) => format!("{name} is open."),
    }
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Active => "active",
            Status::Cooling => "cooling",
            Status::Dormant => "dormant",
            Status::Empty => "empty",
            Status::Gone => "gone",
        }
    }
}

pub fn ago(time: Option<Timestamp>, now: Timestamp) -> String {
    let Some(time) = time else { return "never".into() };
    let minutes = (now.as_second() - time.as_second()).max(0) / 60;
    let (count, unit) = match minutes {
        0..60 => return "just now".into(),
        60..1440 => (minutes / 60, "hour"),
        1440..86_400 => (minutes / 1440, "day"),
        _ => (minutes / 43_200, "month"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// The project's name, with its group when another project in `all` has the same name.
pub fn name<F: Borrow<Facts>>(facts: &Facts, all: &[F]) -> String {
    let same = |other: &&F| (*other).borrow().project.name == facts.project.name;
    if all.iter().filter(same).count() > 1 { facts.project.key() } else { facts.project.name.clone() }
}

/// Where work could get lost, in a few words each.
pub fn risks(facts: &Facts) -> Vec<String> {
    if !facts.problems.is_empty() {
        return vec!["can't read everything".into()];
    }
    let Some(git) = &facts.git else {
        return match facts.status {
            Status::Empty | Status::Gone => Vec::new(),
            _ => vec!["no git".into()],
        };
    };
    let mut risks = Vec::new();
    if !git.has_remote {
        risks.push("no remote".into());
    } else if git.unpushed > 0 {
        risks.push(format!("{} unpushed", git.unpushed));
    }
    if !git.changed.is_empty() {
        risks.push(format!("{} changed", git.changed.len()));
    }
    if git.stashes > 0 {
        risks.push(format!("{} stashed", git.stashes));
    }
    risks
}

/// The project's folder and repository, one sentence per line.
pub fn state(facts: &Facts) -> Vec<String> {
    let mut lines = Vec::new();
    match (&facts.git, facts.status) {
        (Some(git), _) => lines.push(repository(git)),
        (None, Status::Gone) => lines.push("The folder no longer exists.".into()),
        (None, Status::Empty) => lines.push("The folder is empty.".into()),
        (None, _) if facts.problems.is_empty() => lines.push("Not under git.".into()),
        (None, _) => {}
    }
    lines.extend(facts.problems.iter().map(|p| format!("Problem: {p}")));
    lines.extend(
        facts
            .plans
            .iter()
            .filter(|p| p.frozen)
            .map(|p| format!("{} is frozen. Its {} open items may be out of date.", p.path, p.open)),
    );
    lines
}

fn repository(git: &Git) -> String {
    let mut parts = vec![match &git.branch {
        Some(branch) => format!("On {branch}"),
        None => "Detached HEAD".into(),
    }];
    parts.push(match git.changed.len() {
        0 => "nothing uncommitted".into(),
        1 => "1 changed file".into(),
        n => format!("{n} changed files"),
    });
    if git.stashes > 0 {
        parts.push(format!("{} stashed", git.stashes));
    }
    if git.branches > 1 {
        parts.push(format!("{} branches", git.branches));
    }
    parts.push(match (git.has_remote, git.unpushed) {
        (false, _) => "no remote".into(),
        (true, 0) => "everything pushed as of the last fetch".into(),
        (true, 1) => "1 commit not on a remote as of the last fetch".into(),
        (true, n) => format!("{n} commits not on a remote as of the last fetch"),
    });
    if git.behind > 0 {
        parts.push(format!("{} behind {}", git.behind, git.upstream.as_deref().unwrap_or("upstream")));
    }
    parts.join(", ") + "."
}

/// When a plan last changed, which tells whether it still holds.
pub fn age(plan: &Plan, now: Timestamp) -> Option<String> {
    let changed = format!("Last changed {}", ago(Some(plan.changed?), now));
    Some(match plan.commits_since {
        None | Some(0) => changed + ".",
        Some(1) => changed + ", 1 commit since.",
        Some(n) => format!("{changed}, {n} commits since."),
    })
}

/// Titled lists of commits, sessions and plans, for when there is no summary.
pub fn history(facts: &Facts, now: Timestamp) -> Vec<(&'static str, Vec<String>)> {
    let commits = facts.git.iter().flat_map(|g| &g.commits).take(5);
    let commits = commits.map(|c| format!("{} ({})", c.subject, ago(Some(c.time), now))).collect();
    let sessions = facts.sessions.iter().take(3);
    let sessions = sessions
        .map(|s| format!("{} ({})", s.base_title().unwrap_or("untitled"), ago(Some(s.ended), now)))
        .collect();
    let plans = facts.plans.iter().filter(|p| !p.frozen);
    let plans = plans
        .map(|p| if p.open > 0 { format!("{} ({} open)", p.path, p.open) } else { p.path.clone() })
        .collect();
    let mut lists: Vec<(_, Vec<String>)> =
        vec![("Latest commits", commits), ("Latest sessions", sessions), ("Plans", plans)];
    lists.retain(|(_, lines)| !lines.is_empty());
    lists
}

#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    Session(&'a Session),
    Commit(&'a Commit),
}

/// Sessions and commits by how long ago they were, newest first. Sessions lead each group: a day may
/// have dozens of commits.
pub fn timeline(facts: &Facts, now: Timestamp) -> Vec<(String, Vec<Event<'_>>)> {
    let sessions = facts.sessions.iter().map(|s| (s.ended, Event::Session(s)));
    let commits = facts.git.iter().flat_map(|g| &g.commits).map(|c| (c.time, Event::Commit(c)));
    let mut events: Vec<_> = sessions.chain(commits).collect();
    events.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    let day = |time: Timestamp| {
        if now.as_second() - time.as_second() < 86_400 {
            "Last 24 hours".to_owned()
        } else {
            ago(Some(time), now)
        }
    };
    let mut days: Vec<(String, Vec<Event>)> = Vec::new();
    for (time, event) in events {
        let day = day(time);
        match days.last_mut() {
            Some((last, events)) if *last == day => events.push(event),
            _ => days.push((day, vec![event])),
        }
    }
    for (_, events) in &mut days {
        events.sort_by_key(|event| matches!(event, Event::Commit(_)));
    }
    days
}

/// `text` led by its date unless it names one, so that old news doesn't read as current.
pub fn dated(as_of: Option<Timestamp>, text: &str) -> String {
    let is_date = |word: &str| {
        let word = word.trim_matches(|c: char| !c.is_ascii_digit());
        let fits = |(i, c): (usize, char)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() };
        word.len() == 10 && word.char_indices().all(fits)
    };
    match as_of {
        Some(time) if !text.split_whitespace().any(is_date) => {
            let day = time.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d");
            format!("As of {day}: {text}")
        }
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_added_only_when_the_text_has_none() {
        let time: Timestamp = "2026-01-02T12:00:00Z".parse().unwrap();
        assert_eq!(
            dated(Some(time), "It ran 1234567890 times."),
            "As of 2026-01-02: It ran 1234567890 times."
        );
        assert_eq!(dated(Some(time), "Ran on 2026-01-01, then stopped."), "Ran on 2026-01-01, then stopped.");
        assert_eq!(dated(None, "Ship it."), "Ship it.");
    }
}
