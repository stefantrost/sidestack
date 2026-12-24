//! Coding-agent sessions (Claude Code, omp, pi, opencode, Hermes). Agents delete old transcripts,
//! so a short digest of each session is kept in Sidestack's data folder and outlives the transcript.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::databases::Database;
use crate::project::Places;
use crate::terminals::quote;
use crate::{store, text};

const PROMPTS: usize = 6;
const PROMPT_CHARS: usize = 600;
const CLOSING_CHARS: usize = 10_000;
/// Raise when digests change: transcripts that still exist are read again.
const VERSION: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Omp,
    Pi,
    Opencode,
    Hermes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub tool: Tool,
    pub title: Option<String>,
    pub cwd: PathBuf,
    pub ended: Timestamp,
    /// When the user last wrote. `None` when that isn't known.
    #[serde(default)]
    pub asked: Option<Timestamp>,
    /// What the user asked last, oldest first.
    pub prompts: Vec<String>,
    /// The agent's last message.
    pub closing: String,
    /// What the agent calls it. `None` when its transcript or folder is gone, so that it can't be
    /// continued.
    #[serde(skip)]
    pub id: Option<String>,
}

impl Tool {
    /// In the order they are offered.
    pub const ALL: [Tool; 5] = [Tool::Omp, Tool::Claude, Tool::Opencode, Tool::Pi, Tool::Hermes];

    /// The command that starts a new session.
    pub fn command(self) -> &'static str {
        match self {
            Tool::Claude => "claude",
            Tool::Omp => "omp",
            Tool::Pi => "pi",
            Tool::Opencode => "opencode",
            Tool::Hermes => "hermes",
        }
    }

    /// The command that starts a new session with a first message and the instructions in the file
    /// `rules`. `None` for an agent that isn't known to take a message.
    pub fn command_with(self, message: &str, rules: &Path) -> Option<String> {
        let message = quote(message);
        let command = match self {
            Tool::Claude | Tool::Omp | Tool::Pi => format!("{} {message}", self.command()),
            // Only its message can hold them. The shell reads the file, which keeps the typed line short.
            Tool::Opencode => {
                let rules = quote(&rules.to_string_lossy());
                format!("{} --prompt {message}\"$(echo; echo; cat {rules})\"", self.command())
            }
            Tool::Hermes => return None,
        };
        Some(self.with_rules(&command, rules))
    }

    /// `command`, which starts or continues this agent, with the instructions in the file `rules`.
    /// Without them for an agent that has no way to take them.
    pub fn with_rules(self, command: &str, rules: &Path) -> String {
        let flag = match self {
            Tool::Claude => "--append-system-prompt-file",
            // Takes text too, but reads a file that exists.
            Tool::Omp | Tool::Pi => "--append-system-prompt",
            Tool::Opencode | Tool::Hermes => return command.into(),
        };
        format!("{command} {flag} {}", quote(&rules.to_string_lossy()))
    }
}

impl Session {
    /// The command that continues it, to run in its folder.
    pub fn resume(&self) -> Option<String> {
        let id = self.id.as_ref()?;
        let flag = match self.tool {
            Tool::Claude | Tool::Omp | Tool::Hermes => "--resume",
            Tool::Pi | Tool::Opencode => "--session",
        };
        Some(format!("{} {flag} {id}", self.tool.command()))
    }

