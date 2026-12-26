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
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use jiff::{SignedDuration, Timestamp};
use regex::Regex;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::agents::State;
use crate::databases::{self, Database};
use crate::git::Diff;
use crate::project::Places;
use crate::terminals::quote;
use crate::{store, text, todo, turns};

/// Raise when [`Session`] changes: the file is written anew, and transcripts that still exist are read again.
const VERSION: u32 = 6;

/// How long a call counts that has no result: it is still running, or its agent was stopped.
const UNANSWERED: SignedDuration = SignedDuration::from_mins(10);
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
    /// Its transcripts, the newest first: several when forks are shown as one. What an agent keeps in
    /// a database is named as if it was a file in there.
    #[serde(skip)]
    pub sources: Vec<PathBuf>,
}

/// Something the user wrote in a session, and what came of it.
#[derive(Debug, Clone)]
pub struct Turn {
    pub time: Timestamp,
    pub question: String,
    /// The last thing the agent said about it, as Markdown. Empty when it said nothing yet.
    pub answer: String,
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
    /// Whether another version wrote it, so that all that is still there has to be read again.
    #[serde(skip)]
    outdated: bool,
    /// Whether it has to be written.
    #[serde(skip)]
    changed: bool,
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
    let mut archive = Archive::open(&file, places.paths().map(Path::to_owned).collect())?;
    archive.read_transcripts(home)?;
    let mut stored = HashSet::new();
    for tool in [Tool::Opencode, Tool::Hermes] {
        match archive.read_database(tool, home) {
            Ok(found) => stored.extend(found),
            // Its layout may change with any update, which must not hide everything else.
            Err(e) => eprintln!("sidestack: can't read sessions of {}: {e:#}", tool.label()),
        }
    }
    if archive.changed {
        store::write(&file, &archive)?;
    }
    let mut sessions = archive.sessions(&stored);
    sessions.sort_by_key(|s| Reverse(s.ended));
    Ok(merge_forks(sessions))
}

impl Archive {
    /// What `file` has kept, to go on with in the folders `scope`.
    fn open(file: &Path, scope: Vec<PathBuf>) -> Result<Archive> {
        let mut archive: Archive = store::read(file)?.unwrap_or_default();
        archive.outdated = archive.version != VERSION;
        archive.changed = archive.outdated;
        archive.version = VERSION;
        if archive.folders != scope {
            // What was from another folder may now be of interest.
            archive.transcripts.retain(|_, entry| entry.session.is_some());
            archive.folders = scope;
            archive.changed = true;
        }
        Ok(archive)
    }

    /// Whether what is there now was read already.
    fn knows(&self, path: &Path, modified: u64, size: u64) -> bool {
        let known = self.transcripts.get(path);
        !self.outdated && known.is_some_and(|entry| (entry.modified, entry.size) == (modified, size))
    }

    fn put(&mut self, path: PathBuf, entry: Entry) {
        self.transcripts.insert(path, entry);
        self.changed = true;
    }

    /// Reads the transcripts that are new or went on.
    fn read_transcripts(&mut self, home: &Path) -> Result<()> {
        let parents: BTreeSet<&Path> = self.folders.iter().filter_map(|dir| dir.parent()).collect();
        let beside = parents.into_iter().filter_map(|dir| fs::read_dir(dir).ok());
        let beside = beside.flat_map(|dir| dir.flatten().map(|entry| entry.path()));
        let others: Vec<PathBuf> = beside.filter(|path| !self.folders.contains(path)).collect();
        for (tool, dir) in [
            (Tool::Claude, ".claude/projects"),
            (Tool::Omp, ".omp/agent/sessions"),
            (Tool::Pi, ".pi/agent/sessions"),
        ] {
            for path in transcripts(&home.join(dir), home, &self.folders, &others)? {
                let meta = fs::metadata(&path)?;
                let modified = meta.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
                if !self.knows(&path, modified, meta.len()) {
                    let session = digest(tool, &path, &self.folders)
                        .with_context(|| format!("can't read {}", path.display()))?;
                    self.put(path, Entry { modified, size: meta.len(), session });
                }
            }
        }
        Ok(())
    }

