use std::fmt::Write;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use sidestack_core::facts::{Facts, Status};
use sidestack_core::git::Git;
use sidestack_core::{Briefing, text};

const WIDTH: usize = 88;

pub struct Style {
    pub color: bool,
    pub now: Timestamp,
}

impl Style {
    fn paint(&self, code: &str, text: &str) -> String {
        if self.color { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_owned() }
    }

    fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }

    fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    fn warn(&self, text: &str) -> String {
        self.paint("33", text)
    }

    fn ago(&self, time: Option<Timestamp>) -> String {
        let Some(time) = time else { return "never".into() };
        let minutes = (self.now.as_second() - time.as_second()).max(0) / 60;
        let (count, unit) = match minutes {
            0..60 => return "just now".into(),
            60..1440 => (minutes / 60, "hour"),
            1440..86_400 => (minutes / 1440, "day"),
            _ => (minutes / 43_200, "month"),
        };
        format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
    }
}

/// `text` led by its date unless it names one, so that old news doesn't read as current.
fn dated(as_of: Option<Timestamp>, text: &str) -> String {
    let is_date = |word: &str| {
        let word = word.trim_matches(|c: char| !c.is_ascii_digit());
        word.len() == 10
            && word.char_indices().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
    };
    match as_of {
        Some(time) if !text.split_whitespace().any(is_date) => {
            let day = time.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d");
            format!("As of {day}: {text}")
        }
        _ => text.to_owned(),
    }
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Active => "active",
        Status::Cooling => "cooling",
        Status::Dormant => "dormant",
        Status::Empty => "empty",
        Status::Gone => "gone",
    }
}

