//! Pushing to a stand-in for GitHub and merging there.
#![cfg(unix)]

mod hub;

use std::fs;

use hub::{World, git};
use serde_json::{Value, json};
use sidestack_core::sending::{Proposal, Sent};

const NEW: Option<Proposal> = Some(Proposal { title: "Add login", body: "- Keeps the session" });

fn send(world: &World, proposal: Option<Proposal>) -> Result<Sent, String> {
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    world.sidestack.send(&facts, proposal).map_err(|e| format!("{e:#}"))
}

/// Why nothing is sent.
fn refusal(world: &World, proposal: Option<Proposal>) -> String {
    let before = world.on_github();
    let why = send(world, proposal).unwrap_err();
    assert_eq!(world.on_github(), before, "{why}");
    why
}

#[test]
fn a_branch_in_a_folder_of_its_own_is_the_one_that_is_sent() {
    let world = World::new();
    // Somebody else works in the project's folder.
    world.git(&["switch", "-qc", "theirs"]);
    let made = world.sidestack.branch_at(&world.app(), "mine").unwrap();
    fs::write(made.path.join("b.txt"), "mine").unwrap();
    git(&made.path, &["add", "."]);
    git(&made.path, &["commit", "-qm", "Mine"]);
    let facts = world.sidestack.facts_at(&made.path).unwrap();
    let sent = world.sidestack.send(&facts, NEW).unwrap();
    assert_eq!((&*sent.branch, sent.commits, sent.is_new), ("mine", 1, true));
    assert!(!world.on_github().0.contains("theirs"));
}

#[test]
fn a_branch_becomes_a_pull_request_in_the_name_of_the_app() {
    let world = World::new();
    let main = world.git(&["rev-parse", "main"]);
    world.git(&["switch", "-qc", "feat/login#1"]);
    world.commit("Add login", "two");
    // Neither goes along, though the project is set to push tags.
    world.git(&["config", "push.followTags", "true"]);
    world.git(&["tag", "-am", "Version", "v1"]);
    assert!(refusal(&world, None).contains("has no open pull request"));

    let sent = send(&world, NEW).unwrap();
    assert_eq!((sent.number, sent.is_new, sent.commits), (1, true, 1));
    assert_eq!((&*sent.author, &*sent.branch), ("zoe-agents[bot]", "feat/login#1"));
    let head = world.git(&["rev-parse", "HEAD"]);
    assert_eq!(world.on_github().0, format!("refs/heads/feat/login#1 {head}\nrefs/heads/main {main}"));
    {
        let mut github = world.github.lock().unwrap();
        let pull = &github.pulls[0];
        assert_eq!((&pull["title"], &pull["body"]), (&json!("Add login"), &json!("- Keeps the session")));
        assert_eq!((&pull["head"], &pull["base"]), (&json!("feat/login#1"), &json!("main")));
        // As the address has it.
        github.pulls[0]["head"] = json!("feat/login%231");
    }
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    assert_eq!(facts.git.unwrap().unpushed, 0, "it is known to be on GitHub");

    // More commits go to the same one.
    world.commit("Fix it", "three");
    let sent = send(&world, None).unwrap();
    assert_eq!((sent.number, sent.is_new, sent.commits), (1, false, 1));
    world.commit("Once more", "four");
    assert!(!send(&world, NEW).unwrap().is_new);
    assert_eq!(world.github.lock().unwrap().pulls.len(), 1);

    // What is on GitHub isn't overwritten.
    world.git(&["commit", "-q", "--amend", "-m", "Rewritten"]);
    let why = refusal(&world, None);
    assert!(why.contains("git push failed") && !why.contains("bot-token"), "{why}");
}

#[test]
fn what_is_the_users_to_publish_stays_here() {
    let world = World::new();
    assert!(refusal(&world, NEW).contains("main is the user's to push"));

    // The user hasn't pushed this one.
    world.commit("Not yet public", "secret plan");
    world.git(&["switch", "-qc", "work"]);
    world.commit("Work", "two");
    let why = refusal(&world, NEW);
    assert!(why.contains("contains 1 commit of main that GitHub doesn't have"), "{why}");
    world.push_main();

    // A token stays in the history, also when it is gone from the file.
    let token = format!("ghp_{}", "q7Rk2mXv9TzB4nLw".repeat(3));
    world.commit("Deploy", &format!("TOKEN={token}"));
    world.commit("Take it out", "");
    let why = refusal(&world, NEW);
    assert!(why.contains("GitHub token") && why.contains("a.txt") && !why.contains(&token[8..20]), "{why}");
    world.git(&["reset", "-q", "--hard", "HEAD~2"]);

    // Somebody else's branch, such as the pages of a website.
    world.git(&["push", "-q", "../../github/zoe/app.git", "main:refs/heads/work"]);
    assert!(refusal(&world, NEW).contains("GitHub has a branch work already"));
    world.git(&["switch", "-qc", "other"]);
    send(&world, NEW).unwrap();
    world.git(&["checkout", "-q", "--detach"]);
    assert!(refusal(&world, NEW).contains("no branch is checked out"));
}

