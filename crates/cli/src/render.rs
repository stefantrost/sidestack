use std::fmt::Write;

use jiff::Timestamp;
use sidestack_core::describe::{ago, dated, history, risks, state};
use sidestack_core::{Facts, Stored, text};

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
}

pub fn list(all: &[Facts], style: &Style) -> String {
    if all.is_empty() {
        return "No projects found.\n".into();
    }
    let width = all.iter().map(|f| f.project.key().chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    for (i, group) in all.chunk_by(|a, b| a.status == b.status).enumerate() {
        let gap = if i > 0 { "\n" } else { "" };
        let _ = writeln!(out, "{gap}{}", style.bold(&group[0].status.label().to_uppercase()));
        for facts in group {
            let line = format!(
                "  {:width$}  {:14}  {}",
                text::clean(&facts.project.key()),
                ago(facts.last_activity, style.now),
                style.warn(&risks(facts).join(", ")),
            );
            let _ = writeln!(out, "{}", line.trim_end());
        }
    }
    out
}

pub fn show(facts: &Facts, stored: Option<&Stored>, problem: Option<&str>, style: &Style) -> String {
    let mut out = String::new();
    let touched = ago(facts.last_activity, style.now);
    let _ = writeln!(
        out,
        "{}  {}",
        style.bold(&text::clean(&facts.project.key())),
        style.dim(&format!("{}, last touched {touched}", facts.status.label())),
    );
    let _ = writeln!(out, "{}", style.dim(&text::clean(&facts.project.path.display().to_string())));

    heading(&mut out, "Current state", style);
    state(facts).iter().for_each(|line| paragraph(&mut out, "", line));
    if let Some(problem) = problem {
        let shown = match stored {
            Some(Stored { current: true, .. }) => "Kept the last summary",
            Some(_) => "This summary is out of date",
            None => "No summary",
        };
        out.push('\n');
        paragraph(&mut out, "", &format!("{shown}: {problem}"));
    }
    let Some(Stored { briefing, .. }) = stored else {
        for (title, lines) in history(facts, style.now) {
            heading(&mut out, title, style);
            lines.iter().for_each(|line| paragraph(&mut out, "- ", line));
        }
        return out;
    };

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
    let written = ago(Some(briefing.generated), style.now);
    let note = format!("Summary by {}, {written}. Check it against its sources.", briefing.model);
    let _ = writeln!(out, "\n{}", style.dim(&note));
    out
}

fn heading(out: &mut String, title: &str, style: &Style) {
    let _ = writeln!(out, "\n{}", style.bold(&title.to_uppercase()));
}

fn sources(out: &mut String, labels: &[String], style: &Style) {
    if !labels.is_empty() {
        let mut lines = String::new();
        paragraph(&mut lines, "", &format!("from {}", labels.join("; ")));
        for line in lines.lines() {
            let _ = writeln!(out, "{}", style.dim(line));
        }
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
