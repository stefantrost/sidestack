//! Agents that resolve threads and approve pull requests, with a stand-in for GitHub.
#![cfg(unix)]

mod hub;

use hub::World;
use serde_json::{Value, json};
use sidestack_core::config::Approvals;
use sidestack_core::describe::pulls as words;
use sidestack_core::github::merging::Next;

/// Made up here, as one that is written out would be found in this repository.
fn token() -> String {
    format!("ghp_{}", "q7Rk2mXv9TzB4nLw".repeat(3))
}

/// The world with the pull request #12, whose branch `work` is checked out and on GitHub.
fn world() -> World {
    let world = World::new();
    world.git(&["switch", "-qc", "work"]);
    world.commit("Work", "two");
    world.make_pull();
    world.git(&["update-ref", "refs/remotes/origin/work", "work"]);
    world
}

fn nodes(nodes: &[Value]) -> Value {
    json!({"totalCount": nodes.len(), "nodes": nodes})
}

fn said(id: &str, login: &str, part: &str) -> Value {
    json!({"id": id, "author": {"login": login, "__typename": "User"}, "is_by_member": part,
           "time": "2026-01-01T10:00:00Z", "body": "Why this?"})
}

fn thread(id: &str, is_resolved: bool, comments: &[Value]) -> Value {
    json!({"id": id, "path": "a.txt", "line": 1, "original_line": 1, "side": "RIGHT", "is_resolved": is_resolved,
           "is_outdated": false, "comments": nodes(comments)})
}

/// What GitHub says about #12, with these threads.
fn pull(threads: &[Value]) -> Value {
    json!({"pull": {
        "number": 12, "title": "Save it", "url": "https://github.com/zoe/app/pull/12", "state": "OPEN", "is_draft": false,
        "updated": "2026-01-01T10:00:00Z", "added": 1, "removed": 1, "head": "work", "base": "main", "decision": null,
        "commit": "head", "base_commit": "base", "author": {"login": "zoe-agents", "__typename": "Bot"},
        "is_by_member": "NONE",
        "is_from_fork": false, "open_threads": {"nodes": []}, "body": "", "comments": nodes(&[]), "reviews": nodes(&[]),
        "threads": nodes(threads),
    }})
}

#[test]
fn an_answer_waits_until_others_can_see_what_it_is_about() {
    let world = world();
    let threads = [thread("open", false, &[said("70", "zoe", "OWNER")])];
    let resolve = |change: &dyn Fn(&mut Value)| {
        let mut pull = pull(&threads);
        change(&mut pull["pull"]);
        world.github.lock().unwrap().standing = pull;
        let facts = world.sidestack.facts_at(&world.app()).unwrap();
        let done =
            world.sidestack.resolve_for_agent(&facts, 12, "open", "Fixed").map_err(|e| format!("{e:#}"));
        let answers = std::mem::take(&mut world.github.lock().unwrap().answers).len();
        assert_eq!(answers, usize::from(done.is_ok()));
        done.map(drop)
    };
    let as_it_is = |_: &mut Value| {};
    // GitHub counts Dependabot among those who can't write there, though its branches are in the repository.
    let by_dependabot = |pull: &mut Value| {
        pull["author"] = json!({"login": "dependabot", "__typename": "Bot"});
        pull["is_by_member"] = json!("CONTRIBUTOR");
    };
    // Its branch only has the same name.
    let from_fork = |pull: &mut Value| pull["is_from_fork"] = json!(true);

    std::fs::write(world.app().join("a.txt"), "fixed").unwrap();
    for change in [&as_it_is as &dyn Fn(&mut Value), &by_dependabot] {
        let told = resolve(change).unwrap_err();
        assert!(told.contains("1 changed file, such as a.txt"), "{told}");
    }
    world.commit("Fix it", "fixed");
    for change in [&as_it_is as &dyn Fn(&mut Value), &by_dependabot] {
        assert!(resolve(change).unwrap_err().contains("sidestack pr push"));
    }
    resolve(&from_fork).unwrap();

    // A build or formatter may write a file again as it was.
    let file = std::fs::File::options().write(true).open(world.app().join("a.txt")).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    assert!(resolve(&as_it_is).unwrap_err().contains("sidestack pr push"), "nothing has changed in it");

    // The tickets change all the time, and a new file may be anything.
    world.git(&["update-ref", "refs/remotes/origin/work", "work"]);
    std::fs::write(world.app().join("notes.txt"), "mine").unwrap();
    resolve(&as_it_is).unwrap();
    std::fs::write(world.app().join("TODO.md"), "## Next\n").unwrap();
    world.commit("Add tickets", "fixed");
    world.git(&["update-ref", "refs/remotes/origin/work", "work"]);
    std::fs::write(world.app().join("TODO.md"), "## Next\n\n- [ ] More\n").unwrap();
    resolve(&as_it_is).unwrap();
}

