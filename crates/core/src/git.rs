use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{self, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::{env, thread};

use anyhow::{Context, Result, bail, ensure};
use jiff::Timestamp;
use serde::Serialize;

use crate::{programs, text};

pub const MISSING: &str = "git isn't installed. Get it with `xcode-select --install`.";

const UNEXPECTED: &str = "unexpected output of git";

/// How many of the latest commits are read.
pub const COMMITS: usize = 50;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Git {
    /// `None` when HEAD is detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Changed and untracked paths, relative to the project.
    pub changed: Vec<PathBuf>,
    pub stashes: u32,
    pub branches: usize,
    pub has_remote: bool,
    /// The remote's web page, when its address has one.
    pub page: Option<String>,
    /// Commits on local branches that no remote has, as of the last fetch.
    pub unpushed: u32,
    /// Newest commit on any local branch.
    pub last_commit: Option<Timestamp>,
    /// Latest commits on HEAD, without merges.
    pub commits: Vec<Commit>,
    /// Latest commits that are only on other local branches, without merges.
    pub elsewhere: Vec<Commit>,
    /// The refs that have all that is merged: the main branch, here and as of the last fetch. HEAD
    /// when it isn't known which one that is.
    #[serde(skip)]
    pub merged: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Commit {
    pub hash: String,
    pub time: Timestamp,
    /// When it was first made. Amending and rebasing change only `time`.
    pub authored: Timestamp,
    pub subject: String,
    /// The branch it is on, when it isn't merged.
    pub branch: Option<String>,
}

/// What git says about files and branches. While it says the same, [`read`] finds nothing new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    status: String,
    refs: String,
}

/// Looks at the repository rooted at `dir`, or returns `None` when it has none of its own.
pub fn look(dir: &Path) -> Result<Option<Look>> {
    if !dir.join(".git").exists() {
        return Ok(None);
    }
    if !is_installed() {
        bail!(MISSING);
    }
    let status = run(dir, &["status", "--porcelain=v2", "--branch", "--show-stash", "-z"])?;
    let refs = "--format=%(committerdate:unix) %(refname) %(symref)";
    let refs = run(dir, &["for-each-ref", "--sort=-committerdate", refs, "refs/heads", "refs/remotes"])?;
    Ok(Some(Look { status, refs }))
}

/// Git facts of the repository rooted at `dir`.
pub fn read(dir: &Path, look: &Look) -> Result<Git> {
    let mut git = Git::default();
    let unborn = parse_status(&look.status, &mut git);
    let remote = remote(dir)?;
    let remote = remote.as_deref();
    if let Some(remote) = remote {
        git.has_remote = true;
        // A remote may have no address.
        git.page = run(dir, &["remote", "get-url", remote]).ok().and_then(|url| page(url.trim()));
    }
    if unborn {
        return Ok(git);
    }

    let refs: Vec<Ref> = look.refs.lines().filter_map(Ref::parse).collect();
    let heads: Vec<&Ref> = refs.iter().filter(|r| r.name.starts_with(HEADS)).collect();
    git.branches = heads.len();
    git.last_commit = heads.first().map(|head| parse_time(head.time)).transpose()?;
    git.merged = merged(&refs, remote);
    let unpushed = run(dir, &["rev-list", "--count", "--branches", "--not", "--remotes"])?;
    git.unpushed = unpushed.trim().parse().context("unexpected `git rev-list` output")?;
    git.read_commits(dir)?;
    Ok(git)
}

/// The remote that counts when there are several.
fn remote(dir: &Path) -> Result<Option<String>> {
    let remotes = run(dir, &["remote"])?;
    Ok(remotes.lines().find(|r| *r == "origin").or(remotes.lines().next()).map(str::to_owned))
}

/// A branch on this computer.
pub(crate) struct Branch {
    pub name: String,
    /// Its last one.
    pub commit: String,
    /// Whether a folder has it checked out, the project's own or another one.
    pub is_checked_out: bool,
}

pub(crate) fn branches(dir: &Path) -> Result<Vec<Branch>> {
    let form = "--format=%(objectname) %(if)%(worktreepath)%(then)+%(else)-%(end) %(refname:lstrip=2)";
    let parse = |line: &str| {
        let mut parts = line.splitn(3, ' ');
        let (commit, place, name) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Branch { name: name.into(), commit: commit.into(), is_checked_out: place == "+" })
    };
    run(dir, &["for-each-ref", form, HEADS])?.lines().map(|line| parse(line).context(UNEXPECTED)).collect()
}

/// Deletes a branch, also when it has commits that no other one has. Fails when `commit` isn't its last one anymore, or when
/// a folder has it checked out: only there can somebody commit to it meanwhile.
pub(crate) fn delete_branch(dir: &Path, name: &str, commit: &str) -> Result<()> {
    let is_same = hash_of(dir, &format!("{HEADS}{name}"))? == commit;
    ensure!(is_same, "the branch {} has just got other commits", text::clean(name));
    run(dir, &["branch", "-D", "--", name]).map(drop)
}

