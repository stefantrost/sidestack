use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde::Serialize;

use crate::{terminals, text};

pub const MISSING: &str = "git isn't installed. Get it with `xcode-select --install`.";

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
    pub unmerged: Vec<Commit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Commit {
    pub hash: String,
    pub time: Timestamp,
    /// When it was first made. Amending and rebasing change only `time`.
    pub authored: Timestamp,
    pub subject: String,
    /// The branch it is on, when HEAD doesn't have it.
    pub branch: Option<String>,
}

/// Git facts of the repository rooted at `dir`, or `None` when it has none of its own.
pub fn read(dir: &Path) -> Result<Option<Git>> {
    if !dir.join(".git").exists() {
        return Ok(None);
    }
    if !is_installed() {
        bail!(MISSING);
    }
    let mut git = Git::default();
    let status = run(dir, &["status", "--porcelain=v2", "--branch", "--show-stash", "-z"])?;
    let unborn = parse_status(&status, &mut git);
    let remotes = run(dir, &["remote"])?;
    if let Some(remote) = remotes.lines().find(|r| *r == "origin").or(remotes.lines().next()) {
        git.has_remote = true;
        // A remote may have no address.
        git.page = run(dir, &["remote", "get-url", remote]).ok().and_then(|url| page(url.trim()));
    }
    if unborn {
        return Ok(Some(git));
    }

    let heads =
        run(dir, &["for-each-ref", "--sort=-committerdate", "--format=%(committerdate:unix)", "refs/heads"])?;
    git.branches = heads.lines().count();
    git.last_commit = heads.lines().next().map(parse_time).transpose()?;
    let unpushed = run(dir, &["rev-list", "--count", "--branches", "--not", "--remotes"])?;
    git.unpushed = unpushed.trim().parse().context("unexpected `git rev-list` output")?;
    git.commits = commits(dir, &["HEAD"])?;
    if git.branches > 1 || git.branch.is_none() {
        git.unmerged = commits(dir, &["--branches", "--not", "HEAD"])?;
        // Rebasing leaves the old ones on their branch.
        let made = |commit: &Commit| (commit.authored, commit.subject.clone());
        let merged: HashSet<_> = git.commits.iter().map(made).collect();
        git.unmerged.retain(|commit| !merged.contains(&made(commit)));
    }
    Ok(Some(git))
}

/// The latest commits that `which` leads to, without merges.
fn commits(dir: &Path, which: &[&str]) -> Result<Vec<Commit>> {
    let count = COMMITS.to_string();
    let log = ["log", "--no-merges", "-n", &count, "--format=%h%x1f%ct%x1f%at%x1f%S%x1f%s"];
    let log = run(dir, &[&log[..], which].concat())?;
    let commit = |line: &str| {
        let parts: Vec<&str> = line.splitn(5, '\u{1f}').collect();
        let [hash, time, authored, branch, subject] = parts[..] else {
            bail!("unexpected `git log` output");
        };
        Ok(Commit {
            hash: hash.into(),
            time: parse_time(time)?,
            authored: parse_time(authored)?,
            subject: text::clean(subject),
            branch: (branch != "HEAD").then(|| text::clean(branch)),
        })
    };
    log.lines().map(commit).collect()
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
                match rest.split_once(' ') {
                    Some(("branch.oid", "(initial)")) => unborn = true,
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
                None
            }
            _ => None,
        };
        git.changed.extend(path.map(PathBuf::from));
    }
    unborn
}

/// The files in `dir` that are committed or could be, relative to it.
pub fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let ask = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
    let list = run(dir, &ask)?;
    Ok(list.split('\0').filter(|path| !path.is_empty()).map(PathBuf::from).collect())
}

/// A Mac without Apple's developer tools has a `git` too, but that one only opens a window that offers
/// to install them, at every call.
pub fn is_installed() -> bool {
    static KNOWN: Mutex<bool> = Mutex::new(false);
    let Ok(mut known) = KNOWN.lock() else { return true };
    if !*known {
        let tools = || Command::new("xcode-select").arg("-p").output().is_ok_and(|out| out.status.success());
        *known = match terminals::find("git") {
            Some(git) if cfg!(target_os = "macos") && git == Path::new("/usr/bin/git") => tools(),
            git => git.is_some(),
        };
    }
    *known
}

fn parse_time(seconds: &str) -> Result<Timestamp> {
    Ok(Timestamp::from_second(seconds.trim().parse()?)?)
}

fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        // Keep `status` from refreshing the index, and the repository's config from starting a
        // file-watching program.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .context("can't run git")?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr);
        bail!("git {} failed: {}", args[0], text::clean(error.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::page;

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