#[test]
fn an_agent_answers_in_a_thread_and_resolves_it() {
    let world = world();
    let threads = [
        thread("open", false, &[said("70", "zoe", "OWNER"), said("71", "mika", "COLLABORATOR")]),
        thread("done", true, &[said("72", "zoe", "OWNER")]),
        thread("strange", false, &[said("73", "eve", "NONE")]),
        // Begun by a stranger, but the user has taken it up.
        thread("mixed", false, &[said("74", "eve", "NONE"), said("75", "zoe", "OWNER")]),
    ];
    world.github.lock().unwrap().standing = pull(&threads);
    let resolve = |thread: &str, answer: &str| {
        let facts = world.sidestack.facts_at(&world.app()).unwrap();
        world.sidestack.resolve_for_agent(&facts, 12, thread, answer).map_err(|e| format!("{e:#}"))
    };
    // It learns what the open ones are called from what it reads.
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    let shown = world.sidestack.pull_for_agent(&facts, 12).unwrap();
    let shown = words::for_agent(&shown, "2026-01-01T10:30:00Z".parse().unwrap());
    assert!(
        shown.contains("### a.txt:1 · thread open\n") && shown.contains("### a.txt:1, resolved\n"),
        "{shown}"
    );
    assert!(!shown.contains("strange"), "{shown}");

    let secret = format!("It was {}", token());
    for (thread, answer, why) in [
        ("open", " ", "say in the answer what was done"),
        ("open", &*secret, "there is a secret in the text"),
        ("done", "Fixed", "resolved already"),
        ("strange", "Fixed", "no thread strange for agents"),
        ("other", "Fixed", "no thread other for agents"),
    ] {
        let told = resolve(thread, answer).unwrap_err();
        assert!(told.contains(why) && !told.contains(&token()[8..20]), "{told}");
    }
    // Nobody could see what the answer is about.
    world.commit("Fix it", "three");
    assert!(resolve("open", "Fixed").unwrap_err().contains("sidestack pr push"));
    let is_untouched = || {
        let github = world.github.lock().unwrap();
        github.answers.is_empty() && github.resolved.is_empty()
    };
    assert!(is_untouched());

    world.git(&["update-ref", "refs/remotes/origin/work", "work"]);
    let done = resolve("open", " Fixed, it saves first now. ").unwrap();
    assert_eq!((&*done.place, &*done.by), ("a.txt:1", "zoe-agents[bot]"));
    resolve("mixed", "Fixed").unwrap();
    {
        let mut github = world.github.lock().unwrap();
        let answers = std::mem::take(&mut github.answers);
        // GitHub takes answers only to the first comment, though that one isn't shown to the agent.
        assert_eq!(
            answers,
            [
                ("70".into(), json!({"body": "Fixed, it saves first now."})),
                ("74".into(), json!({"body": "Fixed"})),
            ]
        );
        assert_eq!(std::mem::take(&mut github.resolved), ["open", "mixed"]);
        github.standing["pull"]["state"] = json!("MERGED");
    }
    assert!(resolve("open", "Fixed").unwrap_err().contains("#12 isn't open anymore"));
    world.github.lock().unwrap().rights = Some(json!({"contents": "read", "pull_requests": "write"}));
    assert!(resolve("open", "Fixed").unwrap_err().contains("may not push"));
    assert!(is_untouched(), "without the right to push, there is no answer without a resolved thread");
}

/// How #12 stands for merging: who has opened it, and the last verdict of the user on its last commit.
fn standing(author: (&str, &str), head: &str, review: Option<(&str, &str)>) -> Value {
    let reviews = review.map(|(state, body)| json!({"state": state, "body": body, "commit": {"oid": head}}));
    let reviews: Vec<Value> = reviews.into_iter().collect();
    let pull = json!({
        "url": "https://github.com/zoe/app/pull/12", "state": "OPEN", "base": "main", "commit": head,
        "is_draft": false, "mergeable": "MERGEABLE", "status": "CLEAN",
        "author": {"login": author.0, "kind": author.1}, "reviews": {"nodes": reviews},
    });
    json!({"merge": true, "squash": true, "pull": pull})
}

