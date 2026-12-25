//! Coding-agent sessions (Claude Code, omp, pi, opencode, Hermes). Agents delete old transcripts, so
//! Sidestack keeps in its data folder what each session was called, where it ran and when. Nothing that
//! was said in it is kept.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::mem;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use jiff::{SignedDuration, Timestamp};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::databases::Database;
use crate::project::Places;
use crate::terminals::quote;
use crate::{store, text, turns};

/// Raise when [`Session`] changes: the file is written anew, and transcripts that still exist are read again.
const VERSION: u32 = 6;

/// A break this long ends a period of work.
const PAUSE: SignedDuration = SignedDuration::from_mins(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Omp,
    Pi,
    Opencode,
    Hermes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Period {
    pub from: Timestamp,
    pub to: Timestamp,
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
    /// When it was worked in, oldest first. Only its end when no more is known.
    #[serde(default)]
    pub active: Vec<Period>,
    /// When the agent ran something that mentions a commit.
    #[serde(default)]
    pub committing: Vec<Period>,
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
    /// `rules`.
    pub fn command_with(self, message: &str, rules: &Path) -> String {
        let message = quote(message);
        let flag = match self {
            Tool::Claude | Tool::Omp | Tool::Pi => {
                return self.with_rules(&format!("{} {message}", self.command()), rules);
            }
            Tool::Opencode => "--prompt",
            // Versions from before September 2026 answer it and end.
            Tool::Hermes => "chat -q",
        };
        // Only the message can hold them. The shell reads the file, which keeps the typed line short.
        let rules = quote(&rules.to_string_lossy());
        format!("{} {flag} {message}\"$(echo; echo; cat {rules})\"", self.command())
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

    /// Whether the agent was running something that can have made a commit of this time.
    pub fn may_have_committed(&self, time: Timestamp) -> bool {
        // Git leaves out fractions of a second.
        let second = time.as_second();
        self.committing.iter().any(|p| (p.from.as_second()..=p.to.as_second()).contains(&second))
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
            if session.active.is_empty() {
                session.active.push(Period { from: session.ended, to: session.ended });
            }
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
                        talk.agent(&message.text)
                    }
                    message.time.into_iter().for_each(|time| talk.worked(time));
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

/// Keeps the newest of a tool's sessions with the same folder and title, with the times of all of
/// them. Expects newest first.
fn merge_forks(sessions: Vec<Session>) -> Vec<Session> {
    let mut kept: Vec<Session> = Vec::with_capacity(sessions.len());
    for session in sessions {
        let newer = kept.iter_mut().find(|k| {
            session.title.is_some()
                && (k.tool, &k.cwd, k.base_title()) == (session.tool, &session.cwd, session.base_title())
        });
        match newer {
            Some(newer) => {
                newer.active.extend(session.active);
                newer.committing.extend(session.committing);
            }
            None => kept.push(session),
        }
    }
    for session in &mut kept {
        session.active = join(mem::take(&mut session.active));
    }
    kept
}

/// Sorts them, and joins those without a real break in between.
fn join(mut periods: Vec<Period>) -> Vec<Period> {
    periods.sort_by_key(|p| p.from);
    periods.dedup_by(|next, last| {
        let goes_on = next.from.duration_since(last.to) < PAUSE;
        if goes_on {
            last.to = last.to.max(next.to);
        }
        goes_on
    });
    periods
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
    /// Claude Code's mark for what a fork copied from the other session.
    forked_from: Option<IgnoredAny>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    title: Option<String>,
    #[serde(borrow)]
    message: Option<Message<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message<'a> {
    role: Option<String>,
    attribution: Option<String>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    /// The call that this is the result of, in omp and pi.
    tool_call_id: Option<String>,
}

#[derive(Default, Deserialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    /// These three are of a call to a tool.
    id: Option<String>,
    name: Option<String>,
    #[serde(borrow, alias = "arguments")]
    input: Option<&'a RawValue>,
    /// The call that this is the result of, in Claude Code.
    tool_use_id: Option<String>,
}

impl<'a> Message<'a> {
    fn blocks(&self) -> Vec<Block<'a>> {
        let Some(content) = self.content.map(RawValue::get) else { return Vec::new() };
        if content.starts_with('"') {
            return vec![Block {
                kind: "text".into(),
                text: serde_json::from_str(content).ok(),
                ..Block::default()
            }];
        }
        serde_json::from_str(content).unwrap_or_default()
    }
}

impl Block<'_> {
    /// Whether it calls a tool that may commit, also through a script or a tool of the agent's own.
    fn may_commit(&self) -> bool {
        matches!(&*self.kind, "toolCall" | "tool_use")
            // While a question is open, the user may commit.
            && !self.name.as_deref().is_some_and(|name| turns::ASKING.contains(&name))
            && self.input.is_some_and(|input| input.get().contains("commit"))
    }
}