/// Where work could get lost.
fn risks(facts: &Facts) -> Vec<String> {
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

pub fn list(all: &[Facts], style: &Style) -> String {
    if all.is_empty() {
        return "No projects found.\n".into();
    }
    let width = all.iter().map(|f| f.project.key().chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    let mut section = None;
    for facts in all {
        if section != Some(facts.status) {
            let gap = if section.is_some() { "\n" } else { "" };
            let _ = writeln!(out, "{gap}{}", style.bold(&status(facts.status).to_uppercase()));
            section = Some(facts.status);
        }
        let line = format!(
            "  {:width$}  {:14}  {}",
            text::clean(&facts.project.key()),
            style.ago(facts.last_activity),
            style.warn(&risks(facts).join(", ")),
        );
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

pub fn show(facts: &Facts, briefing: Option<&Briefing>, problem: Option<&str>, style: &Style) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{}  {}",
        style.bold(&text::clean(&facts.project.key())),
        style.dim(&format!("{}, last touched {}", status(facts.status), style.ago(facts.last_activity))),
    );
    let _ = writeln!(out, "{}", style.dim(&text::clean(&facts.project.path.display().to_string())));

    heading(&mut out, "Current state", style);
    match &facts.git {
        Some(git) => paragraph(&mut out, "", &git_line(git)),
        None if facts.status == Status::Gone => paragraph(&mut out, "", "The folder no longer exists."),
        None if facts.status == Status::Empty => paragraph(&mut out, "", "The folder is empty."),
        None if facts.problems.is_empty() => paragraph(&mut out, "", "Not under git."),
        None => {}
    }
    for problem in &facts.problems {
        paragraph(&mut out, "", &format!("Problem: {problem}"));
    }

    if let Some(problem) = problem {
        let shown = if briefing.is_some() { "This summary is out of date" } else { "No summary" };
        out.push('\n');
        paragraph(&mut out, "", &format!("{shown}: {problem}"));
    }
    if let Some(briefing) = briefing {
        out.push('\n');
        paragraph(&mut out, "", &dated(briefing.state.as_of, &briefing.state.text));
        sources(&mut out, &briefing.state.sources, style);
        heading(&mut out, "What happened last", style);
        paragraph(&mut out, "", &dated(briefing.last.as_of, &briefing.last.text));
        sources(&mut out, &briefing.last.sources, style);
        heading(&mut out, "What's next", style);
        if briefing.next.is_empty() {
            paragraph(&mut out, "", "No plan or open question found.");
        }
        for (i, step) in briefing.next.iter().enumerate() {
            paragraph(&mut out, &format!("{}. ", i + 1), &dated(step.as_of, &step.text));
            sources(&mut out, std::slice::from_ref(&step.source), style);
        }
    } else {
        raw_history(&mut out, facts, style);
    }
    for plan in facts.plans.iter().filter(|p| p.frozen) {
        out.push('\n');
        paragraph(
            &mut out,
            "",
            &format!("{} is frozen. Its {} open items may be out of date.", plan.path, plan.open),
        );
    }
    if let Some(briefing) = briefing {
        let note = format!(
            "Summary by {}, {}. Check it against its sources.",
            briefing.model,
            style.ago(Some(briefing.generated))
        );
        let _ = writeln!(out, "\n{}", style.dim(&note));
    }
    out
}

/// Commits, sessions and plans as they are, for when there is no summary.
fn raw_history(out: &mut String, facts: &Facts, style: &Style) {
    let commits = facts.git.iter().flat_map(|g| &g.commits).take(5);
    let commits: Vec<String> =
        commits.map(|c| format!("{} ({})", c.subject, style.ago(Some(c.time)))).collect();
    let sessions = facts.sessions.iter().take(3);
    let sessions: Vec<String> = sessions
        .map(|s| format!("{} ({})", s.base_title().unwrap_or("untitled"), style.ago(Some(s.ended))))
        .collect();
    let plans: Vec<String> = facts
        .plans
        .iter()
        .filter(|p| !p.frozen)
        .map(|p| if p.open > 0 { format!("{} ({} open)", p.path, p.open) } else { p.path.clone() })
        .collect();
    for (title, lines) in [("Latest commits", commits), ("Latest sessions", sessions), ("Plans", plans)] {
        if !lines.is_empty() {
            heading(out, title, style);
            lines.iter().for_each(|line| paragraph(out, "- ", line));
        }
    }
}

fn git_line(git: &Git) -> String {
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
        (true, n) => format!("{n} commits not on a remote as of the last fetch"),
    });
    if git.behind > 0 {
        parts.push(format!("{} behind {}", git.behind, git.upstream.as_deref().unwrap_or("upstream")));
    }
    parts.join(", ") + "."
}

fn heading(out: &mut String, title: &str, style: &Style) {
    let _ = writeln!(out, "\n{}", style.bold(&title.to_uppercase()));
}

fn sources(out: &mut String, labels: &[String], style: &Style) {
    if !labels.is_empty() {
        let mut lines = String::new();
        paragraph(&mut lines, "", &format!("from {}", labels.join("; ")));
        lines.lines().for_each(|line| {
            let _ = writeln!(out, "{}", style.dim(line));
        });
    }
}

/// Wrapped and indented text; `marker` hangs in front of the first line.
fn paragraph(out: &mut String, marker: &str, body: &str) {
    let indent = " ".repeat(marker.len());
    let mut line = format!("  {marker}");
    let mut empty = true;
    for word in text::clean(body).split_whitespace() {
        if !empty && line.chars().count() + 1 + word.chars().count() > WIDTH {
            let _ = writeln!(out, "{line}");
            line = format!("  {indent}");
            empty = true;
        }
        if !empty {
            line.push(' ');
        }
        line.push_str(word);
        empty = false;
    }
    let _ = writeln!(out, "{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_added_only_when_the_text_has_none() {
        let time: Timestamp = "2026-01-02T12:00:00Z".parse().unwrap();
        assert_eq!(
            dated(Some(time), "The loop ran 1234567890 times."),
            "As of 2026-01-02: The loop ran 1234567890 times."
        );
        assert_eq!(dated(Some(time), "Ran on 2026-01-01, then stopped."), "Ran on 2026-01-01, then stopped.");
        assert_eq!(dated(None, "Ship it."), "Ship it.");
    }
}