    /// Reads the sessions in an agent's database that are new or went on. Returns what stands for all in it.
    fn read_database(&mut self, tool: Tool, home: &Path) -> Result<Vec<PathBuf>> {
        let Some(database) = Database::open(tool, home)? else { return Ok(Vec::new()) };
        let listed = self.folders.iter().map(|dir| database.sessions(dir)).collect::<Result<Vec<_>>>()?;
        let mut found = Vec::new();
        for listed in listed.into_iter().flatten() {
            let path = database.path(&listed.id);
            if !self.knows(&path, listed.modified, 0) {
                let mut talk = Talk::default();
                talk.listen(database.messages(&listed.id)?);
                let session = talk.finish(tool, listed.title, listed.cwd);
                self.put(path.clone(), Entry { modified: listed.modified, size: 0, session });
            }
            found.push(path);
        }
        Ok(found)
    }

    /// All sessions run in the folders. `stored` is what stands for those in databases.
    fn sessions(self, stored: &HashSet<PathBuf>) -> Vec<Session> {
        let Archive { folders, transcripts, .. } = self;
        let known = transcripts.into_iter().filter_map(|(file, entry)| Some((file, entry.session?)));
        known
            .filter(|(_, session)| folders.iter().any(|dir| session.cwd.starts_with(dir)))
            .map(|(file, mut session)| {
                let there = file.exists() || stored.contains(&file);
                session.id = id(session.tool, &file).filter(|_| there && session.cwd.is_dir());
                session.sources.push(file);
                if session.active.is_empty() {
                    session.active.push(Period { from: session.ended, to: session.ended });
                }
                session
            })
            .collect()
    }
}

/// What the agent's own files tell about a session. Read each time, because nothing of it is kept.
/// Empty when the agent has deleted them.
#[derive(Default)]
pub struct Recalled {
    /// Oldest first.
    pub turns: Vec<Turn>,
    /// The changes made with the agent's tools for that. What commands changed isn't noted.
    pub edits: Vec<Edit>,
    /// What the agent asked with its tool for questions, while there is no answer.
    pub questions: Vec<String>,
    /// How the last turn went. `Working` when it isn't over, though the agent may be closed.
    pub state: Option<State>,
    /// In dollars. `None` when the agent didn't note all of it.
    pub cost: Option<f64>,
}

/// A change of a file.
pub struct Edit {
    pub path: PathBuf,
    pub time: Timestamp,
    /// Only for files with tickets, and only when the agent noted it.
    pub diff: Diff,
}

pub fn recall(home: &Path, session: &Session) -> Result<Recalled> {
    let mut all = Recalled { cost: Some(0.0), ..Recalled::default() };
    let database = Database::open(session.tool, home)?;
    for (i, source) in session.sources.iter().enumerate() {
        let mut notes = Notes::default();
        let mut state = None;
        if let Some(database) = &database {
            let id = source.file_name().unwrap_or_default().to_string_lossy();
            let mut talk = Talk { notes: Some(notes), ..Talk::default() };
            talk.listen(database.messages(&id)?);
            notes = talk.notes.unwrap_or_default();
            // Its layout may change with any update, and the rest is worth showing without it.
            state = database.state_of(&id).ok().flatten();
        } else if source.exists() {
            let error = || format!("can't read {}", source.display());
            notes = Notes::read(source, std::slice::from_ref(&session.cwd), false).with_context(error)?;
            for helper in helpers(&source.with_extension(""), 2) {
                let helper = Notes::read(&helper, &["/".into()], true).with_context(error)?;
                all.edits.extend(helper.edits);
                if !notes.is_added_up {
                    // Otherwise that includes them.
                    (notes.cost, notes.is_unpriced) =
                        (notes.cost + helper.cost, notes.is_unpriced || helper.is_unpriced);
                }
            }
            state = turns::last(source).with_context(error)?.map(|(state, _)| state);
        } else {
            notes.is_unpriced = true;
        }
        if i == 0 {
            (all.state, all.questions) = (state, notes.asks.into_iter().flat_map(|(_, asks)| asks).collect());
        }
        all.turns.extend(notes.turns);
        all.edits.extend(notes.edits);
        all.cost = all.cost.filter(|_| !notes.is_unpriced).map(|cost| cost + notes.cost);
    }
    // What a fork copied is there twice, or belongs to a session that is shown on its own.
    all.turns.retain(|turn| session.active.iter().any(|p| (p.from..=p.to).contains(&turn.time)));
    all.turns.sort_by_key(|turn| turn.time);
    all.turns.dedup_by_key(|turn| turn.time);
    for turn in &mut all.turns {
        (turn.question, turn.answer) = (shown(&turn.question), shown(&turn.answer));
    }
    // One that costs nothing isn't worth a word, and maybe nobody counted.
    all.cost = all.cost.filter(|cost| *cost > 0.0);
    Ok(all)
}