fn text_of(blocks: Vec<Block>) -> String {
    let texts: Vec<String> = blocks.into_iter().filter(|b| b.kind == "text").filter_map(|b| b.text).collect();
    texts.join("\n")
}

/// What matters of a conversation while reading it.
#[derive(Default)]
struct Talk {
    user_spoke: bool,
    agent_spoke: bool,
    asked: Option<Timestamp>,
    ended: Option<Timestamp>,
    active: Vec<Period>,
    committing: Vec<Period>,
    /// Calls without a result so far, by their place in `committing`.
    calls: HashMap<String, usize>,
}

impl Talk {
    fn worked(&mut self, time: Timestamp) {
        match self.active.last_mut() {
            Some(last) if last.from <= time && time.duration_since(last.to) < PAUSE => {
                last.to = last.to.max(time);
            }
            _ => self.active.push(Period { from: time, to: time }),
        }
    }

    /// Notes from when to when the calls run that may commit. `answered` is one whose result came.
    fn follow_calls(&mut self, blocks: &[Block], answered: Option<&str>, time: Timestamp) {
        for block in blocks.iter().filter(|block| block.may_commit()) {
            if let Some(id) = &block.id {
                self.calls.insert(id.clone(), self.committing.len());
                self.committing.push(Period { from: time, to: time });
            }
        }
        for id in blocks.iter().filter_map(|block| block.tool_use_id.as_deref()).chain(answered) {
            if let Some(call) = self.calls.remove(id) {
                self.committing[call].to = time;
            }
        }
    }

    fn user(&mut self, text: &str, time: Option<Timestamp>) {
        if !text.trim().is_empty() {
            self.user_spoke = true;
            self.asked = time.or(self.asked);
        }
    }

    fn agent(&mut self, text: &str) {
        self.agent_spoke |= !text.trim().is_empty();
    }

    /// `None` when one side said nothing.
    fn finish(self, tool: Tool, title: Option<String>, cwd: PathBuf) -> Option<Session> {
        let ended = self.ended.filter(|_| self.user_spoke && self.agent_spoke)?;
        let title = title.map(|title| text::redact(&text::clean(&title)).trim().to_owned());
        let title = title.filter(|title| !title.is_empty());
        let (active, committing) = (join(self.active), self.committing);
        Some(Session { tool, title, cwd, ended, asked: self.asked, active, committing, id: None })
    }
}

fn digest(tool: Tool, file: &Path, scope: &[PathBuf]) -> Result<Option<Session>> {
    let mut reader = BufReader::with_capacity(1 << 16, File::open(file)?);
    let mut buffer = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut began: Option<Timestamp> = None;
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
        let time = || line.timestamp.and_then(|t| serde_json::from_str::<Timestamp>(t.get()).ok());
        if line.kind == "session" {
            began = time();
        }
        if line.is_sidechain
            || line.is_meta
            || line.is_compact_summary
            || !matches!(&*line.kind, "user" | "assistant" | "message")
        {
            continue;
        }
        let time = time();
        let Some(message) = line.message else { continue };
        let blocks = match message.role.as_deref() {
            Some("user" | "assistant") => message.blocks(),
            _ => Vec::new(),
        };
        // A fork begins with a copy of the other session, which did that work. In omp and pi, only
        // the times tell.
        let copied = line.forked_from.is_some() || time.is_some_and(|time| Some(time) < began);
        if let Some(time) = time.filter(|_| !copied) {
            talk.worked(time);
            talk.follow_calls(&blocks, message.tool_call_id.as_deref(), time);
        }
        match message.role.as_deref() {
            Some("user") => {
                let injected = line.prompt_source.as_deref() == Some("system")
                    || message.attribution.as_deref() == Some("agent");
                let text = text_of(blocks);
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
            Some("assistant") => talk.agent(&text_of(blocks)),
            _ => continue,
        }
        talk.ended = time.or(talk.ended);
    }
    Ok(cwd.and_then(|cwd| talk.finish(tool, custom_title.or(auto_title), cwd)))
}
