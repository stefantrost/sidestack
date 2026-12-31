//! Folders of their own for branches, so that several agents can work on a project at once. Each is a worktree of git in
//! `.worktrees` in the project's folder: there, sessions, running agents and the check of commits count as the project's.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

use crate::git::{self, Git};
use crate::text;

const FOLDER: &str = ".worktrees";
/// What the name of one for a review begins with. The number of the pull request comes behind it.
const REVIEW: &str = "review-";
/// The most characters of a name that is made from a title.
const LENGTH: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Worktree {
    /// That of its folder.
    pub name: String,
    pub path: PathBuf,
    /// `None` when none is checked out.
    pub branch: Option<String>,
    /// What the branch is for, as git's description of it says: the title of a ticket.
    pub about: Option<String>,
    /// How many of its commits aren't in the main branch.
    pub commits: usize,
    /// The one that was checked out when this was read.
    #[serde(skip)]
    pub commit: String,
}

impl Worktree {
    /// The number of the pull request that it was made to review.
    pub fn reviews(&self) -> Option<u64> {
        self.name.strip_prefix(REVIEW).filter(|_| self.branch.is_none())?.parse().ok()
    }

    /// Whether it was made for the ticket with this title.
    pub fn is_for(&self, title: &str) -> bool {
        self.about.as_ref().is_some_and(|about| *about == plain(title))
    }
}

/// How a title is kept and read back.
fn plain(title: &str) -> String {
    text::one_line(&text::clean(title))
}

/// What git says about the worktrees of the project in `dir`. While it says the same, [`read`] finds nothing new. Empty
/// without any.
pub(crate) fn look(dir: &Path) -> Result<String> {
    if dir.join(FOLDER).is_dir() && dir.join(".git").exists() {
        git::run(dir, &["worktree", "list", "--porcelain", "-z"])
    } else {
        Ok(String::new())
    }
}