impl Git {
    /// Whether that is the main branch.
    pub(crate) fn is_main(&self, branch: &str) -> bool {
        self.merged.iter().any(|main| main.strip_prefix(HEADS) == Some(branch))
    }

    /// Reads the latest commits, on HEAD and elsewhere. Expects the branches to be known.
    fn read_commits(&mut self, dir: &Path) -> Result<()> {
        let count = COMMITS.to_string();
        self.commits = commits(dir, &["-n", &count, "HEAD"])?;
        let is_main = self.branch.as_ref().is_some_and(|branch| self.merged[0] == format!("{HEADS}{branch}"));
        if self.branches > 1 || !is_main {
            let elsewhere = commits(dir, &["-n", &count, "--branches", "--not", "HEAD"])?;
            let here = self.commits.len();
            self.commits.extend(elsewhere);
            note_branches(dir, &self.merged, &mut self.commits)?;
            self.elsewhere = self.commits.split_off(here);
            let mut known: HashSet<_> = self.commits.iter().map(Commit::made).collect();
            self.elsewhere.retain(|commit| known.insert(commit.made()));
        }
        Ok(())
    }
}

/// All commits on HEAD and on local branches that were made at `time` or later, without merges.
/// Newest first.
pub fn since(dir: &Path, git: &Git, time: Timestamp) -> Result<Vec<Commit>> {
    // Git leaves out what is as old as that.
    let since = format!("--since=@{}", time.as_second() - 1);
    let mut commits = commits(dir, &[&since, "HEAD", "--branches"])?;
    note_branches(dir, &git.merged, &mut commits)?;
    let mut known = HashSet::new();
    commits.retain(|commit| known.insert(commit.made()));
    commits.retain(|commit| commit.authored.as_second() >= time.as_second());
    commits.sort_by_key(|commit| Reverse(commit.authored));
    Ok(commits)
}

impl Commit {
    /// Reads what `git log` prints as `%h%x1f%ct%x1f%at%x1f%s`.
    fn parse(line: &str) -> Result<Commit> {
        let parts: Vec<&str> = line.splitn(4, '\u{1f}').collect();
        let [hash, time, authored, subject] = parts[..] else {
            bail!("unexpected `git log` output");
        };
        Ok(Commit {
            hash: hash.into(),
            time: parse_time(time)?,
            authored: parse_time(authored)?,
            subject: text::clean(subject),
            branch: None,
        })
    }

    /// What stays the same when it is rebased, which leaves the old one on its branch.
    fn made(&self) -> (Timestamp, String) {
        (self.authored, self.subject.clone())
    }
}

/// A branch, as `git for-each-ref` lists it.
struct Ref<'a> {
    time: &'a str,
    name: &'a str,
    /// The one it stands for.
    target: &'a str,
}

const HEADS: &str = "refs/heads/";

impl Ref<'_> {
    fn parse(line: &str) -> Option<Ref<'_>> {
        let mut parts = line.split(' ');
        Some(Ref { time: parts.next()?, name: parts.next()?, target: parts.next()? })
    }
}

/// See [`Git::merged`].
fn merged(refs: &[Ref], remote: Option<&str>) -> Vec<String> {
    let remote = format!("refs/remotes/{}/", remote.unwrap_or_default());
    let find = |name: String| refs.iter().find(|r| r.name == name);
    // Either the remote says it, or it has one of the usual names.
    let told = find(format!("{remote}HEAD")).and_then(|head| head.target.strip_prefix(&remote));
    let main = told.or(["main", "master"].into_iter().find(|name| find(format!("{HEADS}{name}")).is_some()));
    let main = main.into_iter().flat_map(|main| [HEADS, &remote].map(|place| format!("{place}{main}")));
    let main: Vec<String> = main.filter(|name| find(name.clone()).is_some()).collect();
    if main.is_empty() { vec!["HEAD".into()] } else { main }
}

/// The commits that `which` leads to, without merges.
fn commits(dir: &Path, which: &[&str]) -> Result<Vec<Commit>> {
    let log = ["log", "--no-merges", "--format=%h%x1f%ct%x1f%at%x1f%s"];
    run(dir, &[&log[..], which].concat())?.lines().map(Commit::parse).collect()
}

/// A file that a commit changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    pub path: String,
    /// Its path before, when the commit moved it.
    pub from: Option<String>,
    /// Lines added and removed. None for a file that isn't text.
    pub added: u32,
    pub removed: u32,
    /// `None` when the file was there before and after.
    pub fate: Option<Fate>,
}

/// What a commit did to a file as a whole, with git's name for its content at that time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    Made(String),
    Deleted(String),
}

/// Files that have another path in the commit `to` than in `from`: the new one by the old one.
pub fn moved(dir: &Path, from: &str, to: &str) -> Result<HashMap<String, String>> {
    let what = ["diff", "--raw", "--no-abbrev", "--numstat", "-z"];
    let how = ["--find-renames", "--no-ext-diff", "--no-textconv", from, to];
    let files = touched(run(dir, &[what, how].concat())?.split('\0'))?;
    Ok(files.into_iter().filter_map(|file| Some((file.from?, file.path))).collect())
}

