//! Facts in words, shared by the command and the window.

use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};

use crate::agents::{Agent, State};
use crate::docs::Plan;
use crate::facts::{Facts, Status};
use crate::git::{COMMITS, Commit, Git};
use crate::sessions::{Period, Session, Tool, Turn};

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

/// A sentence about a running agent.
pub fn running(agent: &Agent, now: Timestamp) -> String {
    let name = agent.tool.label();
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

/// Titled lists of the latest commits and sessions, and of the plans.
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

/// A day of a project's history. Everything in it is newest first.
#[derive(Debug, Default)]
pub struct Day<'a> {
    pub date: Date,
    pub title: String,
    pub stints: Vec<Stint<'a>>,
    /// Commits for which no session was found.
    pub others: Vec<&'a Commit>,
}

/// What happened in a session on one day.
#[derive(Debug)]
pub struct Stint<'a> {
    pub session: &'a Session,
    pub commits: Vec<&'a Commit>,
    /// Whether nothing happened in it on a later day.
    pub is_latest: bool,
    /// Whether a session above it was worked in at the same time.
    is_parallel: bool,
    periods: Vec<Period>,
    hours: String,
}

impl<'a> Day<'a> {
    fn stint(&mut self, session: &'a Session) -> &mut Stint<'a> {
        let known = self.stints.iter().position(|stint| std::ptr::eq(stint.session, session));
        let at = known.unwrap_or_else(|| {
            self.stints.push(Stint {
                session,
                commits: Vec::new(),
                is_latest: false,
                is_parallel: false,
                periods: Vec::new(),
                hours: String::new(),
            });
            self.stints.len() - 1
        });
        &mut self.stints[at]
    }
}

impl Stint<'_> {
    /// The agent, and when it was at work.
    pub fn about(&self) -> String {
        let parallel = self.is_parallel.then_some("at the same time");
        let parts = [self.session.tool.label(), &self.hours].into_iter().chain(parallel);
        parts.filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    fn overlaps(&self, other: &Stint) -> bool {
        // Shorter than a minute, it is no more than going from one to the other.
        let long = |a: &Period, b: &Period| {
            a.to.min(b.to).duration_since(a.from.max(b.from)) >= SignedDuration::from_mins(1)
        };
        self.periods.iter().any(|a| other.periods.iter().any(|b| long(a, b)))
    }
}

/// The latest commits below the sessions that made them, by day, newest first. A session is there on
/// each day it was worked in.
pub fn timeline<'a>(facts: &'a Facts, now: &ZonedDateTime) -> Vec<Day<'a>> {
    let zone = now.time_zone();
    let mut days: BTreeMap<Date, Day> = BTreeMap::new();
    for session in &facts.sessions {
        for (date, period) in session.active.iter().flat_map(|period| by_day(*period, zone)) {
            days.entry(date).or_default().stint(session).periods.push(period);
        }
    }
    let mut commits: Vec<&Commit> =
        facts.git.iter().flat_map(|git| git.commits.iter().chain(&git.unmerged)).collect();
    commits.sort_by_key(|commit| Reverse(commit.authored));
    commits.truncate(COMMITS);
    for commit in commits {
        let day = days.entry(commit.authored.to_zoned_datetime(zone.clone()).date()).or_default();
        let mut makers = facts.sessions.iter().filter(|s| s.may_have_committed(commit.authored));
        match (makers.next(), makers.next()) {
            (Some(session), None) => day.stint(session).commits.push(commit),
            // With two that fit, either could be wrong.
            _ => day.others.push(commit),
        }
    }

    let mut seen: Vec<*const Session> = Vec::new();
    let days = days.into_iter().rev().map(|(date, mut day)| {
        (day.date, day.title) = (date, day_title(date, now.date()));
        day.stints.sort_by_key(|stint| Reverse(stint.periods.iter().map(|period| period.to).max()));
        for i in 0..day.stints.len() {
            let (above, rest) = day.stints.split_at_mut(i);
            let stint = &mut rest[0];
            stint.is_parallel = above.iter().any(|other| other.overlaps(stint));
            stint.is_latest = !seen.contains(&std::ptr::from_ref(stint.session));
            seen.push(stint.session);
            stint.hours = hours(&stint.periods, zone);
        }
        day
    });
    days.collect()
}

/// A day of a single session. Everything in it is newest first.
#[derive(Debug)]
pub struct SessionDay<'a> {
    pub title: String,
    pub hours: String,
    /// What the user wrote, each with the commits made before they wrote again.
    pub turns: Vec<(&'a Turn, Vec<&'a Commit>)>,
    /// Commits from before they wrote anything that day, or all when that isn't known anymore.
    pub commits: Vec<&'a Commit>,
}

/// The days of `session`, which is one of `facts`, newest first. Expects the oldest of `turns` first.
pub fn session_days<'a>(
    facts: &'a Facts,
    session: &Session,
    turns: &'a [Turn],
    now: &ZonedDateTime,
) -> Vec<SessionDay<'a>> {
    let date = |time: Timestamp| time.to_zoned_datetime(now.time_zone().clone()).date();
    let days = timeline(facts, now).into_iter().filter_map(|day| {
        let stint = day.stints.into_iter().find(|stint| std::ptr::eq(stint.session, session))?;
        let mut commits = stint.commits;
        let turns = turns.iter().rev().filter(|turn| date(turn.time) == day.date).map(|turn| {
            let since = commits.iter().take_while(|commit| commit.authored >= turn.time).count();
            (turn, commits.drain(..since).collect())
        });
        let turns = turns.collect();
        Some(SessionDay { title: day.title, hours: stint.hours, turns, commits })
    });
    days.collect()
}

/// `period` in parts that each are within one day.
fn by_day(period: Period, zone: &TimeZone) -> Vec<(Date, Period)> {
    let mut parts = Vec::new();
    let mut from = period.from;
    loop {
        let start = from.to_zoned_datetime(zone.clone());
        let midnight = start.tomorrow().and_then(|next| next.start_of_day()).map(|next| next.timestamp());
        match midnight {
            Ok(midnight) if midnight < period.to => {
                parts.push((start.date(), Period { from, to: midnight }));
                from = midnight;
            }
            _ => {
                parts.push((start.date(), Period { from, to: period.to }));
                return parts;
            }
        }
    }
}

fn day_title(date: Date, today: Date) -> String {
    if date == today {
        return "Today".into();
    }
    if today.yesterday().is_ok_and(|yesterday| yesterday == date) {
        return "Yesterday".into();
    }
    let format = if date.year() == today.year() { "%A, %-d %B" } else { "%A, %-d %B %Y" };
    date.strftime(format).to_string()
}

/// From the first to the last of `periods`, which are in order.
fn hours(periods: &[Period], zone: &TimeZone) -> String {
    let (Some(first), Some(last)) = (periods.first(), periods.last()) else { return String::new() };
    let hour = |time: Timestamp| time.to_zoned_datetime(zone.clone()).strftime("%H:%M").to_string();
    let (from, to) = (hour(first.from), hour(last.to));
    if from == to { from } else { format!("{from}–{to}") }
}