/// Those that Sidestack made in there, by name. `merged` is what [`Git::merged`] says.
pub(crate) fn read(dir: &Path, look: &str, merged: &[String]) -> Result<Vec<Worktree>> {
    if look.is_empty() {
        return Ok(Vec::new());
    }
    // Git names them with links resolved.
    let home = dir.canonicalize()?.join(FOLDER);
    let mut found = Vec::new();
    for entry in look.split("\0\0") {
        let field = |name: &str| entry.split('\0').find_map(|line| line.strip_prefix(name));
        let Some(name) = field("worktree ").and_then(|path| Path::new(path).strip_prefix(&home).ok()) else {
            continue;
        };
        let path = home.join(name);
        // Somebody may have deleted the folder.
        if !path.is_dir() {
            continue;
        }
        let branch = field("branch refs/heads/").map(str::to_owned);
        let about = branch.as_ref().and_then(|branch| {
            let about = git::run(dir, &["config", "--get", &described(branch)]).ok()?;
            Some(text::clean(about.trim())).filter(|about| !about.is_empty())
        });
        let commit = field("HEAD ").unwrap_or("HEAD").to_owned();
        let new = [&["rev-list", "--count", &commit, "--not"][..], &refs(merged)].concat();
        let commits = git::run(dir, &new)?.trim().parse().context("unexpected `git rev-list` output")?;
        let name = name.to_string_lossy().into_owned();
        found.push(Worktree { name, path, branch, about, commits, commit });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

fn refs(merged: &[String]) -> Vec<&str> {
    merged.iter().map(String::as_str).collect()
}

/// The setting of git that describes a branch. It goes along when the branch is renamed.
fn described(branch: &str) -> String {
    format!("branch.{branch}.description")
}

/// The name for a branch about this: its first words.
fn name_for(about: &str) -> String {
    let name = text::hyphenated(about, LENGTH);
    if name.is_empty() { "ticket".into() } else { name }
}

/// A folder for work on `about`: the one that is there for it, or a new one with a branch of its own.
pub(crate) fn add_for(dir: &Path, git: &Git, about: &str) -> Result<Worktree> {
    let known = read(dir, &look(dir)?, &git.merged)?;
    if let Some(there) = known.into_iter().find(|tree| tree.is_for(about)) {
        return Ok(there);
    }
    let about = plain(about);
    let name = name_for(&about);
    let is_free = |name: &String| {
        let is_same =
            || git::run(dir, &["config", "--get", &described(name)]).is_ok_and(|it| it.trim() == about);
        !dir.join(FOLDER).join(name).exists() && (!has_branch(dir, name) || is_same())
    };
    let name = names(&name).find(is_free).context("no name is left for the branch")?;
    let made = add(dir, git, &name)?;
    git::run(dir, &["config", &described(&name), &about])?;
    Ok(Worktree { about: Some(about), ..made })
}

/// A new folder for work that has no name yet, with a branch to rename.
pub(crate) fn add_unnamed(dir: &Path, git: &Git) -> Result<Worktree> {
    let is_free = |name: &String| !dir.join(FOLDER).join(name).exists() && !has_branch(dir, name);
    let mut names = (1..1000).map(|i| format!("work-{i}"));
    add(dir, git, &names.find(is_free).context("no name is left for the branch")?)
}

/// `name`, and then the same with a number.
fn names(name: &str) -> impl Iterator<Item = String> {
    let more = (2..100).map(move |i| format!("{name}-{i}"));
    std::iter::once(name.to_owned()).chain(more)
}

fn has_branch(dir: &Path, name: &str) -> bool {
    git::run(dir, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{name}")]).is_ok()
}

/// A folder for this branch: the one that is there, or a new one. The branch is made from the main one unless there is one
/// with this name.
pub(crate) fn add(dir: &Path, git: &Git, branch: &str) -> Result<Worktree> {
    ensure!(git.last_commit.is_some(), "there is no commit yet to begin a branch with");
    git::run(dir, &["check-ref-format", "--branch", branch])
        .ok()
        .with_context(|| format!("{} can't be the name of a branch", text::clean(branch)))?;
    let is_main = git.merged.iter().any(|main| main.ends_with(&format!("/{branch}")));
    ensure!(!is_main, "{branch} is the main branch. Name a new one");
    let seen = look(dir)?;
    let known = read(dir, &seen, &git.merged)?;
    if let Some(there) = known.into_iter().find(|tree| tree.branch.as_deref() == Some(branch)) {
        return Ok(there);
    }

    let name = branch.replace('/', "-");
    let place = free_place(dir, &name, &seen)?;
    if has_branch(dir, branch) {
        git::run(dir, &["worktree", "add", &place, branch])?;
    } else {
        git::run(dir, &["worktree", "add", "--no-track", "-b", branch, &place, start(dir, git)])?;
    }
    let made = read(dir, &look(dir)?, &git.merged)?.into_iter().find(|tree| tree.name == name);
    made.context("git made no worktree")
}

/// The path for a new folder with this name. `seen` is what [`look`] says.
fn free_place(dir: &Path, name: &str, seen: &str) -> Result<String> {
    let path = home(dir)?.join(name);
    let place = path.to_str().context("the folder's name isn't text")?;
    let entry = format!("worktree {}", path.display());
    if !path.exists() && seen.split('\0').any(|line| line == entry) {
        // Somebody has deleted the folder, and git still waits for it to come back.
        git::run(dir, &["worktree", "remove", place])?;
    }
    Ok(place.to_owned())
}

pub(crate) fn name_of_review(number: u64) -> String {
    format!("{REVIEW}{number}")
}

/// Where git keeps the commit that is looked at in the folder `name`. It isn't a branch, so nothing shows it as one.
pub(crate) fn kept(name: &str) -> String {
    format!("refs/sidestack/{name}")
}

/// A folder to look at a commit without a branch: the one that is there from the last time, or a new one.
pub(crate) fn add_review(dir: &Path, name: &str, commit: &str) -> Result<Worktree> {
    let seen = look(dir)?;
    let there = read(dir, &seen, &[])?.into_iter().find(|tree| tree.name == name);
    if let Some(tree) = there {
        ensure!(tree.branch.is_none(), "somebody works on a branch in the folder {name}");
        // Building and testing may have changed something, which would be looked at as a part of the commit.
        git::run(&tree.path, &["checkout", "--quiet", "--force", "--detach", commit])?;
        return Ok(tree);
    }
    let place = free_place(dir, name, &seen)?;
    git::run(dir, &["worktree", "add", "--detach", &place, commit])?;
    read(dir, &look(dir)?, &[])?.into_iter().find(|tree| tree.name == name).context("git made no worktree")
}

/// The folder that has them all, with links resolved as git does.
fn home(dir: &Path) -> Result<PathBuf> {
    let home = dir.join(FOLDER);
    fs::create_dir_all(&home).with_context(|| format!("can't create {}", home.display()))?;
    // Keeps all of it out of the project's own files, without a change to those.
    let ignored = home.join(".gitignore");
    if !ignored.exists() {
        fs::write(&ignored, "*\n").with_context(|| format!("can't write {}", ignored.display()))?;
    }
    Ok(home.canonicalize()?)
}

/// Where a new branch begins: at the main one, here or as of the last fetch, whichever has more.
fn start<'a>(dir: &Path, git: &'a Git) -> &'a str {
    match &git.merged[..] {
        [here, there] if git::run(dir, &["merge-base", "--is-ancestor", here, there]).is_ok() => there,
        [first, ..] => first,
        [] => "HEAD",
    }
}

/// Deletes a folder, and its branch when that has nothing that the main one hasn't. Fails when something would be lost.
pub(crate) fn remove(dir: &Path, git: &Git, name: &str) -> Result<()> {
    let trees = read(dir, &look(dir)?, &git.merged)?;
    let tree = trees.into_iter().find(|tree| tree.name == name).context("it is gone already")?;
    match loss(&tree)? {
        Some(why) => bail!(why),
        None => delete(dir, &tree, tree.commits == 0),
    }
}

/// What would be lost with a folder, as the reason not to delete it.
pub(crate) fn loss(tree: &Worktree) -> Result<Option<&'static str>> {
    // Also new files, which the user may have told git not to list.
    let changed = || git::run(&tree.path, &["status", "--porcelain", "--untracked-files=normal"]);
    // Nobody works in one for a review, so what is left there isn't missed.
    if tree.reviews().is_none() && !changed()?.is_empty() {
        return Ok(Some("there are changes in it that aren't committed"));
    }
    if git::hash_of(&tree.path, "HEAD")? != tree.commit {
        return Ok(Some("somebody has just committed something in it"));
    }
    let is_elsewhere = || git::run(&tree.path, &["for-each-ref", "--count=1", "--contains", "HEAD"]);
    if tree.branch.is_none() && is_elsewhere()?.is_empty() {
        return Ok(Some("no branch is checked out in it, so its commits could get lost"));
    }
    Ok(None)
}