    /// The title without the marks added when a session is forked.
    pub fn base_title(&self) -> Option<&str> {
        let mut title = self.title.as_deref()?;
        while let Some(rest) = title.strip_suffix("(fork)") {
            title = rest.trim_end();
        }
        Some(title)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Archive {
    version: u32,
    /// The folders that were searched.
    #[serde(default)]
    folders: Vec<PathBuf>,
    transcripts: BTreeMap<PathBuf, Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    modified: u64,
    size: u64,
    /// `None` when the transcript holds nothing of interest, or is from another folder.
    session: Option<Session>,
}

/// Sessions run inside one of the places, newest first, forks of one session merged.
pub fn load(home: &Path, places: &Places, data: &Path) -> Result<Vec<Session>> {
    let file = data.join("sessions.json");
    let mut archive: Archive = store::read(&file)?.unwrap_or_default();
    let outdated = archive.version != VERSION;
    let mut changed = outdated;
    let scope: Vec<PathBuf> = places.paths().map(Path::to_owned).collect();
    if archive.folders != scope {
        // What was from another folder may now be of interest.
        archive.transcripts.retain(|_, entry| entry.session.is_some());
        archive.folders = scope.clone();
        changed = true;
    }
    let parents: BTreeSet<&Path> = scope.iter().filter_map(|dir| dir.parent()).collect();
    let beside = parents.into_iter().filter_map(|dir| fs::read_dir(dir).ok());
    let others: Vec<PathBuf> =
        beside.flat_map(|dir| dir.flatten().map(|e| e.path())).filter(|p| !scope.contains(p)).collect();
    for (tool, dir) in [
        (Tool::Claude, home.join(".claude/projects")),
        (Tool::Omp, home.join(".omp/agent/sessions")),
        (Tool::Pi, home.join(".pi/agent/sessions")),
    ] {
        for transcript in transcripts(&dir, home, &scope, &others)? {
            let meta = fs::metadata(&transcript)?;
            let modified = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let known = archive.transcripts.get(&transcript);
            if !outdated && known.is_some_and(|e| (e.modified, e.size) == (modified, meta.len())) {
                continue;
            }
            let session = digest(tool, &transcript, &scope)
                .with_context(|| format!("can't read {}", transcript.display()))?;
            archive.transcripts.insert(transcript, Entry { modified, size: meta.len(), session });
            changed = true;
        }
    }
    let mut stored = HashSet::new();
    for tool in [Tool::Opencode, Tool::Hermes] {
        match from_database(tool, home, &scope, &mut archive, outdated) {
            Ok((found, new)) => {
                stored.extend(found);
                changed |= new;
            }
            // Its layout may change with any update, which must not hide everything else.
            Err(e) => eprintln!("sidestack: can't read sessions of {}: {e:#}", tool.label()),
        }
    }
    if changed {
        archive.version = VERSION;
        store::write(&file, &archive)?;
    }

    let in_scope = |s: &Session| scope.iter().any(|dir| s.cwd.starts_with(dir));
    let known = archive.transcripts.into_iter().filter_map(|(file, entry)| Some((file, entry.session?)));
    let mut sessions: Vec<Session> = known
        .filter(|(_, session)| in_scope(session))
        .map(|(file, mut session)| {
            let there = file.exists() || stored.contains(&file);
            session.id = id(session.tool, &file).filter(|_| there && session.cwd.is_dir());
            session
        })
        .collect();
    sessions.sort_by_key(|s| Reverse(s.ended));
    Ok(merge_forks(sessions))
}

/// Brings `archive` up to date with an agent's database. Returns what stands for the sessions in
/// it, and whether anything changed.
fn from_database(
    tool: Tool,
    home: &Path,
    scope: &[PathBuf],
    archive: &mut Archive,
    outdated: bool,
) -> Result<(Vec<PathBuf>, bool)> {
    let Some(database) = Database::open(tool, home)? else { return Ok((Vec::new(), false)) };
    let (mut found, mut changed) = (Vec::new(), false);
    for group in scope {
        for listed in database.sessions(group)? {
            let path = database.path(&listed.id);
            let known = archive.transcripts.get(&path).is_some_and(|e| e.modified == listed.modified);
            if outdated || !known {
                let mut talk = Talk::default();
                for message in database.messages(&listed.id)? {
                    if message.by_user {
                        talk.user(&message.text, message.time)
                    } else {
                        talk.agent(message.text)
                    }
                    talk.ended = message.time.or(talk.ended);
                }
                let session = talk.finish(tool, listed.title, listed.cwd);
                archive
                    .transcripts
                    .insert(path.clone(), Entry { modified: listed.modified, size: 0, session });
                changed = true;
            }
            found.push(path);
        }
    }
    Ok((found, changed))
}

/// omp and pi name a transcript after its start time and the session's id, the others after the
/// id alone.
fn id(tool: Tool, transcript: &Path) -> Option<String> {
    let name = transcript.file_stem()?.to_str()?;
    let id = if matches!(tool, Tool::Omp | Tool::Pi) { name.rsplit('_').next()? } else { name };
    // It ends up in a command line.
    let safe = id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| id.to_owned())
}

/// Keeps the newest of a tool's sessions with the same folder and title. Expects newest first.
fn merge_forks(sessions: Vec<Session>) -> Vec<Session> {
    let mut kept: Vec<Session> = Vec::with_capacity(sessions.len());
    for session in sessions {
        let fork = session.title.is_some()
            && kept.iter().any(|k| {
                (k.tool, &k.cwd, k.base_title()) == (session.tool, &session.cwd, session.base_title())
            });
        if !fork {
            kept.push(session);
        }
    }
    kept
}

/// Transcripts in folders named after a working directory in scope, so that other projects'
/// transcripts are never opened. Agents name the folder after the path with separators replaced,
/// which makes `techscene-x` look like `techscene/x`: `others`, folders known to be out of scope,
/// are left out. Any other look-alike is opened, then dropped by [`digest`].
fn transcripts(dir: &Path, home: &Path, scope: &[PathBuf], others: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let encode = |path: &Path| -> String {
        let path = path.to_string_lossy();
        let encoded: String = path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        format!("{}-", encoded.trim_matches('-'))
    };
    let prefixes = |dirs: &[PathBuf]| -> Vec<String> {
        let names = dirs.iter().flat_map(|d| [Some(encode(d)), d.strip_prefix(home).ok().map(encode)]);
        names.flatten().collect()
    };
    let (scope, others) = (prefixes(scope), prefixes(others));
    let folders = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        folders => folders.with_context(|| format!("can't read {}", dir.display()))?,
    };
    let mut found = Vec::new();
    for folder in folders {
        let folder = folder?;
        let name = folder.file_name().to_string_lossy().into_owned();
        let name = format!("{}-", name.trim_matches('-'));
        // The longest one fits best: with `my-app` in scope, its transcripts aren't those of `my`.
        let fit = |prefixes: &[String]| {
            prefixes.iter().filter(|p| name.starts_with(p.as_str())).map(String::len).max()
        };
        if fit(&scope) <= fit(&others) || !folder.path().is_dir() {
            continue;
        }
        for file in fs::read_dir(folder.path())? {
            let path = file?.path();
            if path.extension().is_some_and(|e| e == "jsonl") {
                found.push(path);
            }
        }
    }
    Ok(found)
}