#[test]
fn an_app_that_may_not_push_says_what_the_user_has_to_do() {
    let world = World::new();
    world.git(&["switch", "-qc", "work"]);
    world.commit("Work", "two");
    world.github.lock().unwrap().rights = Some(json!({"contents": "read", "pull_requests": "write"}));
    let why = refusal(&world, NEW);
    assert!(why.contains("doesn't have the right") && why.contains("“Let agents push” turned on"), "{why}");
    assert!(why.contains("/settings/apps/zoe-agents/permissions"), "{why}");
    // The app has it by now, but it isn't accepted.
    world.github.lock().unwrap().asks_for = json!({"contents": "write", "pull_requests": "write"});
    let why = refusal(&world, NEW);
    assert!(why.contains("yet to accept") && !why.contains("/permissions"), "{why}");
    assert!(why.contains("https://github.com/settings/installations/7"), "{why}");
    world.github.lock().unwrap().rights = None;
    assert!(refusal(&world, NEW).contains("isn't installed on zoe/app"));
    // Another key than the one GitHub knows.
    world.github.lock().unwrap().key[20] ^= 1;
    assert!(refusal(&world, NEW).contains("401"));
    world.sidestack.disconnect().unwrap();
    assert!(refusal(&world, NEW).contains("GitHub isn't connected"));
}

/// How #12 stands, with the last verdict of the user and the commit that it is about.
fn standing(review: Option<(&str, &str)>) -> Value {
    let reviews: Vec<Value> = review
        .map(|(state, commit)| json!({"state": state, "commit": {"oid": commit}}))
        .into_iter()
        .collect();
    let pull = json!({
        "url": "https://github.com/zoe/app/pull/12", "state": "OPEN", "base": "main", "commit": "head",
        "is_draft": false, "mergeable": "MERGEABLE", "status": "CLEAN",
        // An app can have the name of its owner.
        "author": {"login": "zoe", "kind": "Bot"}, "reviews": {"nodes": reviews},
    });
    json!({"merge": true, "squash": true, "pull": pull})
}

#[test]
fn an_agent_merges_only_what_the_user_has_approved_as_it_is_now() {
    let world = World::new();
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    let merge = |standing: Value| {
        world.github.lock().unwrap().standing = standing;
        let merged = world.sidestack.merge_approved(&facts, 12).map_err(|e| format!("{e:#}"));
        (merged, std::mem::take(&mut world.github.lock().unwrap().merges))
    };
    let refusal = |standing: Value| {
        let (merged, merges) = merge(standing);
        assert_eq!(merges, Vec::<Value>::new());
        merged.unwrap_err()
    };
    let approved = || standing(Some(("APPROVED", "head")));
    assert!(
        refusal(approved()).contains("wants the user to sign in again"),
        "nobody knows who has to approve"
    );
    // The stand-in answers no request with this token: an agent never acts as the user.
    world.sign_in();

    for (review, why) in [
        (None, "zoe hasn't approved it. Ask them"),
        (Some(("DISMISSED", "head")), "zoe hasn't approved it"),
        (Some(("APPROVED", "older")), "zoe approved it before its last commits came"),
        (Some(("CHANGES_REQUESTED", "head")), "zoe wants something changed"),
    ] {
        let told = refusal(standing(review));
        assert!(told.contains(why), "{told}");
    }
    for (field, value, why) in [
        ("author", json!({"login": "zoe", "kind": "User"}), "#12 is zoe's own"),
        ("mergeable", json!("CONFLICTING"), "#12 conflicts with main"),
        ("is_draft", json!(true), "#12 is a draft"),
        ("state", json!("MERGED"), "#12 isn't open anymore"),
    ] {
        let mut standing = approved();
        standing["pull"][field] = value;
        let told = refusal(standing);
        assert!(told.contains(why), "{told}");
    }
    assert!(refusal(Value::Null).contains("doesn't show this pull request"));

    let (merged, merges) = merge(approved());
    let merged = merged.unwrap();
    assert_eq!((&*merged.by, &*merged.base), ("zoe-agents[bot]", "main"));
    assert_eq!(merges, [json!({"sha": "head", "merge_method": "merge"})]);
    // As the repository allows it.
    for (squash, way) in [(true, "squash"), (false, "rebase")] {
        let mut standing = approved();
        (standing["merge"], standing["squash"]) = (json!(false), json!(squash));
        assert_eq!(merge(standing).1[0]["merge_method"], way);
    }
    // GitHub has the last word.
    world.github.lock().unwrap().objection = Some("Required status check is expected".into());
    assert!(refusal(approved()).contains("405 Method Not Allowed: Required status check is expected"));
    world.github.lock().unwrap().rights = Some(json!({"contents": "read", "pull_requests": "write"}));
    assert!(refusal(approved()).contains("may not push"));
}