/// Deletes a folder that nothing is lost with, and its branch if nobody needs that either.
pub(crate) fn delete(dir: &Path, tree: &Worktree, with_branch: bool) -> Result<()> {
    let path = tree.path.to_str().context("the folder's name isn't text")?;
    let force: &[&str] = if tree.reviews().is_some() { &["--force"] } else { &[] };
    git::run(dir, &[&["worktree", "remove"], force, &[path]].concat())?;
    match &tree.branch {
        Some(branch) if with_branch => git::delete_branch(dir, branch, &tree.commit),
        Some(_) => Ok(()),
        None => git::run(dir, &["update-ref", "-d", &kept(&tree.name)]).map(drop),
    }
}

/// The folder that git has checked out around `path`, which is in the project `dir`: a worktree in there, or the project's
/// own.
pub(crate) fn around(dir: &Path, path: &Path) -> PathBuf {
    let Ok(ours) = dir.join(".git/worktrees").canonicalize() else { return dir.to_owned() };
    let is_worktree = |place: &&Path| {
        let text = fs::read_to_string(place.join(".git")).unwrap_or_default();
        // It can be told from a submodule by where it leads.
        let leads =
            text.strip_prefix("gitdir: ").and_then(|to| place.join(to.trim_end()).canonicalize().ok());
        leads.is_some_and(|to| to.starts_with(&ours))
    };
    let mut places = path.ancestors().take_while(|place| *place != dir);
    places.find(is_worktree).unwrap_or(dir).to_owned()
}

/// What to call the tab of a terminal in this folder. `None` when it isn't one of these.
pub(crate) fn tab(dir: &Path) -> Option<String> {
    let name = dir.file_name().filter(|_| dir.parent().is_some_and(|home| home.ends_with(FOLDER)))?;
    Some(name.to_string_lossy().into_owned())
}