/// Transcripts of subagents, which agents keep in a folder named after the session's own.
fn helpers(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if path.is_dir() && depth > 0 {
            found.extend(helpers(&path, depth - 1));
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            found.push(path);
        }
    }
    found
}

/// What is read only when the user opens a session, because it isn't kept.
#[derive(Default)]
struct Notes {
    turns: Vec<Turn>,
    edits: Vec<Edit>,
    /// Questions without an answer so far, by the call they were asked with.
    asks: Vec<(String, Vec<String>)>,
    cost: f64,
    /// Whether some of the work has no price.
    is_unpriced: bool,
    /// Whether the agent itself added up the cost.
    is_added_up: bool,
    /// Whether this is the transcript of a subagent.
    is_helper: bool,
}

impl Notes {
    fn read(file: &Path, scope: &[PathBuf], is_helper: bool) -> Result<Notes> {
        let mut talk = Talk { notes: Some(Notes { is_helper, ..Notes::default() }), ..Talk::default() };
        read(file, scope, &mut talk)?;
        Ok(talk.notes.unwrap_or_default())
    }

    /// Takes in what a line says about costs, if it isn't part of the conversation.
    fn count(&mut self, line: &Line, about: &About) {
        if let Some(total) = line.total_cost {
            // It is written now and then, so what comes later isn't in it.
            (self.cost, self.is_unpriced) = (total, line.has_unknown_model_cost);
            self.is_added_up = true;
        } else if line.kind == "model_usage" && !about.has_copied(line, line.time()) {
            self.spend(line.usage);
        }
    }

    /// Notes what a message cost, and what it says that a tool did.
    fn note_work(&mut self, line: &Line, message: &Message, time: Timestamp) {
        if message.role.as_deref() == Some("assistant") {
            self.spend(message.usage);
        }
        let edits = |name: &str| matches!(name, "edit" | "write" | "ast_edit");
        let edited = message.tool_name.as_deref().is_some_and(edits) && !message.is_error;
        if let Some(result) = line.tool_use_result.or(message.details.filter(|_| edited)) {
            self.note_edits(result, time);
        }
    }

    /// Notes what a message asks the user, and forgets what it answers. `answered` is the call that it is
    /// the result of.
    fn follow_questions(&mut self, blocks: &[Block], answered: Option<&str>) {
        for block in blocks.iter().filter(|block| block.asks()) {
            if let (Some(id), Some(input)) = (&block.id, block.input) {
                self.asks.push((id.clone(), asked(input.get())));
            }
        }
        self.asks.retain(|(id, _)| {
            let id = Some(id.as_str());
            answered != id && blocks.iter().all(|block| block.tool_use_id.as_deref() != id)
        });
    }

    /// Adds the cost of something the agent asked its model.
    fn spend(&mut self, usage: Option<&RawValue>) {
        #[derive(Deserialize)]
        struct Usage {
            cost: Option<Cost>,
        }
        #[derive(Deserialize)]
        struct Cost {
            total: Option<f64>,
        }
        let usage: Option<Usage> = usage.and_then(|usage| serde_json::from_str(usage.get()).ok());
        match usage.and_then(|usage| usage.cost?.total) {
            Some(cost) => self.cost += cost,
            None => self.is_unpriced = true,
        }
    }