/// What each commit on HEAD changed that was made at `time` or later, without merges. Newest first.
pub fn changes(dir: &Path, time: Timestamp) -> Result<Vec<(Commit, Vec<Touched>)>> {
    let since = format!("--since=@{}", time.as_second() - 1);
    let what = ["log", "--no-merges", "--raw", "--no-abbrev", "--numstat", "-z"];
    let how = ["--find-renames", "--no-ext-diff", "--no-textconv", "--format=%x1e%h%x1f%ct%x1f%at%x1f%s"];
    let log = run(dir, &[&what[..], &how, &[&since, "HEAD"]].concat())?;
    let change = |part: &str| {
        let mut parts = part.split('\0');
        let commit = Commit::parse(parts.next().unwrap_or_default())?;
        Ok((commit, touched(parts)?))
    };
    log.split('\u{1e}').skip(1).map(change).collect()
}

/// Reads what `--raw --numstat -z` print about a commit: first what happened to each file, then its lines.
fn touched<'a>(mut parts: impl Iterator<Item = &'a str>) -> Result<Vec<Touched>> {
    let mut fates: HashMap<&str, Fate> = HashMap::new();
    let mut files = Vec::new();
    while let Some(part) = parts.next() {
        let part = part.trim_start_matches('\n');
        let mut path = || parts.next().context("unexpected `git log` output");
        if let Some(raw) = part.strip_prefix(':') {
            let path = path()?;
            // Two modes, the content before and after, and a letter.
            match raw.split(' ').collect::<Vec<_>>()[..] {
                [_, _, _, content, "A"] => _ = fates.insert(path, Fate::Made(content.into())),
                [_, _, content, _, "D"] => _ = fates.insert(path, Fate::Deleted(content.into())),
                // Both paths of a file that was moved are parts of their own, also below.
                [.., letter] if letter.starts_with('R') => _ = parts.next(),
                _ => {}
            }
            continue;
        }
        let mut numbers = part.splitn(3, '\t');
        let (Some(added), Some(removed), Some(name)) = (numbers.next(), numbers.next(), numbers.next())
        else {
            continue;
        };
        let (from, path) = if name.is_empty() { (Some(path()?.to_owned()), path()?) } else { (None, name) };
        // A dash stands for what isn't text.
        let lines = |number: &str| number.parse().unwrap_or(0);
        let (added, removed) = (lines(added), lines(removed));
        files.push(Touched { path: path.into(), from, added, removed, fate: fates.remove(path) });
    }
    Ok(files)
}

/// What isn't committed, and the commits on HEAD made at `time` or later, as [`code_metrics::changes`] reads them.
pub fn patches(dir: &Path, time: Timestamp) -> Result<(String, String)> {
    Ok((patch(dir, &["HEAD"])?, past(dir, time, "HEAD")?))
}

/// What differs between two commits, in the same form. With only one, what is on disk is the other.
pub fn patch(dir: &Path, between: &[&str]) -> Result<String> {
    code_patch(dir, code_metrics::UNCOMMITTED, between)
}

/// The commits up to this one that were made at `time` or later, in the same form.
pub fn past(dir: &Path, time: Timestamp, commit: &str) -> Result<String> {
    let since = format!("--since=@{}", time.as_second() - 1);
    code_patch(dir, code_metrics::COMMITTED, &[&since, commit])
}

fn code_patch(dir: &Path, what: &[&str], from: &[&str]) -> Result<String> {
    let files: Vec<String> = code_metrics::patterns().collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    run(dir, &[what, code_metrics::PATCH, from, &["--"], &files].concat())
}

/// A state of the project that HEAD went through.
#[derive(Debug, Clone)]
pub struct Version {
    /// Of its commit.
    pub hash: String,
    pub time: Timestamp,
    /// What the commit changed. For a merge, that is all it brought.
    pub paths: Vec<String>,
}

/// Those made at `time` or later, newest first. What was only on a branch isn't one.
pub fn versions(dir: &Path, time: Timestamp) -> Result<Vec<Version>> {
    let since = format!("--since=@{}", time.as_second() - 1);
    let what = ["log", "--first-parent", "-m", "--name-only", "-z", "--format=%x1e%H%x1f%at"];
    let log = run(dir, &[&what[..], &["--no-ext-diff", &since, "HEAD"]].concat())?;
    let version = |part: &str| {
        let mut parts = part.split('\0').map(|part| part.trim_start_matches('\n'));
        let (hash, time) = parts.next().and_then(|head| head.split_once('\u{1f}')).context(UNEXPECTED)?;
        let paths = parts.filter(|path| !path.is_empty()).map(str::to_owned).collect();
        Ok(Version { hash: hash.into(), time: parse_time(time)?, paths })
    };
    log.split('\u{1e}').skip(1).map(version).collect()
}

