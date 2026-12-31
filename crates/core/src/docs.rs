use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use serde::Serialize;

use crate::git::{self, Blob};
use crate::markdown::{Fences, checkbox, heading};
use crate::todo;

/// Docs that describe a project, best first. Only the first README counts.
const MAIN: [&str; 7] =
    ["readme.md", "readme.markdown", "readme.rst", "readme.txt", "readme", "agents.md", "claude.md"];
const PLANS: [&str; 7] =
    ["todo.md", "plan.md", "roadmap.md", "next.md", "status.md", "milestones.md", "backlog.md"];
const TICKET_DIRS: [&str; 3] = ["tickets", "issues", "backlog"];
/// A file with this name marks its folder as no longer maintained.
const FROZEN: &str = "frozen";
const CLOSED: [&str; 6] = ["done", "closed", "canceled", "cancelled", "wontfix", "duplicate"];

/// Folder levels below the project's own that are searched for plans.
const PLAN_DEPTH: usize = 2;
const MAX_PLANS: usize = 3;

#[derive(Debug, Clone, Serialize)]
pub struct Doc {
    /// Relative to the project.
    pub path: String,
    #[serde(skip)]
    pub text: String,
}

impl Doc {
    pub fn is_readme(&self) -> bool {
        self.path.to_lowercase().split('.').next() == Some("readme")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    /// Relative to the project; a folder of tickets ends in `/`.
    pub path: String,
    /// Marked as no longer maintained.
    pub frozen: bool,
    /// Open checkboxes or tickets.
    pub open: usize,
    /// Ticked checkboxes or closed tickets.
    pub done: usize,
    /// The user's ordered list, when this is the project's `TODO.md` and has one.
    #[serde(skip)]
    pub tickets: Option<Vec<todo::Ticket>>,
    /// The parts with something open, in the file's order. Without that list.
    #[serde(skip)]
    pub left: Vec<Part>,
    /// When it last changed: its last commit, or the file's own time when that is newer or git
    /// doesn't have it.
    pub changed: Option<Timestamp>,
    /// Commits since. `None` when the file's own time counts.
    pub commits_since: Option<u32>,
    /// The whole file. `None` for a folder of tickets.
    #[serde(skip)]
    pub file: Option<String>,
}

/// What a plan says under one heading.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Part {
    /// With those it is under, except the file's title. `None` before the first one and for tickets.
    pub heading: Option<String>,
    pub done: usize,
    /// What is open, in full.
    pub items: Vec<String>,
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
        let doc = Doc { path: name(entry), text };
        let another = doc.is_readme() && docs.iter().any(Doc::is_readme);
        if files.contains(&file) || another || (points && !docs.is_empty()) {
            continue;
        }
        docs.push(doc);
        files.push(file);
    }
    Ok(docs)
}

/// The same as they are in a commit with these files, whatever is on disk. Also those that only lead to another one.
pub(crate) fn main_docs_of(dir: &Path, files: &[Blob]) -> Result<Vec<Doc>> {
    let main: Vec<&Blob> = files.iter().filter(|file| MAIN.contains(&&*file.path.to_lowercase())).collect();
    let texts = git::contents(dir, &main.iter().map(|file| &*file.hash).collect::<Vec<_>>())?;
    let doc = |(file, text): (&Blob, Option<String>)| Some(Doc { path: file.path.clone(), text: text? });
    Ok(main.into_iter().zip(texts).filter_map(doc).collect())
}

/// The file or folder that `link` in the document `doc` leads to. All three are relative to the project
/// in `dir`, and nothing outside of it is found.
pub fn linked(dir: &Path, doc: &str, link: &str) -> Result<String> {
    // Without the place in the file.
    let path = decoded(link.split(['#', '?']).next().unwrap_or_default());
    let path = match path.strip_prefix('/') {
        // The project's top folder, as on GitHub.
        Some(path) => dir.join(path),
        None => dir.join(doc.rsplit_once('/').map_or("", |(folder, _)| folder)).join(path),
    };
    inside(dir, &path)
}

/// The path of a file in the project in `dir` that can be opened. `None` when it isn't there, or leads out
/// of the project.
pub fn file(dir: &Path, path: &str) -> Option<String> {
    let path = Some(dir.join(path)).filter(|path| path.is_file())?;
    inside(dir, &path).ok()
}