    /// Notes what a tool did to files, as omp, pi (`details`) and Claude Code put it in its result.
    fn note_edits(&mut self, result: &RawValue, time: Timestamp) {
        let Ok(result) = serde_json::from_str::<Changed>(result.get()) else { return };
        let mut note = |path: PathBuf, lines: Vec<&str>| {
            let mut diff = Diff::default();
            if path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(todo::FILE)) {
                lines.into_iter().for_each(|line| diff.note(&without_number(line)));
            }
            self.edits.push(Edit { path, time, diff });
        };
        if let (Some(path), Some(patch)) = (result.file_path, &result.structured_patch) {
            if patch.is_empty() {
                // A new file.
                let lines: Vec<String> = result
                    .content
                    .iter()
                    .flat_map(|text| text.lines())
                    .map(|line| format!("+{line}"))
                    .collect();
                return note(path, lines.iter().map(String::as_str).collect());
            }
            return note(path, patch.iter().flat_map(|part| &part.lines).map(String::as_str).collect());
        }
        let one = result.path.or(result.resolved_path).map(|path| ChangedFile { path, diff: result.diff });
        for file in result.per_file_results.unwrap_or_default().into_iter().chain(one) {
            note(file.path, file.diff.as_deref().unwrap_or_default().lines().collect());
        }
    }
}

/// omp writes `+12|text` where others write `+text`.
fn without_number(line: &str) -> Cow<'_, str> {
    let numbered = line.split_at_checked(1).and_then(|(sign, rest)| {
        let (number, text) = rest.split_once('|')?;
        let is_number = !number.is_empty() && number.trim().chars().all(|c| c.is_ascii_digit());
        is_number.then(|| format!("{sign}{text}"))
    });
    numbered.map_or(Cow::Borrowed(line), Cow::Owned)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    /// These are Claude Code's, `content` only for a whole file.
    file_path: Option<PathBuf>,
    structured_patch: Option<Vec<Patch>>,
    content: Option<String>,
    /// The rest is omp's: a file it wrote, one it edited, or several.
    resolved_path: Option<PathBuf>,
    path: Option<PathBuf>,
    diff: Option<String>,
    per_file_results: Option<Vec<ChangedFile>>,
}

#[derive(Deserialize)]
struct Patch {
    #[serde(default)]
    lines: Vec<String>,
}

#[derive(Deserialize)]
struct ChangedFile {
    path: PathBuf,
    diff: Option<String>,
}

