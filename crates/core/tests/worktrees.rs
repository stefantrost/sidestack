//! Folders of their own for branches, with real repositories.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use sidestack_core::review::Left;
use sidestack_core::{Config, Facts, Sidestack};
use tempfile::TempDir;

struct World {
    dir: TempDir,
    sidestack: Sidestack,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
    let out = Command::new("git").args(who).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(dir: &Path, file: &str, text: &str) {
    fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", &format!("Change {file}")]);
}

impl World {
    /// The project `app` with a commit on `main`.
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let config: Config = serde_json::from_value(json!({"folders": ["~/code"]})).unwrap();
        let home = dir.path().canonicalize().unwrap();
        let world = World { dir, sidestack: Sidestack::new(config, home.clone(), home.join("data")) };
        fs::create_dir_all(world.app()).unwrap();
        git(&world.app(), &["init", "-qb", "main"]);
        commit(&world.app(), "a.txt", "one");
        world
    }

    fn home(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn app(&self) -> PathBuf {
        self.home().join("code/app")
    }

    fn tree(&self, name: &str) -> PathBuf {
        self.app().join(".worktrees").join(name)
    }

    fn facts(&self) -> Facts {
        self.sidestack.scan().unwrap().into_iter().find(|facts| facts.project.name == "app").unwrap()
    }

    /// Name, branch, what it is for and how many commits each has.
    fn trees(&self) -> Vec<(String, String, Option<String>, usize)> {
        let trees = self.facts().worktrees.into_iter();
        trees.map(|tree| (tree.name, tree.branch.unwrap_or_default(), tree.about, tree.commits)).collect()
    }
}

#[test]
fn each_ticket_gets_a_folder_and_a_branch_and_keeps_them() {
    let world = World::new();
    let facts = world.facts();
    let title = "Make Insights the *first* tab, and the user's default";
    let made = world.sidestack.branch_for(&facts, Some(title)).unwrap();
    assert_eq!(made.name, "make-insights-the-first-tab-and-the", "it has the first words");
    assert_eq!((made.path.as_path(), made.branch.as_deref()), (&*world.tree(&made.name), Some(&*made.name)));
    assert_eq!(fs::read_to_string(made.path.join("a.txt")).unwrap(), "one");
    assert_eq!(git(&world.app(), &["status", "--porcelain"]), "", "the project's own folder stays clean");
    assert!(facts.is_outdated());

    // The same one again, also when the agent has renamed its branch.
    commit(&made.path, "b.txt", "two");
    git(&made.path, &["branch", "-m", "tabs"]);
    assert_eq!(world.sidestack.branch_for(&facts, Some(title)).unwrap().path, made.path);
    assert_eq!(world.trees(), [(made.name.clone(), "tabs".into(), Some(title.into()), 1)]);

    // Another ticket that begins with the same words, and work without a ticket.
    let other = "Make Insights the first tab, and the one that opens";
    let other = world.sidestack.branch_for(&facts, Some(other)).unwrap();
    assert_eq!(other.name, "make-insights-the-first-tab-and-the-one");
    let same = "Make insights: the first tab and the ... one!";
    let same = world.sidestack.branch_for(&facts, Some(same)).unwrap();
    assert_eq!(same.name, "make-insights-the-first-tab-and-the-one-2");
    let unnamed = [(); 2].map(|()| world.sidestack.branch_for(&facts, None).unwrap().name);
    assert_eq!(unnamed, ["work-1", "work-2"]);
    assert_eq!(world.sidestack.branch_for(&facts, Some("???")).unwrap().name, "ticket");
}

#[test]
fn work_that_was_stopped_goes_on_and_new_work_begins_with_the_latest() {
    let world = World::new();
    let app = world.app();
    // Somebody has pushed more than is here.
    git(&app, &["clone", "-q", "--bare", ".", "../../github.git"]);
    git(&app, &["remote", "add", "origin", "../../github.git"]);
    git(&app, &["switch", "-qc", "ahead"]);
    commit(&app, "c.txt", "pushed");
    git(&app, &["push", "-q", "origin", "ahead:main"]);
    git(&app, &["fetch", "-q"]);
    git(&app, &["switch", "-q", "main"]);
    git(&app, &["branch", "-qD", "ahead"]);

    let made = world.sidestack.branch_at(&app, "feat/login").unwrap();
    assert_eq!((made.path.as_path(), made.commits), (&*world.tree("feat-login"), 0));
    assert!(made.path.join("c.txt").is_file());
    assert_eq!(
        git(&made.path, &["status", "--branch", "--porcelain"]),
        "## feat/login",
        "it follows no other"
    );

    // Now there is more here than there.
    commit(&app, "d.txt", "here");
    git(&app, &["merge", "-q", "origin/main"]);
    let facts = world.facts();
    let made = world.sidestack.branch_for(&facts, Some("Next one")).unwrap();
    assert!(made.path.join("d.txt").is_file() && made.path.join("c.txt").is_file());

    // The folder of a ticket was removed, and its branch has what was done.
    commit(&made.path, "e.txt", "half");
    world.sidestack.remove_worktree(&facts, "next-one").unwrap();
    assert!(!made.path.exists());
    let again = world.sidestack.branch_for(&facts, Some("Next one")).unwrap();
    assert!(again.path == made.path && again.path.join("e.txt").is_file());
    // Somebody deleted it without git.
    fs::remove_dir_all(&again.path).unwrap();
    assert!(world.trees().iter().all(|(name, ..)| name != "next-one"));
    assert!(world.sidestack.branch_for(&facts, Some("Next one")).unwrap().path.join("e.txt").is_file());
}

#[test]
fn a_folder_goes_only_when_nothing_in_it_is_lost() {
    let world = World::new();
    let facts = world.facts();
    let remove = |name: &str| world.sidestack.remove_worktree(&facts, name).map_err(|e| format!("{e:#}"));
    let branches = || git(&world.app(), &["branch", "--format=%(refname:short)"]);
    let made = world.sidestack.branch_at(&world.app(), "work").unwrap();
    fs::write(made.path.join("new.txt"), "x").unwrap();
    assert!(remove("work").unwrap_err().contains("aren't committed"));
    // Also when the user has told git not to list new files.
    git(&world.app(), &["config", "status.showUntrackedFiles", "no"]);
    assert!(remove("work").is_err_and(|why| why.contains("aren't committed")));
    git(&world.app(), &["config", "--unset", "status.showUntrackedFiles"]);
    commit(&made.path, "new.txt", "x");
    git(&made.path, &["switch", "-q", "--detach"]);
    commit(&made.path, "new.txt", "only here");
    assert!(remove("work").unwrap_err().contains("no branch is checked out"));
    git(&made.path, &["switch", "-q", "work"]);
    // What git ignores can be made again.
    fs::write(world.app().join(".git/info/exclude"), "target\n").unwrap();
    fs::write(made.path.join("target"), "").unwrap();
    remove("work").unwrap();
    assert_eq!((made.path.exists(), &*branches()), (false, "main\nwork"), "the branch has commits");

    world.sidestack.branch_at(&world.app(), "work").unwrap();
    git(&world.app(), &["merge", "-q", "work"]);
    remove("work").unwrap();
    assert_eq!(branches(), "main", "all of it is merged");
    assert!(remove("work").unwrap_err().contains("gone already"));

    for (name, why) in [("main", "is the main branch"), ("a b", "can't be the name"), ("--force", "can't be")]
    {
        let refused = world.sidestack.branch_at(&world.app(), name).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
    let empty = world.home().join("code/empty");
    fs::create_dir(&empty).unwrap();
    assert!(world.sidestack.branch_at(&empty, "a").unwrap_err().to_string().contains("isn't in git"));
    git(&empty, &["init", "-q"]);
    assert!(world.sidestack.branch_at(&empty, "a").unwrap_err().to_string().contains("no commit yet"));
}

#[test]
fn a_command_in_such_a_folder_is_about_what_is_checked_out_there() {
    let world = World::new();
    let made = world.sidestack.branch_at(&world.app(), "work").unwrap();
    fs::create_dir(made.path.join("src")).unwrap();
    commit(&made.path, "src/only.rs", "fn only() {}\n");
    let here = world.sidestack.facts_at(&made.path.join("src")).unwrap();
    assert_eq!((here.project.key().as_str(), &here.project.path), ("code/app", &made.path));
    assert_eq!(here.git.as_ref().unwrap().branch.as_deref(), Some("work"));
    assert_eq!(world.sidestack.gate(&here).unwrap().functions, 1);
    let main = world.sidestack.facts_at(&world.app()).unwrap();
    assert_eq!(world.sidestack.gate(&main).unwrap().functions, 0);
    // Another one can be made from in there, beside it.
    let other = world.sidestack.branch_at(&made.path.join("src"), "other").unwrap();
    assert_eq!(other.path, world.tree("other"));
    assert_eq!(world.sidestack.scan().unwrap().len(), 1, "they are no projects");
}

#[test]
fn sessions_in_such_a_folder_are_the_projects() {
    let world = World::new();
    let made = world.sidestack.branch_at(&world.app(), "work").unwrap();
    let folder: String =
        made.path.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "-");
    let line = |role: &str, more: serde_json::Value| {
        let mut line = json!({"type": role, "timestamp": "2026-02-01T10:00:00Z", "cwd": made.path,
                              "message": {"role": role, "content": "Plan"}});
        line.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        line.to_string()
    };
    let edited = json!({"toolUseResult": {
        "filePath": made.path.join("new.txt"), "structuredPatch": [{"lines": ["+x"]}],
    }});
    let text = [line("user", json!({})), line("assistant", json!({})), line("user", edited)].join("\n");
    let transcripts = world.home().join(".claude/projects").join(folder);
    fs::create_dir_all(&transcripts).unwrap();
    fs::write(transcripts.join("s1.jsonl"), text + "\n").unwrap();
    fs::write(made.path.join("new.txt"), "x").unwrap();

    let facts = world.facts();
    assert_eq!(facts.sessions.len(), 1);
    assert_eq!((facts.sessions[0].cwd.as_path(), facts.sessions[0].id.is_some()), (&*made.path, true));
    let left = world.sidestack.review(&facts, &facts.sessions[0]).unwrap().left;
    assert!(left.contains(&Left::Uncommitted(vec!["new.txt".into()])), "{left:?}");
}