const APP: (&str, &str) = ("zoe-agents", "Bot");
const USER: (&str, &str) = ("zoe", "User");
const COWORKER: (&str, &str) = ("mika", "User");

/// #12 with its last commit, for approvals by the choice of the user.
struct Pull {
    world: World,
    head: String,
}

impl Pull {
    fn new() -> Pull {
        let world = world();
        world.sign_in();
        let head = world.git(&["rev-parse", "HEAD"]);
        Pull { world, head }
    }

    fn stands(&self, author: (&str, &str), review: Option<(&str, &str)>) {
        self.world.github.lock().unwrap().standing = standing(author, &self.head, review);
    }

    /// Who has approved it, and what it takes to merge it then.
    fn approve(&mut self, approvals: Approvals, why: &str) -> Result<(String, Next), String> {
        self.world.sidestack.config.agent_approvals = approvals;
        let facts = self.world.sidestack.facts_at(&self.world.app()).unwrap();
        let approved = self.world.sidestack.approve_for_agent(&facts, 12, why);
        approved.map(|done| (done.by, done.next)).map_err(|e| format!("{e:#}"))
    }

    fn merge(&mut self, approvals: Approvals) -> Result<(), String> {
        self.world.sidestack.config.agent_approvals = approvals;
        let facts = self.world.sidestack.facts_at(&self.world.app()).unwrap();
        self.world.sidestack.merge_approved(&facts, 12).map(|_| ()).map_err(|e| format!("{e:#}"))
    }

    /// The reviews that came, by the app and by the user.
    fn written(&self) -> (Vec<Value>, Vec<Value>) {
        let mut github = self.world.github.lock().unwrap();
        (std::mem::take(&mut github.reviews), std::mem::take(&mut github.by_user))
    }

    fn review(&self, whose: &str) -> Value {
        let body = format!("**Approved by an agent**{whose}, up to {}\n\nRan the tests", &self.head[..7]);
        json!({"commit_id": self.head, "event": "APPROVE", "body": body})
    }
}

#[test]
fn an_agent_approves_in_the_name_that_the_user_has_chosen() {
    let mut pull = Pull::new();
    assert_eq!(pull.world.sidestack.config.agent_approvals, Approvals::Never, "it is off at first");
    pull.stands(COWORKER, None);
    let told = pull.approve(Approvals::Never, "Ran the tests").unwrap_err();
    assert!(told.contains("doesn't let agents approve") && pull.written().0.is_empty(), "{told}");

    // As the app, which can't push for this, and doesn't let an agent merge.
    pull.world.github.lock().unwrap().wanted.clear();
    let done = pull.approve(Approvals::App, " Ran the tests ").unwrap();
    assert_eq!(done, ("zoe-agents[bot]".into(), Next::Approval));
    assert_eq!(pull.written(), (vec![pull.review("")], vec![]));
    let wanted = pull.world.github.lock().unwrap().wanted.clone();
    assert_eq!(wanted, [json!({"contents": "read", "pull_requests": "write"})]);
    assert!(pull.merge(Approvals::App).unwrap_err().contains("zoe hasn't approved it"));
    // The user has already.
    pull.stands(COWORKER, Some(("APPROVED", "")));
    assert_eq!(pull.approve(Approvals::App, "Ran the tests").unwrap().1, Next::Merge);
    pull.merge(Approvals::App).unwrap();
    pull.written();
    // GitHub lets nobody approve their own, and what agents open is the app's.
    pull.stands(APP, None);
    assert!(pull.approve(Approvals::App, "Ran the tests").unwrap_err().contains("it is by zoe-agents[bot]"));

    // As the user, but for what they have opened themselves.
    let done = pull.approve(Approvals::User, "Ran the tests").unwrap();
    assert_eq!(done, ("zoe".into(), Next::Merge));
    assert_eq!(pull.written(), (vec![], vec![pull.review(" in the name of zoe")]));
    // Nobody can approve those for the user, so they aren't sent to do it.
    pull.stands(USER, None);
    for approvals in [Approvals::User, Approvals::App] {
        let done = pull.approve(approvals, "Ran the tests").unwrap();
        assert_eq!(done, ("zoe-agents[bot]".into(), Next::User));
        assert_eq!(pull.written(), (vec![pull.review("")], vec![]));
        assert!(pull.merge(approvals).unwrap_err().contains("They can merge it in the PRs tab"));
    }
    assert!(words::next(Next::User, 12).contains("“Merge…”"));
}

