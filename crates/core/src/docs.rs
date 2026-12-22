use std::fmt::Write;
use std::fs::{self, DirEntry};
use std::io;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::text;

/// Docs that describe a project, best first.
const MAIN: [&str; 3] = ["readme.md", "agents.md", "claude.md"];
/// How an open checkbox starts.
const OPEN: [&str; 2] = ["- [ ]", "* [ ]"];
const PLANS: [&str; 7] =
    ["todo.md", "plan.md", "roadmap.md", "next.md", "status.md", "milestones.md", "backlog.md"];
const TICKET_DIRS: [&str; 3] = ["tickets", "issues", "backlog"];
/// A file with this name marks its folder as no longer maintained.
const FROZEN: &str = "frozen";
const CLOSED: [&str; 6] = ["done", "closed", "canceled", "cancelled", "wontfix", "duplicate"];

const MAX_PLANS: usize = 3;
const MAX_TICKETS: usize = 25;
const PLAN_CHARS: usize = 5000;
/// Open checkboxes listed from beyond the excerpt.
const MAX_LATE_TASKS: usize = 20;

#[derive(Debug, Serialize)]
pub struct Doc {
    /// Relative to the project.
    pub path: String,
    #[serde(skip)]
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    /// Relative to the project; a folder of tickets ends in `/`.
    pub path: String,
    /// Marked as no longer maintained, so not a source for next steps.
    pub frozen: bool,
    /// Open checkboxes or tickets.
    pub open: usize,
    /// What they say, in full.
    #[serde(skip)]
    pub items: Vec<String>,
    /// The whole file. `None` for a folder of tickets.
    #[serde(skip)]
    pub file: Option<String>,
    /// An excerpt for the LLM.
    #[serde(skip)]
    pub text: String,
}

/// Folders that hold dependencies or build output, not the project's own files.
pub fn is_noise(name: &str) -> bool {
    name.starts_with('.')
        || matches!(name, "node_modules" | "target" | "dist" | "build" | "vendor" | "venv" | "__pycache__")
}

/// The docs that describe the project, best first. Leaves out those that only lead to another one,
/// as a link or with a line like `@AGENTS.md`.
pub fn main_docs(dir: &Path) -> Result<Vec<Doc>> {
    let entries = list(dir)?;
    let (mut docs, mut files) = (Vec::new(), Vec::new());
    for want in MAIN {
        let Some(entry) = entries.iter().find(|e| lower_name(e) == want && e.path().is_file()) else {
            continue;
        };
        let file = entry.path().canonicalize().with_context(|| format!("can't find {}", name(entry)))?;
        let text = read(&file)?;
        let points = text.trim().starts_with('@') && text.trim().lines().count() == 1;
        if files.contains(&file) || (points && !docs.is_empty()) {
            continue;
        }
        docs.push(Doc { path: name(entry), text });
        files.push(file);
    }
    Ok(docs)
}

/// Plans in the project's top folder and the folders directly in it.
pub fn plans(dir: &Path) -> Result<Vec<Plan>> {
    let mut plans = Vec::new();
    let top = list(dir)?;
    plan_files(&top, "", &mut plans)?;
    for entry in top.iter().filter(|e| e.path().is_dir() && !is_noise(&name(e))) {
        let children = list(&entry.path())?;
        let prefix = format!("{}/", name(entry));
        if TICKET_DIRS.contains(&lower_name(entry).as_str()) {
            plans.extend(tickets(&children, &prefix)?);
        } else {
            plan_files(&children, &prefix, &mut plans)?;
        }
    }
    plans.truncate(MAX_PLANS);
    Ok(plans)
}