/// A file in a commit, or in the next one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Blob {
    /// Git's name for its content.
    pub hash: String,
    /// In bytes.
    pub size: u64,
    pub path: String,
}

/// All files of a commit. Links aren't any.
pub fn tree(dir: &Path, commit: &str) -> Result<Vec<Blob>> {
    Ok(blobs(&run(dir, &["ls-tree", "-r", "-l", "-z", commit])?))
}

/// All files as the next commit will have them, whatever is on disk.
pub fn staged(dir: &Path) -> Result<Vec<Blob>> {
    // As `ls-tree` prints them.
    let format = "--format=%(objectmode) %(objecttype) %(objectname) %(objectsize)\t%(path)";
    let mut git = command(dir, &["ls-files", "-z", format]);
    // `git commit -a` and `git commit FILE` don't use the usual list. For a hook, git says which one. Its path begins
    // where the hook runs.
    if let Some(index) = env::var_os("GIT_INDEX_FILE") {
        git.env("GIT_INDEX_FILE", path::absolute(index)?);
    }
    Ok(blobs(&output(git, "ls-files")?))
}

/// The commits that the next one follows: the last one, and while merging, that of the other branch.
pub fn parents(dir: &Path) -> Vec<&'static str> {
    let exists = |name: &&str| run(dir, &["rev-parse", "--quiet", "--verify", name]).is_ok();
    ["HEAD", "MERGE_HEAD"].into_iter().filter(exists).collect()
}

fn blobs(list: &str) -> Vec<Blob> {
    let blob = |line: &str| {
        let (about, path) = line.split_once('\t')?;
        let mut about = about.split_ascii_whitespace();
        let is_file = about.next()?.starts_with("100");
        let (hash, size) = (about.nth(1)?, about.next()?);
        is_file.then_some(Blob { hash: hash.into(), size: size.parse().ok()?, path: path.into() })
    };
    list.split('\0').filter_map(blob).collect()
}

/// The contents with these names, in the same order. `None` for what isn't text.
pub fn contents(dir: &Path, hashes: &[&str]) -> Result<Vec<Option<String>>> {
    let mut git = command(dir, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("can't run git")?;
    let list: String = hashes.iter().map(|hash| format!("{hash}\n")).collect();
    let mut ask = git.stdin.take();
    let out = thread::scope(|scope| {
        // Git answers while it still reads. In one thread, both would wait for each other.
        // Fails only when git ended early, and then there is too little in the answer.
        scope.spawn(move || ask.as_mut().map(|ask| ask.write_all(list.as_bytes())));
        git.wait_with_output()
    })?;
    let mut rest = &out.stdout[..];
    let mut next = |_| {
        // Its name, "blob" and its size.
        let end = rest.iter().position(|byte| *byte == b'\n').context(UNEXPECTED)?;
        let head = str::from_utf8(&rest[..end])?;
        let size: usize = head.rsplit(' ').next().and_then(|size| size.parse().ok()).context(UNEXPECTED)?;
        let content = rest.get(end + 1..end + 1 + size).context(UNEXPECTED)?;
        rest = rest.get(end + size + 2..).context(UNEXPECTED)?;
        Ok(String::from_utf8(content.to_vec()).ok())
    };
    hashes.iter().map(&mut next).collect()
}

/// Notes the branch of those that aren't merged.
fn note_branches(dir: &Path, merged: &[String], commits: &mut [Commit]) -> Result<()> {
    let ask = ["log", "--no-merges", "--format=%h %S", "--branches", "--not"];
    let merged: Vec<&str> = merged.iter().map(String::as_str).collect();
    let unmerged = run(dir, &[&ask[..], &merged].concat())?;
    let branches: HashMap<&str, &str> = unmerged.lines().filter_map(|line| line.split_once(' ')).collect();
    let is_merged = |commit: &&Commit| !branches.contains_key(&*commit.hash);
    let merged: HashSet<_> = commits.iter().filter(is_merged).map(Commit::made).collect();
    for commit in commits.iter_mut().filter(|commit| !merged.contains(&commit.made())) {
        commit.branch = branches.get(&*commit.hash).map(|branch| text::clean(branch));
    }
    Ok(())
}

/// The lines that something added to a file and took out of it.
#[derive(Debug, Clone, Default)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// What each of `commits` did to `file`, a path in the project.
pub fn diffs(dir: &Path, commits: &[Commit], file: &str) -> Result<Vec<Diff>> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    let mut ask = vec!["show", "--format=", "--unified=0", "--no-color", "--no-ext-diff", "--no-textconv"];
    ask.extend(commits.iter().map(|commit| commit.hash.as_str()));
    let file = format!(":(literal){file}");
    ask.extend(["--", &file]);
    let mut diffs: Vec<Diff> = Vec::new();
    // What a line begins with means something else above the first part of a file.
    let mut in_part = false;
    for line in run(dir, &ask)?.lines() {
        if line.starts_with("diff --git ") {
            in_part = false;
            diffs.push(Diff::default());
        } else if line.starts_with("@@ ") {
            in_part = true;
        } else if let Some(diff) = diffs.last_mut().filter(|_| in_part) {
            diff.note(line);
        }
    }
    Ok(diffs)
}

