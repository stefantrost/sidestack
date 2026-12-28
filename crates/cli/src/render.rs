use std::fmt::Write;

use jiff::Timestamp;
use sidestack_core::describe::{ago, history, risks, state};
use sidestack_core::{Facts, text};

const WIDTH: usize = 88;

pub struct Style {
    pub color: bool,
    pub now: Timestamp,
}

impl Style {
    fn paint(&self, code: &str, text: &str) -> String {
        if self.color { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_owned() }
    }

    pub fn bold(&self, text: &str) -> String {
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

pub fn show(facts: &Facts, style: &Style) -> String {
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
    for (title, lines) in history(facts, style.now) {
        heading(&mut out, title, style);
        lines.iter().for_each(|line| paragraph(&mut out, "- ", line));
    }
    out
}

/// A list with what it comes to.
pub struct Part {
    pub name: &'static str,
    pub conclusion: String,
    /// The worst first.
    pub lines: Vec<String>,
}

/// The first lines of a part. If there are more, says how many, and `rest`: where they are.
pub fn list_most(out: &mut String, part: &Part, most: usize, rest: &str) {
    list_lines(out, &part.conclusion, part.lines.iter().take(most));
    let more = part.lines.len().saturating_sub(most);
    if more > 0 {
        let _ = writeln!(out, "{more} more{rest}");
    }
}

pub fn list_lines<'a>(out: &mut String, conclusion: &str, lines: impl IntoIterator<Item = &'a String>) {
    let _ = writeln!(out, "{}", text::clean(conclusion));
    for line in lines {
        let _ = writeln!(out, "- {}", text::clean(line));
    }
}

pub fn heading(out: &mut String, title: &str, style: &Style) {
    let _ = writeln!(out, "\n{}", style.bold(&title.to_uppercase()));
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
