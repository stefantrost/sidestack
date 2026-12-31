//! What a pull request does to the insights, with real repositories and a stand-in for GitHub.
#![cfg(unix)]

mod hub;

use std::fs;

use hub::World;
use serde_json::json;
use sidestack_core::describe::effect as words;
use sidestack_core::effect::{Changed, Commits, Effect, LENGTH};
use sidestack_core::trend::Change;

/// A function with this many lines, which is hard to follow.
fn pick(lines: usize) -> String {
    let fill: String = (0..lines - 8).map(|i| format!("  use({i});\n")).collect();
    let nested =
        "  if (x) {\n    for (const y of x) {\n      if (y) { return y; }\n    }\n  }\n  return x;\n";
    format!("export function pick(x) {{\n{fill}{nested}}}\n")
}

fn write(world: &World, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = world.app().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
}

/// The world with the pull request #12, whose code nobody has here. The main branch went on since, which GitHub says.
fn world() -> (World, Commits) {
    let world = World::new();
    let old = "export function old(x) {\n  return x ? 1 : 2;\n}\n";
    write(&world, &[("core/a.ts", &pick(10)), ("core/b.ts", "f();\n"), ("core/old.ts", old)]);
    write(&world, &[("core/e.ts", "import './old';\n"), ("ui/page.ts", "f();\n")]);
    world.commit("Add code", "one");
    for lines in [11, 12] {
        write(&world, &[("core/a.ts", &pick(lines))]);
        world.commit("Change it", "one");
    }
    world.push_main();

    world.git(&["switch", "-qc", "work"]);
    let long = format!("import './b';\nimport '../ui/page';\n{}", pick(31));
    write(&world, &[("core/a.ts", &pick(20)), ("AGENTS.md", "`core` must not use `ui`.\n")]);
    world.commit("Begin", "one");
    write(&world, &[("core/a.ts", &long), ("core/b.ts", "import './a';\ntry { f(); } catch {}\n")]);
    write(&world, &[("core/e.ts", "import './new';\n"), ("core/a.test.ts", "test();\ntest();\n")]);
    world.git(&["mv", "core/old.ts", "core/new.ts"]);
    world.commit("End", "one");
    world.make_pull();
    let last = world.git(&["rev-parse", "HEAD"]);

    world.git(&["switch", "-q", "main"]);
    write(&world, &[("core/meanwhile.ts", "f();\ng();\n")]);
    world.commit("Meanwhile", "two");
    world.push_main();
    world.git(&["branch", "-qD", "work"]);
    world.git(&["reflog", "expire", "--expire=now", "--all"]);
    world.git(&["gc", "-q", "--prune=now"]);
    let base = world.git(&["rev-parse", "main"]);
    (world, Commits { number: 12, branch: "main".into(), base, last })
}

fn read(world: &World, commits: &Commits) -> Result<Effect, String> {
    let facts = world.sidestack.facts_at(&world.app()).unwrap();
    world.sidestack.effect(&facts, commits).map_err(|e| format!("{e:#}"))
}

fn name(changed: &Changed) -> &str {
    &changed.after.as_ref().or(changed.before.as_ref()).unwrap().0.function.name
}