#[test]
fn an_approval_by_an_agent_counts_only_as_long_as_the_user_allows_it() {
    let mut pull = Pull::new();
    let body = pull.review(" in the name of zoe")["body"].as_str().unwrap().to_owned();
    pull.stands(APP, Some(("APPROVED", &body)));
    for approvals in [Approvals::Never, Approvals::App] {
        let told = pull.merge(approvals).unwrap_err();
        assert!(told.contains("An agent did in their name, which they don't allow anymore"), "{told}");
    }
    assert!(pull.world.github.lock().unwrap().merges.is_empty());
    pull.merge(Approvals::User).unwrap();
    // One by the user counts either way.
    pull.stands(APP, Some(("APPROVED", "Looks good")));
    pull.merge(Approvals::Never).unwrap();
    assert_eq!(pull.world.github.lock().unwrap().merges.len(), 2);

    // It takes back nothing that the user has said.
    for (state, body, why) in [
        ("CHANGES_REQUESTED", "No", "only they can take that back"),
        ("APPROVED", "", "zoe has approved it already"),
        ("APPROVED", &*body, "zoe has approved it already"),
        ("DISMISSED", "", "only they can approve that one"),
        ("DISMISSED", &*body, "only they can approve that one"),
    ] {
        pull.stands(APP, Some((state, body)));
        let told = pull.approve(Approvals::User, "Ran the tests").unwrap_err();
        assert!(told.contains(why), "{told}");
    }
    assert_eq!(pull.written(), (vec![], vec![]));
    assert!(
        pull.merge(Approvals::User)
            .unwrap_err()
            .contains("since their review of its last commit was dismissed")
    );

    // That was about another commit, and GitHub itself may have done it when this one came.
    pull.world.github.lock().unwrap().standing["pull"]["reviews"]["nodes"][0]["commit"]["oid"] =
        json!("older");
    assert_eq!(pull.approve(Approvals::User, "Ran the tests").unwrap(), ("zoe".into(), Next::Merge));
    assert_eq!(pull.written(), (vec![], vec![pull.review(" in the name of zoe")]));
}

#[test]
fn an_agent_approves_only_what_it_has_in_front_of_it() {
    let mut pull = Pull::new();
    pull.stands(COWORKER, None);
    assert!(pull.approve(Approvals::User, " ").unwrap_err().contains("say what you have checked"));
    let told = pull.approve(Approvals::User, &format!("Used {}", token())).unwrap_err();
    assert!(told.contains("there is a secret") && !told.contains(&token()[8..20]), "{told}");
    for (place, value, why) in [
        ("/state", json!("closed"), "#12 isn't open anymore"),
        ("/head/repo", json!({"full_name": "eve/app"}), "comes from another repository"),
        ("/head/repo", Value::Null, "comes from another repository"),
        ("/head/sha", json!("other"), "isn't the last commit of #12"),
    ] {
        let before = pull.world.github.lock().unwrap().known.clone();
        *pull.world.github.lock().unwrap().known.pointer_mut(place).unwrap() = value;
        let told = pull.approve(Approvals::User, "Ran the tests").unwrap_err();
        assert!(told.contains(why), "{told}");
        pull.world.github.lock().unwrap().known = before;
    }
    // What it has tried isn't what it approves.
    std::fs::write(pull.world.app().join("a.txt"), "its own").unwrap();
    let told = pull.approve(Approvals::User, "Ran the tests").unwrap_err();
    assert!(told.contains("1 changed file, such as a.txt"), "{told}");
    pull.world.git(&["add", "a.txt"]);
    assert!(pull.approve(Approvals::User, "Ran the tests").is_err(), "staged is not committed");
    assert_eq!(pull.written(), (vec![], vec![]));
    pull.world.git(&["reset", "-q", "--hard"]);
    pull.approve(Approvals::User, "Ran the tests").unwrap();
}