/// The fields used from any of the three formats.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    timestamp: Option<&'a RawValue>,
    cwd: Option<PathBuf>,
    entrypoint: Option<String>,
    prompt_source: Option<String>,
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_compact_summary: bool,
    custom_title: Option<String>,
    ai_title: Option<String>,
    title: Option<String>,
    #[serde(borrow)]
    message: Option<Message<'a>>,
}

#[derive(Deserialize)]
struct Message<'a> {
    role: Option<String>,
    attribution: Option<String>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<Block>),
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

impl Message<'_> {
    fn text(&self) -> String {
        match self.content.and_then(|c| serde_json::from_str(c.get()).ok()) {
            Some(Content::Text(text)) => text,
            Some(Content::Blocks(blocks)) => {
                let texts: Vec<String> =
                    blocks.into_iter().filter(|b| b.kind == "text").filter_map(|b| b.text).collect();
                texts.join("\n")
            }
            None => String::new(),
        }
    }
}

/// What is kept of a conversation while reading it.
#[derive(Default)]
struct Talk {
    prompts: Vec<String>,
    closing: String,
    asked: Option<Timestamp>,
    ended: Option<Timestamp>,
}

impl Talk {
    fn user(&mut self, text: &str, time: Option<Timestamp>) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.asked = time.or(self.asked);
        if self.prompts.len() == PROMPTS {
            self.prompts.remove(0);
        }
        self.prompts.push(tidy(&text::clip(text, PROMPT_CHARS)));
    }

    fn agent(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.closing = text;
        }
    }

    /// `None` when one side said nothing.
    fn finish(self, tool: Tool, title: Option<String>, cwd: PathBuf) -> Option<Session> {
        let Talk { prompts, closing, asked, ended } = self;
        let ended = ended.filter(|_| !prompts.is_empty() && !closing.is_empty())?;
        let title = title.map(|t| tidy(&t).trim().to_owned()).filter(|t| !t.is_empty());
        // Redacted before clipping, so a cut can't hide the start of a secret.
        let closing = text::clip_middle(tidy(closing.trim()).trim(), CLOSING_CHARS);
        Some(Session { tool, title, cwd, ended, asked, prompts, closing, id: None })
    }
}

fn digest(tool: Tool, file: &Path, scope: &[PathBuf]) -> Result<Option<Session>> {
    let mut reader = BufReader::with_capacity(1 << 16, File::open(file)?);
    let mut buffer = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let (mut custom_title, mut auto_title) = (None, None);
    let mut talk = Talk::default();
    loop {
        buffer.clear();
        if reader.read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        // The last line may be half-written while the agent runs; unknown lines are not ours.
        let Ok(line) = serde_json::from_slice::<Line>(&buffer) else { continue };
        if cwd.is_none()
            && let Some(dir) = line.cwd
        {
            if !scope.iter().any(|group| dir.starts_with(group)) {
                return Ok(None);
            }
            cwd = Some(dir);
        }
        // One-off scripted runs, such as naming a chat, are not the user's work.
        if line.entrypoint.as_deref() == Some("sdk-cli") {
            return Ok(None);
        }
        custom_title = line.custom_title.or(custom_title);
        auto_title = line.ai_title.or(line.title).or(auto_title);
        if line.is_sidechain
            || line.is_meta
            || line.is_compact_summary
            || !matches!(&*line.kind, "user" | "assistant" | "message")
        {
            continue;
        }
        let Some(message) = line.message else { continue };
        let time = line.timestamp.and_then(|t| serde_json::from_str(t.get()).ok());
        match message.role.as_deref() {
            Some("user") => {
                let injected = line.prompt_source.as_deref() == Some("system")
                    || message.attribution.as_deref() == Some("agent");
                let text = message.text();
                let text = text.trim();
                // Tool results have no text; `<…>` and `[Request interrupted` come from the agent.
                if injected
                    || text.is_empty()
                    || text.starts_with('<')
                    || text.starts_with("[Request interrupted")
                {
                    continue;
                }
                talk.user(text, time);
            }
            Some("assistant") => talk.agent(message.text()),
            _ => continue,
        }
        talk.ended = time.or(talk.ended);
    }
    Ok(cwd.and_then(|cwd| talk.finish(tool, custom_title.or(auto_title), cwd)))
}

fn tidy(text: &str) -> String {
    text::redact(&text::clean(text))
}