/// What an agent asks with its tool for questions, in the user's words for it: Claude Code sends
/// `questions`, omp a form as HTML.
fn asked(input: &str) -> Vec<String> {
    static LEGEND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<legend[^>]*>(.*?)</legend>").expect("valid pattern"));
    #[derive(Deserialize)]
    struct Input {
        questions: Option<Vec<Question>>,
        html: Option<String>,
    }
    #[derive(Deserialize)]
    struct Question {
        question: String,
    }
    let Ok(input) = serde_json::from_str::<Input>(input) else { return Vec::new() };
    let html = input.html.unwrap_or_default();
    let listed = input.questions.into_iter().flatten().map(|question| shown(&question.question));
    let mut asked: Vec<String> =
        listed.chain(LEGEND.captures_iter(&html).map(|legend| shown(&text::unmarked(&legend[1])))).collect();
    if asked.is_empty() {
        asked.push(text::clip(&shown(&text::unmarked(&html)), 300));
    }
    asked.retain(|question| !question.is_empty());
    asked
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
                newer.sources.extend(session.sources);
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
    /// What omp asked a model beside the conversation, such as for a title.
    #[serde(borrow)]
    usage: Option<&'a RawValue>,
    /// What the session has cost so far, by Claude Code.
    #[serde(rename = "totalCostUSD")]
    total_cost: Option<f64>,
    #[serde(default)]
    has_unknown_model_cost: bool,
    /// What a tool did, by Claude Code.
    #[serde(borrow)]
    tool_use_result: Option<&'a RawValue>,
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

impl Line<'_> {
    fn time(&self) -> Option<Timestamp> {
        serde_json::from_str(self.timestamp?.get()).ok()
    }

    /// Whether it belongs to the conversation of its transcript, which may be that of a subagent.
    fn is_said(&self, by_helper: bool) -> bool {
        matches!(&*self.kind, "user" | "assistant" | "message")
            && (by_helper || !self.is_sidechain)
            && !self.is_meta
            && !self.is_compact_summary
    }

    /// Whether the user wrote `text`, which is what the message says in their name.
    fn is_typed(&self, message: &Message, text: &str) -> bool {
        let is_injected = self.prompt_source.as_deref() == Some("system")
            || message.attribution.as_deref() == Some("agent");
        // Tool results have no text; `<…>` and `[Request interrupted` come from the agent.
        !(is_injected || text.is_empty() || text.starts_with('<') || text.starts_with("[Request interrupted"))
    }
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
    tool_name: Option<String>,
    #[serde(default)]
    is_error: bool,
    /// What the tool did, by omp and pi.
    #[serde(borrow)]
    details: Option<&'a RawValue>,
    #[serde(borrow)]
    usage: Option<&'a RawValue>,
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
    /// What the user or the agent said. Empty for others, such as tools in omp and pi.
    fn blocks(&self) -> Vec<Block<'a>> {
        let is_said = matches!(self.role.as_deref(), Some("user" | "assistant"));
        let Some(content) = self.content.filter(|_| is_said).map(RawValue::get) else { return Vec::new() };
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
    fn is_call(&self) -> bool {
        matches!(&*self.kind, "toolCall" | "tool_use")
    }

    /// Whether it calls the tool for questions to the user.
    fn asks(&self) -> bool {
        self.is_call() && self.name.as_deref().is_some_and(|name| turns::ASKING.contains(&name))
    }

    /// Whether it calls a tool that may commit, also through a script or a tool of the agent's own.
    fn may_commit(&self) -> bool {
        // While a question is open, the user may commit.
        self.is_call() && !self.asks() && self.input.is_some_and(|input| input.get().contains("commit"))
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
    /// `None` when nobody wants to know.
    notes: Option<Notes>,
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
        if text.trim().is_empty() {
            return;
        }
        self.user_spoke = true;
        self.asked = time.or(self.asked);
        if let (Some(notes), Some(time)) = (&mut self.notes, time) {
            notes.turns.push(Turn { time, question: text.to_owned(), answer: String::new() });
            // That is an answer, too.
            notes.asks.clear();
        }
    }

    fn agent(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.agent_spoke = true;
        if let Some(turn) = self.notes.as_mut().and_then(|notes| notes.turns.last_mut()) {
            turn.answer.clear();
            turn.answer.push_str(text);
        }
    }

    /// Takes in a message of a transcript.
    fn hear(&mut self, line: &Line, message: &Message, about: &About) {
        let time = line.time();
        let blocks = message.blocks();
        let answered = message.tool_call_id.as_deref();
        let own = time.filter(|_| !about.has_copied(line, time));
        if let Some(time) = own {
            self.worked(time);
            self.follow_calls(&blocks, answered, time);
        }
        if let Some(notes) = &mut self.notes {
            own.into_iter().for_each(|time| notes.note_work(line, message, time));
            notes.follow_questions(&blocks, answered);
        }
        let text = text_of(blocks);
        match message.role.as_deref() {
            Some("user") if line.is_typed(message, text.trim()) => self.user(text.trim(), time),
            Some("assistant") => self.agent(&text),
            _ => return,
        }
        self.ended = time.or(self.ended);
    }

    /// Takes in what an agent keeps in a database.
    fn listen(&mut self, messages: Vec<databases::Message>) {
        for message in messages {
            if message.by_user {
                self.user(&message.text, message.time)
            } else {
                self.agent(&message.text);
                if let Some(notes) = &mut self.notes {
                    notes.cost += message.cost.unwrap_or_default();
                    notes.is_unpriced |= message.cost.is_none();
                }
            }
            message.time.into_iter().for_each(|time| self.worked(time));
            self.ended = message.time.or(self.ended);
        }
    }

    /// `None` when one side said nothing.
    fn finish(self, tool: Tool, title: Option<String>, cwd: PathBuf) -> Option<Session> {
        let ended = self.ended.filter(|_| self.user_spoke && self.agent_spoke)?;
        let title = title.map(|title| shown(&title)).filter(|title| !title.is_empty());
        let (active, mut committing) = (join(self.active), self.committing);
        for call in self.calls.into_values() {
            committing[call].to += UNANSWERED;
        }
        Some(Session {
            tool,
            title,
            cwd,
            ended,
            asked: self.asked,
            active,
            committing,
            id: None,
            sources: Vec::new(),
        })
    }
}