impl Diff {
    /// Takes in a line that begins with its sign.
    pub fn note(&mut self, line: &str) {
        if let Some(line) = line.strip_prefix('+') {
            self.added.push(line.into());
        } else if let Some(line) = line.strip_prefix('-') {
            self.removed.push(line.into());
        }
    }
}

/// Calls `take` with each commit of these revisions, the newest first, and what it added: its message with an empty path,
/// then the new lines of each file, which can come in several pieces. Returns how many commits there are.
pub fn each_addition(
    dir: &Path,
    revisions: &[&str],
    mut take: impl FnMut(&Commit, &str, &str),
) -> Result<usize> {
    let what = ["log", "--patch", "--unified=0", "--no-renames", "--no-diff-merges", "--no-color"];
    let how = ["--no-ext-diff", "--no-textconv", "--src-prefix=a/", "--dst-prefix=b/"];
    let form = ["--format=%x1e%h%x1f%ct%x1f%at%x1f%s%x00%b%x00"];
    let log = run(dir, &[&what[..], &how, &form, revisions].concat())?;
    let mut count = 0;
    for part in log.trim_start_matches('\u{1e}').split("\n\u{1e}").filter(|part| !part.is_empty()) {
        let mut parts = part.splitn(3, '\0');
        let commit = Commit::parse(parts.next().unwrap_or_default())?;
        take(&commit, "", &format!("{}\n{}", commit.subject, parts.next().unwrap_or_default()));
        for (path, text) in additions(parts.next().unwrap_or_default()) {
            take(&commit, path, &text);
        }
        count += 1;
    }
    Ok(count)
}

/// The new lines in a patch, those that follow each other in one piece, with the path of their file.
fn additions(patch: &str) -> Vec<(&str, String)> {
    let (mut all, mut path, mut is_head): (Vec<(&str, String)>, _, _) = (Vec::new(), "", true);
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            is_head = true;
        } else if line.starts_with("@@ ") {
            is_head = false;
            all.push((path, String::new()));
        } else if let Some(name) = line.strip_prefix("+++ ").filter(|_| is_head) {
            // Quoted when it has unusual characters, and with a tab behind it when it has spaces.
            path = name.trim_end_matches('\t').trim_matches('"').trim_start_matches("b/");
        } else if let Some((added, (_, text))) =
            line.strip_prefix('+').filter(|_| !is_head).zip(all.last_mut())
        {
            text.push_str(added);
            text.push('\n');
        }
    }
    all
}

/// What a branch has that the remote doesn't, as of the last fetch.
#[derive(Debug)]
pub struct Outgoing {
    pub hash: String,
    pub commits: usize,
    /// How many of them are on the main branch here, too.
    pub of_main: usize,
    remote: String,
    /// All that the remote has.
    known: String,
}

impl Outgoing {
    /// Those commits, for git.
    pub fn range(&self) -> [&str; 3] {
        [&self.hash, "--not", &self.known]
    }
}

pub fn outgoing(dir: &Path, branch: &str, main: &str) -> Result<Outgoing> {
    let remote = remote(dir)?.context("there is no remote")?;
    let known = format!("--remotes={remote}");
    let hash = run(dir, &["rev-parse", "--verify", &format!("{HEADS}{branch}")])?.trim().to_owned();
    let count = |from: &str| -> Result<usize> {
        let count = run(dir, &["rev-list", "--count", from, "--not", &known])?;
        count.trim().parse().context("unexpected `git rev-list` output")
    };
    let commits = count(&hash)?;
    // Fails when there is no main branch here, or it shares nothing with this one.
    let shared = run(dir, &["merge-base", &hash, &format!("{HEADS}{main}")]).ok();
    let of_main = shared.map_or(Ok(0), |shared| count(shared.trim()))?;
    Ok(Outgoing { hash, commits, of_main, remote, known })
}

/// Pushes what is new on a branch to the repository at `address`, where the header `login` lets it in. The branch only
/// moves forward there, and no tags go along. What the user has set for git doesn't count, or it could go there in their
/// name.
pub fn push(dir: &Path, address: &str, login: &str, branch: &str, new: &Outgoing) -> Result<()> {
    let to = format!("{}:{HEADS}{branch}", new.hash);
    let mut git =
        command(dir, &["push", "--quiet", "--no-follow-tags", "--recurse-submodules=no", address, &to]);
    let_in(&mut git, address, login);
    output(git, "push")?;
    // As git itself notes it for a remote with a name.
    run(dir, &["update-ref", &format!("refs/remotes/{}/{branch}", new.remote), &new.hash])?;
    Ok(())
}

