//! Keys and tokens where they don't belong: in a project's files, in its commits and in the sessions of its agents. Only
//! what kind of secret it is, where and since when leaves this module.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde::Deserialize;

use super::patterns::{Found, keys, keys_and_passwords};
use crate::databases::Database;
use crate::docs::is_noise;
use crate::facts::Facts;
use crate::git::{self, Blob, Commit};
use crate::scope::LARGE;
use crate::sessions::{Session, helpers};
use crate::tools::Tool;
use crate::{parallel, store};

/// In a comment on the line of a made-up secret, or the one above, this takes it off the list.
pub const HARMLESS: &str = "not a secret";
/// The same for other programs that look for secrets.
const HARMLESS_ELSEWHERE: &str = "gitleaks:allow";
/// Where agents keep what they may do and use in a project.
const SETTINGS: [&str; 9] = [
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".mcp.json",
    ".cursor/mcp.json",
    ".vscode/mcp.json",
    ".codex/config.toml",
    ".gemini/settings.json",
    ".omp/settings.json",
    ".omp/mcp.json",
];
/// The marks of those that the user has revoked, in the data folder.
const REVOKED: &str = "revoked.json";

#[derive(Debug, Default)]
pub struct Secrets {
    /// The worst first.
    pub leaks: Vec<Leak>,
    /// Those that the user says don't work anymore.
    pub revoked: Vec<Leak>,
    /// Files made for secrets that could get into a commit.
    pub open: Vec<Open>,
    pub searched: Searched,
}

/// Where there was something to look through.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Searched {
    pub files: usize,
    pub commits: usize,
    pub sessions: usize,
    /// Sessions that are there, but can't be read.
    pub unread: usize,
}

/// A secret, and all places it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leak {
    pub kind: &'static str,
    /// Tells it from others. It doesn't lead back to the secret.
    pub mark: String,
    /// The worst first.
    pub places: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    File {
        path: String,
        line: usize,
    },
    /// The first commit that has it in this file.
    Commit {
        commit: Commit,
        /// Empty when it is in the message.
        path: String,
        /// Whether a remote has the commit, as of the last fetch.
        is_pushed: bool,
    },
    Session {
        tool: Tool,
        title: Option<String>,
        /// What tells the session from others.
        source: PathBuf,
        /// When it first was in there.
        time: Option<Timestamp>,
    },
}

/// A file such as `.env`, with values in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub path: String,
    /// How many values are secret, by their names.
    pub values: usize,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// It is in the repository.
    Committed,
    /// Git would take it into the next commit that has everything.
    NotIgnored,
    /// Nothing says that it should stay out of a repository, once there is one.
    NoGit,
}

impl Place {
    /// How far it got, the furthest first.
    fn rank(&self) -> usize {
        match self {
            Place::Commit { is_pushed: true, .. } => 0,
            Place::Commit { .. } => 1,
            Place::File { .. } => 2,
            Place::Session { .. } => 3,
        }
    }

    pub fn time(&self) -> Option<Timestamp> {
        match self {
            Place::File { .. } => None,
            Place::Commit { commit, .. } => Some(commit.authored),
            Place::Session { time, .. } => *time,
        }
    }

    /// Whether both are the same as far as anybody has to know: once for each file, for each file in the commits, and for
    /// each session.
    fn is_same(&self, other: &Place) -> bool {
        match (self, other) {
            (Place::Commit { path, .. }, Place::Commit { path: other, .. }) => path == other,
            (Place::Session { source, .. }, Place::Session { source: other, .. }) => source == other,
            _ => self == other,
        }
    }
}

impl Leak {
    /// Whether editing files isn't enough to be rid of it.
    pub fn is_kept(&self) -> bool {
        self.places.iter().any(|place| !matches!(place, Place::File { .. }))
    }

    pub fn is_pushed(&self) -> bool {
        self.places.iter().any(|place| place.rank() == 0)
    }
}

/// Marks of the secrets that the user has revoked.
pub(crate) fn revoked(data: &Path) -> Result<BTreeSet<String>> {
    Ok(store::read(&data.join(REVOKED))?.unwrap_or_default())
}

/// Notes that the user has revoked a secret, or that they haven't after all.
pub(crate) fn revoke(data: &Path, mark: &str, is_revoked: bool) -> Result<()> {
    let mut all = revoked(data)?;
    let is_new = if is_revoked { all.insert(mark.into()) } else { all.remove(mark) };
    if is_new { store::write(&data.join(REVOKED), &all) } else { Ok(()) }
}