/// `text` without what must not be on screen.
fn shown(text: &str) -> String {
    text::redact(&text::clean(text)).trim().to_owned()
}

fn digest(tool: Tool, file: &Path, scope: &[PathBuf]) -> Result<Option<Session>> {
    let mut talk = Talk::default();
    let about = read(file, scope, &mut talk)?;
    Ok(about.and_then(|(cwd, title)| talk.finish(tool, title, cwd)))
}

/// What a transcript says about its session.
#[derive(Default)]
struct About {
    cwd: Option<PathBuf>,
    /// Only in omp and pi.
    began: Option<Timestamp>,
    custom_title: Option<String>,
    auto_title: Option<String>,
}

impl About {
    /// Takes in a line. False when the session isn't the user's or not from a folder in `scope`.
    fn note(&mut self, line: &mut Line, scope: &[PathBuf]) -> bool {
        if self.cwd.is_none()
            && let Some(dir) = line.cwd.take()
        {
            if !scope.iter().any(|group| dir.starts_with(group)) {
                return false;
            }
            self.cwd = Some(dir);
        }
        // One-off scripted runs, such as naming a chat, are not the user's work.
        if line.entrypoint.as_deref() == Some("sdk-cli") {
            return false;
        }
        self.custom_title = line.custom_title.take().or(self.custom_title.take());
        self.auto_title = line.ai_title.take().or(line.title.take()).or(self.auto_title.take());
        if line.kind == "session" {
            self.began = line.time();
        }
        true
    }

    /// Whether a line of this time is from another session, which did that work: a fork begins with a copy
    /// of it. In omp and pi, only the times tell.
    fn has_copied(&self, line: &Line, time: Option<Timestamp>) -> bool {
        line.forked_from.is_some() || time.is_some_and(|time| Some(time) < self.began)
    }
}

/// Takes in a transcript. Returns the folder and title of the session, or `None` when it isn't the
/// user's or not from a folder in `scope`.
fn read(file: &Path, scope: &[PathBuf], talk: &mut Talk) -> Result<Option<(PathBuf, Option<String>)>> {
    let mut reader = BufReader::with_capacity(1 << 16, File::open(file)?);
    let mut buffer = Vec::new();
    let mut about = About::default();
    let is_helper = talk.notes.as_ref().is_some_and(|notes| notes.is_helper);
    loop {
        buffer.clear();
        if reader.read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        // The last line may be half-written while the agent runs; unknown lines are not ours.
        let Ok(mut line) = serde_json::from_slice::<Line>(&buffer) else { continue };
        if !about.note(&mut line, scope) {
            return Ok(None);
        }
        if let Some(notes) = &mut talk.notes {
            notes.count(&line, &about);
        }
        if let Some(message) = line.message.as_ref().filter(|_| line.is_said(is_helper)) {
            talk.hear(&line, message, &about);
        }
    }
    let title = about.custom_title.or(about.auto_title);
    Ok(about.cwd.map(|cwd| (cwd, title)))
}