/// Gets something from the repository at `address`, where the header `login` lets git in. `what` says where it goes here.
pub fn fetch(dir: &Path, address: &str, login: &str, what: &[&str]) -> Result<()> {
    let how = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--recurse-submodules=no", address];
    let mut git = command(dir, &[&how, what].concat());
    let_in(&mut git, address, login);
    output(git, "fetch").map(drop)
}

/// Has git use only this header to get in at `address`, and nothing that the user has set.
fn let_in(git: &mut Command, address: &str, login: &str) {
    git.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_TERMINAL_PROMPT", "0");
    // Not as an argument, which every program on the computer can read.
    let header = format!("http.{address}.extraHeader");
    git.env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "credential.helper")
        .env("GIT_CONFIG_VALUE_0", "")
        .env("GIT_CONFIG_KEY_1", header)
        .env("GIT_CONFIG_VALUE_1", login);
}

/// The hash of the commit that `name` stands for.
pub fn hash_of(dir: &Path, name: &str) -> Result<String> {
    Ok(run(dir, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])?.trim().to_owned())
}

/// Whether a commit is here, by its hash.
pub fn has(dir: &Path, hash: &str) -> bool {
    run(dir, &["cat-file", "-e", &format!("{hash}^{{commit}}")]).is_ok()
}

/// The last commit that both have in common.
pub fn shared(dir: &Path, one: &str, other: &str) -> Result<String> {
    Ok(run(dir, &["merge-base", one, other])?.trim().to_owned())
}

/// What changed from one commit to the other, as GitHub shows it.
pub fn changes_between(dir: &Path, from: &str, to: &str) -> Result<String> {
    let form = ["diff", "--unified=3", "--inter-hunk-context=0", "--find-renames", "--submodule=short"];
    let how = ["--diff-algorithm=default", "--indent-heuristic"];
    run(dir, &[&form[..], &how, &PLAIN, &[from, to]].concat())
}

/// Files that git knows and that aren't as in the last commit, staged or not. New ones aren't among them.
pub fn uncommitted(dir: &Path) -> Result<Vec<String>> {
    // Not `diff`: as [`command`] sets it up, that also names files that were only written again as they were.
    let files = run(dir, &["status", "--porcelain", "-z", "--untracked-files=no", "--no-renames"])?;
    // Two letters and a space come before each name.
    Ok(files.split_terminator('\0').filter_map(|file| file.get(3..)).map(str::to_owned).collect())
}

/// Whether a remote has a commit, as of the last fetch.
pub fn is_pushed(dir: &Path, hash: &str) -> Result<bool> {
    let ask = ["for-each-ref", "--count=1", "--format=%(refname)", "--contains", hash, "refs/remotes"];
    Ok(!run(dir, &ask)?.trim().is_empty())
}

/// Whether one of the commits is by the user, or there are none. Also when git doesn't know who that is.
pub fn has_own_commits(dir: &Path) -> Result<bool> {
    let email = run(dir, &["config", "user.email"]).unwrap_or_default();
    let by = |who: &[&str]| run(dir, &[&["log", "--all", "-n", "1", "--format=%h"], who].concat());
    let email = email.trim();
    if email.is_empty() || by(&[])?.is_empty() {
        return Ok(true);
    }
    Ok(!by(&["--fixed-strings", "--regexp-ignore-case", &format!("--author=<{email}>")])?.is_empty())
}

/// Whether git has a file at `path`, committed or staged.
pub fn is_tracked(dir: &Path, path: &str) -> Result<bool> {
    Ok(!run(dir, &["ls-files", "-z", "--", &format!(":(literal){path}")])?.is_empty())
}

/// When each of `files` was last committed, for those that were since `time`.
pub fn committed_since(
    dir: &Path,
    time: Timestamp,
    files: impl Iterator<Item = PathBuf>,
) -> Result<HashMap<PathBuf, Timestamp>> {
    let since = format!("--since=@{}", time.as_second() - 1);
    let files: Vec<String> = files.map(|file| format!(":(literal){}", file.display())).collect();
    let mut ask = vec!["log", &since, "-z", "--format=%x1e%ct", "--name-only", "--"];
    ask.extend(files.iter().map(String::as_str));
    let mut committed = HashMap::new();
    for commit in run(dir, &ask)?.split('\u{1e}').skip(1) {
        let mut parts = commit.split('\0').map(|part| part.trim_start_matches('\n'));
        let time = parse_time(parts.next().unwrap_or_default())?;
        for file in parts.filter(|part| !part.is_empty()) {
            // The newest comes first.
            committed.entry(file.into()).or_insert(time);
        }
    }
    Ok(committed)
}

/// When `path` was last committed, and how many commits came after that. `None` when it never was.
pub fn last_change(dir: &Path, path: &str) -> Result<Option<(Timestamp, u32)>> {
    let log = run(dir, &["log", "-n", "1", "--format=%H %ct", "--", &format!(":(literal){path}")])?;
    let Some((hash, time)) = log.trim().split_once(' ') else { return Ok(None) };
    let after = run(dir, &["rev-list", "--count", "--no-merges", &format!("{hash}..HEAD")])?;
    let after = after.trim().parse().context("unexpected `git rev-list` output")?;
    Ok(Some((parse_time(time)?, after)))
}