/// Looks through all of a project. `revoked` are the marks of those the user is done with.
pub(crate) fn read(home: &Path, facts: &Facts, revoked: &BTreeSet<String>) -> Result<Secrets> {
    let mut search = Search::default();
    search.files(facts)?;
    search.settings(&facts.project.path);
    if facts.git.as_ref().is_some_and(|git| git.last_commit.is_some()) {
        search.commits(&facts.project.path)?;
    }
    search.sessions(home, &facts.sessions)?;
    let Search { mut leaks, harmless, open, searched } = search;
    leaks.retain(|leak| !harmless.contains(&leak.mark));
    for leak in &mut leaks {
        leak.places.sort_by_key(|place| (place.rank(), Reverse(place.time())));
    }
    leaks.sort_by_key(|leak| (leak.places[0].rank(), Reverse(leak.places[0].time())));
    let (revoked, leaks) = leaks.into_iter().partition(|leak| revoked.contains(&leak.mark));
    Ok(Secrets { leaks, revoked, open, searched })
}

/// Those in files that are committed or could be.
pub(crate) fn in_files(facts: &Facts, revoked: &BTreeSet<String>) -> Result<Vec<Leak>> {
    let mut search = Search::default();
    search.files(facts)?;
    Ok(search.left(revoked))
}

/// What kinds of them a text has.
pub(crate) fn kinds_in(text: &str) -> Vec<&'static str> {
    keys(text.as_bytes()).into_iter().map(|key| key.kind).collect()
}

/// Those that the next commit in the repository `dir` brings, whatever is on disk. One that was in a file already isn't
/// new, also when it moves to another one.
pub(crate) fn staged(dir: &Path, revoked: &BTreeSet<String>) -> Result<Vec<Leak>> {
    let mut before = HashSet::new();
    for commit in git::parents(dir) {
        before.extend(git::tree(dir, commit)?);
    }
    let now: HashSet<Blob> = git::staged(dir)?.into_iter().collect();
    let read = |blobs: HashSet<&Blob>| -> Result<Vec<(String, String)>> {
        let blobs: Vec<&Blob> = blobs.into_iter().filter(|blob| blob.size <= LARGE).collect();
        let texts = git::contents(dir, &blobs.iter().map(|blob| &*blob.hash).collect::<Vec<_>>())?;
        let texts = blobs.iter().zip(texts).filter_map(|(blob, text)| Some((blob.path.clone(), text?)));
        Ok(texts.collect())
    };
    let mut search = Search::default();
    for (_, text) in read(before.difference(&now).collect())? {
        search.harmless.extend(keys(text.as_bytes()).into_iter().map(|key| key.mark));
    }
    for (path, text) in read(now.difference(&before).collect())? {
        search.add_spots(&path, in_text(text.as_bytes(), keys));
    }
    Ok(search.left(revoked))
}

/// Those in the commits that these revisions of git stand for.
pub(crate) fn outgoing(dir: &Path, revisions: &[&str], revoked: &BTreeSet<String>) -> Result<Vec<Leak>> {
    let mut search = Search::default();
    git::each_addition(dir, revisions, |commit, path, text| {
        for (found, _, is_harmless) in in_text(text.as_bytes(), keys) {
            if is_harmless {
                search.harmless.insert(found.mark.clone());
            }
            search.add(found, Place::Commit { commit: commit.clone(), path: path.into(), is_pushed: false });
        }
    })?;
    Ok(search.left(revoked))
}

#[derive(Default)]
struct Search {
    leaks: Vec<Leak>,
    /// Marks of those that a comment calls harmless, and for a commit of those that were there before.
    harmless: HashSet<String>,
    open: Vec<Open>,
    searched: Searched,
}

/// A secret in a file, with its line, and whether a comment calls it harmless.
type Spot = (Found, usize, bool);

impl Search {
    fn add(&mut self, Found { kind, mark, .. }: Found, place: Place) {
        let known = self.leaks.iter_mut().find(|leak| leak.mark == mark);
        let Some(leak) = known else { return self.leaks.push(Leak { kind, mark, places: vec![place] }) };
        if !leak.places.iter().any(|known| known.is_same(&place)) {
            leak.places.push(place);
        }
    }

    /// Those that somebody has to take care of, by their place.
    fn left(self, revoked: &BTreeSet<String>) -> Vec<Leak> {
        let Search { mut leaks, harmless, .. } = self;
        leaks.retain(|leak| !harmless.contains(&leak.mark) && !revoked.contains(&leak.mark));
        let first = |leak: &Leak| match &leak.places[..] {
            [Place::File { path, line }, ..] => (path.clone(), *line),
            _ => Default::default(),
        };
        leaks.sort_by_cached_key(first);
        leaks
    }

    fn add_spots(&mut self, path: &str, spots: Vec<Spot>) {
        for (found, line, is_harmless) in spots {
            if is_harmless {
                self.harmless.insert(found.mark.clone());
            }
            self.add(found, Place::File { path: path.into(), line });
        }
    }