fn plan_files(entries: &[DirEntry], prefix: &str, plans: &mut Vec<Plan>) -> Result<()> {
    let frozen = entries.iter().any(|e| lower_name(e) == FROZEN);
    for entry in entries.iter().filter(|e| PLANS.contains(&lower_name(e).as_str())) {
        let source = read(&entry.path())?;
        let lines: Vec<&str> = source.lines().collect();
        let is_task = |line: &str| OPEN.iter().any(|mark| line.trim_start().starts_with(mark));
        let tasks: Vec<usize> = (0..lines.len()).filter(|i| is_task(lines[*i])).collect();
        let mut text = text::clip(&source, PLAN_CHARS);
        let shown = text.lines().count();
        for index in tasks.iter().filter(|i| **i >= shown).take(MAX_LATE_TASKS) {
            let _ = write!(text, "\nline {}: {}", index + 1, lines[*index].trim());
        }
        let items: Vec<String> = tasks.iter().map(|i| task(&lines[*i..])).collect();
        let path = format!("{prefix}{}", name(entry));
        plans.push(Plan { path, frozen, open: items.len(), items, text, file: Some(source) });
    }
    Ok(())
}

/// The task `lines` start with, including the lines it wraps onto.
fn task(lines: &[&str]) -> String {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let is_item = |line: &str| {
        let line = line.trim_start();
        line.starts_with("- ") || line.starts_with("* ") || line.starts_with(|c: char| c.is_ascii_digit())
    };
    let first = lines[0].trim_start()[OPEN[0].len()..].trim();
    let more = lines[1..]
        .iter()
        .take_while(|line| !line.trim().is_empty() && indent(line) > indent(lines[0]) && !is_item(line));
    more.fold(first.to_owned(), |task, line| task + " " + line.trim())
}

struct Ticket {
    status: String,
    rank: usize,
    line: String,
}

/// Markdown files with a `status` in their front matter, or `None` when there are none.
fn tickets(entries: &[DirEntry], prefix: &str) -> Result<Option<Plan>> {
    let mut all = Vec::new();
    for entry in entries.iter().filter(|e| lower_name(e).ends_with(".md")) {
        let source = read(&entry.path())?;
        let Some(front) = source.strip_prefix("---\n").and_then(|s| s.split_once("\n---")).map(|s| s.0)
        else {
            continue;
        };
        let field = |key: &str| {
            front.lines().find_map(|line| {
                let value = line.strip_prefix(key)?.strip_prefix(':')?;
                Some(value.split(" #").next().unwrap_or_default().trim().trim_matches('"'))
            })
        };
        let Some(status) = field("status") else { continue };
        let priority = field("priority").unwrap_or("none");
        let rank = ["highest", "high", "medium", "low", "lowest"].iter().position(|p| *p == priority);
        let file = name(entry);
        all.push(Ticket {
            status: status.to_lowercase(),
            rank: rank.unwrap_or(5),
            line: format!(
                "{file}: {} (status {status}, priority {priority})",
                field("title").unwrap_or(&file)
            ),
        });
    }
    if all.is_empty() {
        return Ok(None);
    }
    let total = all.len();
    all.retain(|t| !CLOSED.contains(&t.status.as_str()));
    all.sort_by(|a, b| (a.rank, &a.line).cmp(&(b.rank, &b.line)));
    let mut text = format!("{} of {total} tickets are open.", all.len());
    for ticket in all.iter().take(MAX_TICKETS) {
        let _ = write!(text, "\n{}", ticket.line);
    }
    let frozen = entries.iter().any(|e| lower_name(e) == FROZEN);
    let items: Vec<String> = all.into_iter().map(|t| t.line).collect();
    Ok(Some(Plan { path: prefix.into(), frozen, open: items.len(), items, file: None, text }))
}

fn list(dir: &Path) -> Result<Vec<DirEntry>> {
    let mut entries = fs::read_dir(dir)
        .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
        .with_context(|| format!("can't read {}", dir.display()))?;
    entries.sort_by_key(DirEntry::file_name);
    Ok(entries)
}

fn read(file: &Path) -> Result<String> {
    let bytes = fs::read(file).with_context(|| format!("can't read {}", file.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn name(entry: &DirEntry) -> String {
    entry.file_name().to_string_lossy().into_owned()
}

fn lower_name(entry: &DirEntry) -> String {
    name(entry).to_lowercase()
}