/// The web page of a repository, without any login its address contains.
fn page(url: &str) -> Option<String> {
    let (host, path) = match url.split_once("://") {
        Some(("https" | "http" | "ssh" | "git", rest)) => rest.split_once('/')?,
        Some(_) => return None,
        // `git@host:path`. Anything with a slash before the colon is a local path.
        None => url.split_once(':').filter(|(host, _)| !host.contains('/'))?,
    };
    let host = host.rsplit('@').next()?;
    // The port is git's, except on the web.
    let host = if url.starts_with("http") { host } else { host.split(':').next()? };
    let path = path.trim_matches('/').trim_end_matches(".git");
    let plain = |c: char| c.is_ascii_alphanumeric() || "-._~/:%+".contains(c);
    let valid = host.contains('.') && !path.is_empty() && host.chars().chain(path.chars()).all(plain);
    let scheme = if url.starts_with("http://") { "http" } else { "https" };
    valid.then(|| format!("{scheme}://{host}/{path}"))
}

/// Fills in branch, stash and file facts. Returns whether the repository has no commits yet.
fn parse_status(status: &str, git: &mut Git) -> bool {
    let mut unborn = false;
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (kind, rest) = entry.split_once(' ').unwrap_or((entry, ""));
        // Fields before the path: https://git-scm.com/docs/git-status#_changed_tracked_entries
        let path = match kind {
            "1" => rest.splitn(8, ' ').nth(7),
            "2" => {
                entries.next(); // the path it was renamed from
                rest.splitn(9, ' ').nth(8)
            }
            "u" => rest.splitn(10, ' ').nth(9),
            "?" => Some(rest),
            "#" => {
                unborn |= parse_header(rest, git);
                None
            }
            _ => None,
        };
        git.changed.extend(path.map(PathBuf::from));
    }
    unborn
}

/// Fills in what a line about the branch or the stashes says. Returns whether that is that there are no
/// commits yet.
fn parse_header(header: &str, git: &mut Git) -> bool {
    match header.split_once(' ') {
        Some(("branch.oid", id)) => return id == "(initial)",
        Some(("branch.head", head)) if head != "(detached)" => git.branch = Some(head.into()),
        Some(("branch.upstream", upstream)) => git.upstream = Some(upstream.into()),
        Some(("branch.ab", counts)) => {
            let mut counts = counts.split(' ').map(|n| n[1..].parse().unwrap_or(0));
            git.ahead = counts.next().unwrap_or(0);
            git.behind = counts.next().unwrap_or(0);
        }
        Some(("stash", count)) => git.stashes = count.parse().unwrap_or(0),
        _ => {}
    }
    false
}

/// The files in `dir` that are committed or could be, relative to it.
pub fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let ask = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
    let list = run(dir, &ask)?;
    Ok(list.split('\0').filter(|path| !path.is_empty()).map(PathBuf::from).collect())
}

pub fn is_installed() -> bool {
    static KNOWN: Mutex<bool> = Mutex::new(false);
    let Ok(mut known) = KNOWN.lock() else { return true };
    if !*known {
        *known = programs::find("git").is_some_and(|git| is_real(&git));
    }
    *known
}

/// A Mac without Apple's developer tools has a `git` too, but that one only opens a window that offers
/// to install them, at every call.
fn is_real(git: &Path) -> bool {
    let has_tools = || Command::new("xcode-select").arg("-p").output().is_ok_and(|out| out.status.success());
    !cfg!(target_os = "macos") || git != Path::new("/usr/bin/git") || has_tools()
}

/// Every git on this computer with its version, such as `2.54.0`. Which one a program runs is up to its search path.
pub(crate) fn installed() -> Vec<(PathBuf, String)> {
    let all = programs::find_all("git").into_iter().filter(|git| is_real(git));
    let version = |git: PathBuf| {
        let about = programs::run(Command::new(&git).arg("version")).ok()?;
        Some((git, about.split_whitespace().nth(2)?.to_owned()))
    };
    all.filter_map(version).collect()
}

fn parse_time(seconds: &str) -> Result<Timestamp> {
    Ok(Timestamp::from_second(seconds.trim().parse()?)?)
}

/// A commit and what it changed.
#[derive(Debug)]
pub struct Shown {
    pub author: String,
    pub message: String,
    /// As `git diff` prints it, with all lines of each file. Only with a few around each change when
    /// that is a lot.
    pub patch: String,
}

/// Reads a commit by its hash.
pub fn show(dir: &Path, hash: &str) -> Result<Shown> {
    show_within(dir, hash, 8 << 20, 32 << 20)
}