    /// Files that are committed or could be. What git ignores is where secrets belong.
    fn files(&mut self, facts: &Facts) -> Result<()> {
        let dir = &facts.project.path;
        let is_built = |part: &str| is_noise(part) && !part.starts_with('.');
        let mut paths = facts.all_files()?;
        paths.retain(|path| !path.iter().any(|part| is_built(&part.to_string_lossy())));
        let (made_for_secrets, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| is_env(path));
        let spots = parallel::map(&paths, |path| Ok(spots(&dir.join(path), keys)))?;
        self.searched.files = paths.len();
        for (path, spots) in paths.iter().zip(spots) {
            self.add_spots(&path.to_string_lossy(), spots);
        }
        for path in made_for_secrets {
            self.open.extend(open(facts, &path.to_string_lossy())?);
        }
        self.open.sort_by_key(|open| open.why);
        Ok(())
    }

    /// The settings of agents, also when git ignores them.
    fn settings(&mut self, dir: &Path) {
        for path in SETTINGS {
            let file = dir.join(path);
            // A link may lead out of the project.
            if fs::symlink_metadata(&file).is_ok_and(|file| file.is_file()) {
                self.add_spots(path, spots(&file, keys_and_passwords));
            }
        }
    }

    fn commits(&mut self, dir: &Path) -> Result<()> {
        let mut found = Vec::new();
        self.searched.commits = git::each_addition(dir, &["--all"], |commit, path, text| {
            found.extend(keys(text.as_bytes()).into_iter().map(|key| (key, commit.clone(), path.to_owned())));
        })?;
        // The oldest one counts, and comes last.
        for (key, commit, path) in found.into_iter().rev() {
            let is_pushed = git::is_pushed(dir, &commit.hash)?;
            self.add(key, Place::Commit { commit, path, is_pushed });
        }
        Ok(())
    }

    fn sessions(&mut self, home: &Path, sessions: &[Session]) -> Result<()> {
        let is_stored = |session: &&Session| matches!(session.tool, Tool::Opencode | Tool::Hermes);
        let (stored, written): (Vec<&Session>, Vec<&Session>) = sessions.iter().partition(is_stored);
        let transcripts = written.iter().flat_map(|session| {
            let of = session.sources.iter().filter(|source| source.exists());
            of.flat_map(|source| [source.clone()].into_iter().chain(helpers(&source.with_extension(""), 2)))
                .map(move |transcript| (*session, transcript))
        });
        let transcripts: Vec<(&Session, PathBuf)> = transcripts.collect();
        let is_there = |session: &&&Session| session.sources.iter().any(|source| source.exists());
        self.searched.sessions = written.iter().filter(is_there).count();
        let found = parallel::map(&transcripts, |(_, transcript)| in_transcript(transcript))?;
        for ((session, _), found) in transcripts.iter().zip(found) {
            found.into_iter().for_each(|(key, time)| self.add(key, in_session(session, time)));
        }
        for session in stored {
            self.stored_session(home, session);
        }
        Ok(())
    }

    /// One that its agent keeps in a database. Its layout may change with any update, which must not hide the rest.
    fn stored_session(&mut self, home: &Path, session: &Session) {
        let Some(source) = session.sources.first().filter(|_| session.id.is_some()) else { return };
        let id = source.file_name().unwrap_or_default().to_string_lossy();
        let said =
            Database::open(session.tool, home).and_then(|open| open.context("it is gone")?.everything(&id));
        match said {
            Ok(said) => {
                self.searched.sessions += 1;
                let found: Vec<Found> = said.iter().flat_map(|text| keys(text.as_bytes())).collect();
                found.into_iter().for_each(|key| self.add(key, in_session(session, Some(session.ended))));
            }
            Err(_) => self.searched.unread += 1,
        }
    }
}

fn in_session(session: &Session, time: Option<Timestamp>) -> Place {
    Place::Session {
        tool: session.tool,
        title: session.base_title().map(str::to_owned),
        source: session.sources.first().cloned().unwrap_or_default(),
        time: time.or(Some(session.ended)),
    }
}

/// What a file has, by line. Nothing for one that is too large, isn't text or is gone by now.
fn spots(file: &Path, look: fn(&[u8]) -> Vec<Found>) -> Vec<Spot> {
    if fs::metadata(file).map_or(true, |file| file.len() > LARGE) {
        return Vec::new();
    }
    let text = fs::read(file).unwrap_or_default();
    if text.contains(&0) { Vec::new() } else { in_text(&text, look) }
}

fn in_text(text: &[u8], look: fn(&[u8]) -> Vec<Found>) -> Vec<Spot> {
    let found = look(text).into_iter().map(|found| {
        let before = text[..found.at.start].iter().filter(|c| **c == b'\n').count();
        let is_harmless = is_harmless(text, &found);
        (found, before + 1, is_harmless)
    });
    found.collect()
}