#[test]
fn each_part_is_compared_with_the_code_before_the_pull_request() {
    let (world, commits) = world();
    let effect = read(&world, &commits).unwrap();

    // What came to the main branch meanwhile isn't a part of it, and neither is a file that was only moved.
    let files: Vec<_> = effect.files.iter().map(|(path, sizes)| (&**path, *sizes)).collect();
    assert_eq!(files, [("core/a.ts", [12, 33]), ("core/b.ts", [1, 2])]);
    let said = "+22 lines of code and +2 lines of tests. That makes 40 lines of code.";
    assert_eq!(words::size(&effect), Some((Change::Neither, said.into())));

    let long = effect.changed(&LENGTH);
    assert_eq!((long.len(), name(long[0]), long[0].sizes(LENGTH.of)), (1, "pick", [Some(12), Some(31)]));
    assert_eq!(words::functions(&effect, &LENGTH).unwrap().0, Change::Worse);
    // Two commits of a branch are one change, as after the merge. It was written before and changed twice.
    let changes = [&long[0].before, &long[0].after].map(|side| side.as_ref().unwrap().1);
    assert_eq!((changes, effect.hotspots().len()), ([2, 3], 1));

    let [before, after] = effect.architecture.each_ref().map(|architecture| &architecture.modules);
    let links = |links: &[sidestack_core::architecture::Link],
                 modules: &sidestack_core::architecture::Modules| {
        let name = |at: usize| modules.all[at].path.clone();
        links.iter().map(|link| format!("{} {}", name(link.from), name(link.to))).collect::<Vec<_>>()
    };
    let mut new = links(&effect.links.new, after);
    new.sort();
    assert_eq!(new, ["core/a.ts core/b.ts", "core/a.ts ui/page.ts", "core/b.ts core/a.ts"]);
    assert!(links(&effect.links.gone, before).is_empty(), "the file that it leads to was only moved");
    assert_eq!((effect.loops.new.len(), effect.loops.gone.len()), (1, 0));
    assert_eq!(
        words::loops(&effect),
        Some((Change::Worse, "2 modules need each other, before none.".into()))
    );
    // The rule comes with it.
    let breach = &effect.breaches.new[..];
    assert_eq!((breach.len(), &*breach[0].file, breach[0].line), (1, "core/a.ts", 2));
    let (path, spot) = &effect.ignored.new[0];
    assert_eq!((&**path, spot.line, effect.ignored.gone.len()), ("core/b.ts", 2, 0));
}

#[test]
fn a_pull_request_that_only_takes_back_another_one_makes_all_of_it_better() {
    let (world, commits) = world();
    read(&world, &commits).unwrap();
    world.git(&["switch", "-q", "--detach", &commits.last]);
    world.git(&["rm", "-rq", "core/a.ts", "core/b.ts"]);
    world.git(&["commit", "-qm", "Take it out"]);
    let last = world.git(&["rev-parse", "HEAD"]);
    let effect = read(&world, &Commits { base: commits.last, last, ..commits }).unwrap();
    let said = [
        words::functions(&effect, &LENGTH),
        words::ignored(&effect),
        words::loops(&effect),
        words::rules(&effect),
        words::hotspots(&effect),
    ];
    assert!(said.iter().all(|said| said.as_ref().unwrap().0 == Change::Better), "{said:?}");
}

#[test]
fn its_commits_come_from_github_once_and_leave_nothing_to_see() {
    let (world, commits) = world();
    let seen = || (world.git(&["for-each-ref"]), world.git(&["status", "--porcelain", "--ignored"]));
    let before = seen();
    let is_here = || {
        let ask = ["rev-list", "--objects", "--all", "--reflog"];
        world.git(&ask).contains(&commits.last)
    };
    read(&world, &commits).unwrap();
    assert!(!is_here() && seen() == before && !world.app().join(".worktrees").exists());
    // It can't push.
    let wanted = || world.github.lock().unwrap().wanted.clone();
    assert_eq!(wanted(), [json!({"contents": "read", "pull_requests": "write"})]);
    read(&world, &commits).unwrap();
    assert_eq!(wanted().len(), 1, "they are here now");

    // One that GitHub doesn't have.
    let gone = Commits { last: "c0ffee".repeat(6) + "c0ff", ..commits };
    assert!(read(&world, &gone).is_err());
    world.github.lock().unwrap().rights = None;
    let why = read(&world, &gone).unwrap_err();
    assert!(why.contains("isn't installed on zoe/app"), "{why}");
}

#[test]
fn a_pull_request_without_code_has_nothing_to_compare() {
    let world = World::new();
    let base = world.git(&["rev-parse", "main"]);
    world.commit("Text", "two");
    let last = world.git(&["rev-parse", "HEAD"]);
    let effect = read(&world, &Commits { number: 12, branch: "main".into(), base, last }).unwrap();
    assert!(!effect.has_code && effect.functions.is_empty() && words::size(&effect).is_none());
}