/// `whole` and `most` are the bytes up to which a patch is read with all lines, and at all.
fn show_within(dir: &Path, hash: &str, whole: usize, most: usize) -> Result<Shown> {
    let about = run(dir, &["show", "--no-patch", "--format=%an%x1f%B", hash])?;
    let (author, message) = about.split_once('\u{1f}').context("unexpected `git show` output")?;
    let patch = |context: &str, most: usize| {
        let form = ["show", "--format=", "--patch", "--find-renames", "--submodule=short", context];
        run_up_to(dir, &[&form[..], &PLAIN, &[hash]].concat(), most)
    };
    let patch = match patch("--unified=1000000", whole)? {
        Some(patch) => patch,
        None => patch("--unified=3", most)?.context("it is too large")?,
    };
    Ok(Shown { author: text::clean(author), message: text::clean(message).trim().to_owned(), patch })
}

/// For a patch, whatever the user has set for their own eyes.
const PLAIN: [&str; 5] =
    ["--no-color", "--no-ext-diff", "--no-textconv", "--src-prefix=a/", "--dst-prefix=b/"];

/// Like [`run`], or `None` when git prints more than `most` bytes.
fn run_up_to(dir: &Path, args: &[&str], most: usize) -> Result<Option<String>> {
    let mut git =
        command(dir, args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("can't run git")?;
    let mut out = Vec::new();
    let read = git.stdout.take().map(|pipe| pipe.take(most as u64 + 1).read_to_end(&mut out));
    if out.len() > most {
        // It may have ended by itself, because nobody reads it anymore.
        let _ = git.kill();
        git.wait()?;
        return Ok(None);
    }
    read.transpose()?;
    ensure!(git.wait()?.success(), "git {} failed", args[0]);
    Ok(Some(String::from_utf8_lossy(&out).into_owned()))
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut git = Command::new("git");
    // Keep `status` and `diff` from refreshing the index, and the repository's config from starting a
    // file-watching program.
    git.env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.fsmonitor=false", "-c", "diff.autoRefreshIndex=false"])
        // What the user may have set for their own eyes.
        .args(["-c", "core.quotepath=false", "-c", "log.showSignature=false", "-c", "log.showRoot=true"])
        .args(["-c", "diff.suppressBlankEmpty=false"])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    git
}

pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String> {
    output(command(dir, args), args[0])
}

/// What `git` prints. `name` is that of its subcommand.
fn output(mut git: Command, name: &str) -> Result<String> {
    let out = git.output().context("can't run git")?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr);
        bail!("git {name} failed: {}", text::clean(error.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_commit_is_shown_with_less_around_its_changes_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=Zoë", "-c", "user.email=z@example.com", "-c", "commit.gpgsign=false"];
            run(dir, &[&who[..], args].concat()).unwrap();
        };
        git(&["init", "-q"]);
        // Settings that change what git prints.
        for (name, value) in
            [("diff.noprefix", "true"), ("color.ui", "always"), ("log.showSignature", "true")]
        {
            git(&["config", name, value]);
        }
        let lines: Vec<String> = (0..500).map(|i| format!("line {i}\n")).collect();
        std::fs::write(dir.join("ä.txt"), lines.concat()).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "First"]);
        std::fs::write(dir.join("ä.txt"), lines.concat().replace("line 250\n", "changed\n")).unwrap();
        git(&["commit", "-qam", "Second\n\nWith a body."]);

        let shown = show(dir, "HEAD").unwrap();
        assert_eq!((&*shown.author, &*shown.message), ("Zoë", "Second\n\nWith a body."));
        assert!(shown.patch.starts_with("diff --git a/ä.txt b/ä.txt\n"), "{}", shown.patch);
        assert!(shown.patch.contains("\n line 0\n") && shown.patch.contains("\n-line 250\n+changed\n"));
        let patch = show_within(dir, "HEAD", 1000, 1000).unwrap().patch;
        assert!(!patch.contains("\n line 0\n") && patch.contains("\n-line 250\n+changed\n"));
        assert!(show_within(dir, "HEAD", 10, 10).unwrap_err().to_string().contains("too large"));
        assert!(
            show(dir, "HEAD~1").unwrap().patch.contains("\n+line 0\n"),
            "the first commit has a patch, too"
        );
        assert!(show(dir, "nothing").is_err());
    }

    #[test]
    fn a_remote_leads_to_its_page_without_its_login() {
        let app = Some("https://github.com/someone/app".to_owned());
        for url in [
            "git@github.com:someone/app.git",
            "ssh://git@github.com:22/someone/app.git",
            "https://me:token@github.com/someone/app.git/",
            "https://github.com/someone/app",
        ] {
            assert_eq!(page(url), app, "{url}");
        }
        assert_eq!(page("http://git.example.com:3000/a/b"), Some("http://git.example.com:3000/a/b".into()));
        for url in ["/srv/git/a.git", "../a", "file:///srv/a.git", "backup:a.git", "https://github.com/", ""]
        {
            assert_eq!(page(url), None, "{url}");
        }
    }
}