/// Whether a comment beside it or on the line above says so.
fn is_harmless(text: &[u8], found: &Found) -> bool {
    let line_starts = text[..found.at.start].iter().enumerate().rev().filter(|(_, c)| **c == b'\n');
    let start = line_starts.map(|(at, _)| at + 1).nth(1).unwrap_or(0);
    let rest = &text[found.at.end..];
    let end = rest.iter().position(|c| *c == b'\n').unwrap_or(rest.len());
    let words = |part: &[u8]| {
        let words = String::from_utf8_lossy(part).to_lowercase();
        words.contains(HARMLESS) || words.contains(HARMLESS_ELSEWHERE)
    };
    words(&text[start..found.at.start]) || words(&rest[..end])
}

/// Each secret in a transcript, with the time of its line.
fn in_transcript(file: &Path) -> Result<Vec<(Found, Option<Timestamp>)>> {
    #[derive(Deserialize)]
    struct Line {
        timestamp: Option<Timestamp>,
    }
    // An agent may have deleted it just now.
    let text = fs::read(file).unwrap_or_default();
    let found = keys(&text).into_iter().map(|found| {
        let start = text[..found.at.start].iter().rposition(|c| *c == b'\n').map_or(0, |at| at + 1);
        let end =
            text[found.at.end..].iter().position(|c| *c == b'\n').map_or(text.len(), |at| found.at.end + at);
        let line = serde_json::from_slice::<Line>(&text[start..end]).ok();
        (found, line.and_then(|line| line.timestamp))
    });
    Ok(found.collect())
}

/// Whether a file is made for secrets. Not one that only shows which there are.
fn is_env(path: &Path) -> bool {
    const SHOWS: [&str; 6] = ["example", "sample", "template", "dist", "defaults", "schema"];
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let is_env = name == ".env" || name.starts_with(".env.") || name.ends_with(".env");
    is_env && !SHOWS.iter().any(|word| name.contains(word))
}

fn open(facts: &Facts, path: &str) -> Result<Option<Open>> {
    let dir = &facts.project.path;
    let text = fs::read(dir.join(path)).unwrap_or_default();
    let values = String::from_utf8_lossy(&text).lines().filter(|line| has_value(line)).count();
    if values == 0 {
        return Ok(None);
    }
    let why = match &facts.git {
        None => Why::NoGit,
        Some(_) if git::is_tracked(dir, path)? => Why::Committed,
        Some(_) => Why::NotIgnored,
    };
    Ok(Some(Open { path: path.into(), values, why }))
}

/// Whether a line such as `API_KEY=...` has a value that is secret by its name.
fn has_value(line: &str) -> bool {
    const NAMES: [&str; 7] = ["key", "secret", "token", "password", "passwd", "credential", "database_url"];
    let Some((name, value)) = line.split_once('=').filter(|_| !line.trim_start().starts_with('#')) else {
        return false;
    };
    let name = name.to_lowercase();
    let is_public = name.contains("public");
    let value = value.trim().trim_matches(['"', '\'']);
    !is_public && value.len() >= 6 && !value.starts_with('$') && NAMES.iter().any(|word| name.contains(word))
}

#[cfg(test)]
mod tests {
    use super::super::patterns::tests::{ANY, noise};
    use super::*;

    #[test]
    fn a_comment_on_the_line_or_above_calls_a_secret_harmless() {
        let token = format!("ghp_{}", noise(36, ANY));
        for (text, is_harmless) in [
            (format!("a = '{token}'  # Not a secret: made up\n"), true),
            (format!("x\n// not a secret\nlet a = \"{token}\";"), true),
            (format!("a = '{token}' # gitleaks:allow"), true),
            (format!("// not a secret\n\nlet a = \"{token}\";"), false),
            (format!("a = '{token}'\n# not a secret"), false),
            (format!("# an example for a secret: {token}"), false),
        ] {
            let spots = in_text(text.as_bytes(), keys);
            assert_eq!(spots.len(), 1, "{text}");
            assert_eq!(spots[0].2, is_harmless, "{text}");
        }
    }

    #[test]
    fn values_count_by_their_names() {
        for (line, has) in [
            ("API_KEY=abcdef123", true),
            ("export DB_PASSWORD='hunter22'", true),
            ("DATABASE_URL=postgres://a:b@c/d", true),
            ("# API_KEY=abcdef123", false),
            ("API_KEY=", false),
            ("API_KEY=$OTHER_KEY", false),
            ("NEXT_PUBLIC_KEY=abcdef123", false),
            ("LOG_LEVEL=verbose", false),
        ] {
            assert_eq!(has_value(line), has, "{line}");
        }
        let is_env = |path: &str| super::is_env(Path::new(path));
        assert!(is_env(".env") && is_env("api/.env.local") && is_env("prod.env"));
        assert!(!is_env(".env.example") && !is_env(".envrc") && !is_env("env.rs"));
    }
}
