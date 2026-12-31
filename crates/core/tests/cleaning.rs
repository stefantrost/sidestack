//! Cleaning up after merged pull requests, with a real repository and a stand-in for GitHub.
#![cfg(unix)]

mod hub;

use std::path::PathBuf;
use std::{fs, slice};

use hub::{World, git};
use serde_json::{Value, json};
use sidestack_core::Agent;
use sidestack_core::tools::Tool;
use sidestack_core::turns::State;

/// A folder for a branch, with a commit that nothing else has. Returns both.
fn work(world: &World, name: &str) -> (PathBuf, String) {
    let folder = world.sidestack.branch_at(&world.app(), name).unwrap().path;
    fs::write(folder.join(format!("{name}.txt")), name).unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-qm", name]);
    let tip = git(&folder, &["rev-parse", "HEAD"]);
    (folder, tip)
}

/// A pull request of an agent that was merged when `tip` was the last commit of its branch.
fn merged(number: u64, branch: &str, tip: &str) -> Value {
    json!({
        "number": number, "branch": branch, "is_from_fork": false,
        "author": {"login": "zoe-agents", "__typename": "Bot"},
        "commits": {"nodes": [{"commit": {"oid": "first"}}, {"commit": {"oid": tip}}]},
    })
}

/// How many were deleted, with what GitHub says about the repository.
fn clean_with(world: &World, repository: Option<Value>, agents: Vec<Agent>) -> usize {
    world.github.lock().unwrap().page = repository.map(|it| (it, String::new()));
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    world.sidestack.clean_up(&facts, || Ok(agents)).unwrap()
}

fn clean(world: &World, pulls: &[Value]) -> usize {
    clean_with(world, Some(json!({"pulls": {"nodes": pulls}})), Vec::new())
}

fn branches(world: &World) -> String {
    world.git(&["branch", "--format=%(refname:short)"])
}

#[test]
fn a_merged_pull_request_leaves_no_folder_and_no_branch() {
    let world = World::new();
    world.sign_in();
    let (login, tip) = work(&world, "login");
    let (menu, _) = work(&world, "menu");
    let review = world.app().join(".worktrees/review-12");
    world.git(&["worktree", "add", "-q", "--detach", ".worktrees/review-12", &tip]);
    world.git(&["update-ref", "refs/sidestack/review-12", &tip]);
    fs::write(review.join("a.txt"), "tried").unwrap();

    assert_eq!(clean(&world, &[]), 0);
    // The main branch here doesn't have it yet, and never will have this very commit when GitHub made another one of it.
    assert_eq!(clean(&world, &[merged(12, "login", &tip)]), 2);
    assert!(!login.exists() && !review.exists() && menu.exists());
    assert_eq!(branches(&world), "main\nmenu");
    assert_eq!(world.git(&["for-each-ref", "refs/sidestack"]), "");
}

#[test]
fn a_folder_that_is_needed_stays() {
    let world = World::new();
    world.sign_in();
    let (login, tip) = work(&world, "login");
    let pull = merged(12, "login", &tip);
    let mut from_fork = pull.clone();
    from_fork["is_from_fork"] = json!(true);
    // There are other commits since, or it is about another branch.
    for pull in [merged(12, "login", "older"), merged(12, "menu", &tip), from_fork] {
        assert_eq!(clean(&world, &[pull]), 0);
    }

    let agent = Agent {
        project: "code/app".into(),
        tool: Tool::Omp,
        state: State::Idle,
        since: None,
        cwd: login.join("src"),
        pid: 7,
        tty: "ttys007".into(),
    };
    let page = json!({"pulls": {"nodes": [pull.clone()]}});
    assert_eq!(clean_with(&world, Some(page), vec![agent]), 0, "an agent is there");
    fs::write(login.join("new.txt"), "x").unwrap();
    assert_eq!(clean(&world, slice::from_ref(&pull)), 0, "it isn't committed");
    fs::remove_file(login.join("new.txt")).unwrap();
    world.git(&["worktree", "lock", ".worktrees/login"]);
    assert_eq!(clean(&world, slice::from_ref(&pull)), 0, "the user has locked it");
    world.git(&["worktree", "unlock", ".worktrees/login"]);
    assert_eq!(clean_with(&world, Some(Value::Null), Vec::new()), 0, "GitHub doesn't show the repository");
    assert_eq!(clean_with(&world, None, Vec::new()), 0, "GitHub doesn't accept the login");
    assert!(login.join("login.txt").exists() && branches(&world) == "login\nmain");

    world.sign_in();
    assert_eq!(clean(&world, &[pull]), 1);
}

#[test]
fn a_branch_without_a_folder_goes_when_it_was_an_agents() {
    let world = World::new();
    world.sign_in();
    world.git(&["switch", "-qc", "login"]);
    world.commit("Add login", "two");
    world.git(&["branch", "develop"]);
    let tip = world.git(&["rev-parse", "HEAD"]);
    let mut by_user = merged(13, "develop", &tip);
    by_user["author"] = json!({"login": "zoe", "__typename": "User"});
    let main = world.git(&["rev-parse", "main"]);
    let pulls = [merged(12, "login", &tip), by_user, merged(14, "main", &main)];

    assert_eq!(clean(&world, &pulls), 0, "the project's folder has it checked out");
    world.git(&["switch", "-q", "main"]);
    assert_eq!(clean(&world, &pulls), 1);
    assert_eq!(branches(&world), "develop\nmain", "the user may go on with theirs");
}