fn inside(dir: &Path, path: &Path) -> Result<String> {
    let (path, dir) = (path.canonicalize()?, dir.canonicalize()?);
    let path = path.strip_prefix(dir).ok().context("it is outside of the project")?;
    let path = path.to_str().context("its name isn't text")?;
    // Commands with it are typed into a shell, where these would do something.
    ensure!(!path.contains(char::is_control), "its name has control characters");
    Ok(if path.is_empty() { ".".into() } else { path.into() })
}

/// An address with the characters that `%20` and the like stand for.
fn decoded(address: &str) -> String {
    let mut parts = address.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        match part.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                bytes.extend(&part.as_bytes()[2..]);
            }
            None => {
                bytes.push(b'%');
                bytes.extend(part.as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The project's own `TODO.md`, then other plans in its top folder and up to two levels below it,
/// those nearest the top first.
pub fn plans(dir: &Path) -> Result<Vec<Plan>> {
    let mut plans = Vec::new();
    let mut sources = sources(dir)?;
    sources.sort_by_key(|source| !source.path.eq_ignore_ascii_case(todo::FILE));
    for source in sources {
        if plans.len() == MAX_PLANS {
            break;
        }
        plans.extend(if source.tickets { tickets(source)? } else { Some(plan(source)?) });
    }
    Ok(plans)
}

/// The files that docs and plans are read from, with when each last changed. Reads none of them, so
/// that changes can be noticed often.
pub fn look(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let docs = list(dir).unwrap_or_default().into_iter().filter(|e| MAIN.contains(&lower_name(e).as_str()));
    let docs = docs.filter_map(|e| Some((e.path(), modified(&e.path())?)));
    let plans = sources(dir).unwrap_or_default().into_iter();
    docs.chain(plans.filter_map(|s| s.changed().map(|time| (s.at, time)))).collect()
}

/// A file or folder of tickets that may be a plan.
struct Source {
    at: PathBuf,
    /// Relative to the project; a folder ends in `/`.
    path: String,
    tickets: bool,
    frozen: bool,
}

impl Source {
    fn changed(&self) -> Option<SystemTime> {
        let tickets = if self.tickets { list(&self.at).unwrap_or_default() } else { Vec::new() };
        // The folder's own time tells when a ticket was removed.
        tickets.iter().map(DirEntry::path).chain([self.at.clone()]).filter_map(|p| modified(&p)).max()
    }
}

/// A folder that is searched for plans.
struct Folder {
    at: PathBuf,
    /// Relative to the project. Ends in `/`, except for the project's own, where it is empty.
    path: String,
    /// Whether its name says that it holds tickets.
    tickets: bool,
}

impl Folder {
    /// Adds the plans among its `entries` to `found`, and the folders to search next to `deeper`.
    fn search(self, entries: Vec<DirEntry>, found: &mut Vec<Source>, deeper: &mut Vec<Folder>) {
        let Folder { at: folder, path: prefix, tickets } = self;
        let frozen = entries.iter().any(|e| lower_name(e) == FROZEN);
        if tickets {
            found.push(Source { at: folder, path: prefix, tickets, frozen });
            return;
        }
        for entry in entries {
            let (at, name, lower) = (entry.path(), name(&entry), lower_name(&entry));
            if PLANS.contains(&lower.as_str()) && at.is_file() {
                found.push(Source { at, path: prefix.clone() + &name, tickets, frozen });
            } else if !is_noise(&name) && entry.file_type().is_ok_and(|t| t.is_dir()) {
                let tickets = TICKET_DIRS.contains(&lower.as_str());
                deeper.push(Folder { at, path: format!("{prefix}{name}/"), tickets });
            }
        }
    }
}

fn sources(dir: &Path) -> Result<Vec<Source>> {
    let mut found = Vec::new();
    let mut folders = vec![Folder { at: dir.to_owned(), path: String::new(), tickets: false }];
    for depth in 0..=PLAN_DEPTH {
        let mut deeper = Vec::new();
        for folder in folders {
            let entries = match list(&folder.at) {
                // Such as the files of a database, which belong to another user.
                Err(_) if depth == PLAN_DEPTH => continue,
                entries => entries?,
            };
            folder.search(entries, &mut found, &mut deeper);
        }
        folders = deeper;
    }
    Ok(found)
}

fn plan(source: Source) -> Result<Plan> {
    let changed = source.changed().and_then(|time| Timestamp::try_from(time).ok());
    let file = read(&source.at)?;
    let mut parts = outline(&file.lines().collect::<Vec<_>>());
    let open = parts.iter().map(|part| part.items.len()).sum();
    let done = parts.iter().map(|part| part.done).sum();
    let is_todo = source.path.eq_ignore_ascii_case(todo::FILE) && !source.frozen;
    let tickets = is_todo.then(|| todo::read(&file)).flatten();
    let is_list = |part: &Part| {
        let title = part.heading.as_deref().and_then(|heading| heading.rsplit(" › ").next());
        tickets.is_some() && title.and_then(|title| todo::TICKETS.section(title)).is_some()
    };
    parts.retain(|part| !part.items.is_empty() && !is_list(part));
    Ok(Plan {
        path: source.path,
        frozen: source.frozen,
        open,
        done,
        tickets,
        left: parts,
        changed,
        commits_since: None,
        file: Some(file),
    })
}

/// A plan's parts.
fn outline(lines: &[&str]) -> Vec<Part> {
    let mut parts = vec![Part::default()];
    let mut above: Vec<(usize, String)> = Vec::new();
    let mut fences = Fences::default();
    for (i, line) in lines.iter().enumerate() {
        if fences.hide(line) {
            // Comments in a script look like headings.
        } else if let Some((level, title)) = heading(line) {
            above.retain(|(l, _)| *l < level);
            above.push((level, title));
            let names: Vec<&str> = above.iter().map(|(_, title)| title.as_str()).collect();
            let heading = Some(names.join(" › "));
            if parts.len() == 1 && level == 1 {
                // The title of the whole file says nothing about a part of it.
                above.clear();
            }
            parts.push(Part { heading, ..Part::default() });
        } else if let (Some((done, _)), Some(part)) = (checkbox(line), parts.last_mut()) {
            if done {
                part.done += 1;
            } else {
                part.items.push(task(&lines[i..]));
            }
        }
    }
    parts
}

/// The task `lines` start with, including the lines it wraps onto.
fn task(lines: &[&str]) -> String {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let is_item = |line: &str| {
        let line = line.trim_start();
        line.starts_with("- ") || line.starts_with("* ") || line.starts_with(|c: char| c.is_ascii_digit())
    };
    let first = checkbox(lines[0]).map_or("", |(_, text)| text);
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

impl Ticket {
    /// Reads a Markdown file. `None` when its front matter has no `status`.
    fn read(entry: &DirEntry) -> Result<Option<Ticket>> {
        let ticket = read(&entry.path())?;
        let Some(front) = ticket.strip_prefix("---\n").and_then(|s| s.split_once("\n---")).map(|s| s.0)
        else {
            return Ok(None);
        };
        let Some(status) = field(front, "status") else { return Ok(None) };
        let priority = field(front, "priority").unwrap_or("none");
        let rank = ["highest", "high", "medium", "low", "lowest"].iter().position(|p| *p == priority);
        let file = name(entry);
        let title = field(front, "title").unwrap_or(&file);
        Ok(Some(Ticket {
            status: status.to_lowercase(),
            rank: rank.unwrap_or(5),
            line: format!("{file}: {title} (status {status}, priority {priority})"),
        }))
    }
}

/// What the front matter says for `key`, without quotes and comments.
fn field<'a>(front: &'a str, key: &str) -> Option<&'a str> {
    front.lines().find_map(|line| {
        let value = line.strip_prefix(key)?.strip_prefix(':')?;
        Some(value.split(" #").next().unwrap_or_default().trim().trim_matches('"'))
    })
}

/// Markdown files with a `status` in their front matter, or `None` when there are none.
fn tickets(source: Source) -> Result<Option<Plan>> {
    let changed = source.changed().and_then(|time| Timestamp::try_from(time).ok());
    let mut all = Vec::new();
    for entry in list(&source.at)?.iter().filter(|e| lower_name(e).ends_with(".md")) {
        all.extend(Ticket::read(entry)?);
    }
    if all.is_empty() {
        return Ok(None);
    }
    let total = all.len();
    all.retain(|t| !CLOSED.contains(&t.status.as_str()));
    all.sort_by(|a, b| (a.rank, &a.line).cmp(&(b.rank, &b.line)));
    let (open, done) = (all.len(), total - all.len());
    let mut left = vec![Part { heading: None, done, items: all.into_iter().map(|t| t.line).collect() }];
    left.retain(|part| !part.items.is_empty());
    Ok(Some(Plan {
        path: source.path,
        frozen: source.frozen,
        open,
        done,
        tickets: None,
        left,
        changed,
        commits_since: None,
        file: None,
    }))
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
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
