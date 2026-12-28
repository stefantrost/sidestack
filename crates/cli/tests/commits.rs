//! Real commits, which git has checked by the real command. Everything is in a made-up home folder, also the user's
//! git config.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::json;
use sidestack_core::{Sidestack, config};
use tempfile::TempDir;

const IDENTITY: &str = "[user]\n\tname = t\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n";

struct World {
    home: TempDir,
    sidestack: Sidestack,
}

impl World {
    /// Commits are checked in the folder `~/code`, which has the repository `app`. `None` with a git that is too old:
    /// it ignores all of this.
    fn new() -> Option<World> {
        let world = World::with_folder("code");
        let is_on = world.sidestack.commit_check(&command()).unwrap().is_possible;
        if !is_on {
            eprintln!("not tested: this needs a newer git");
            return None;
        }
        world.turn_on(&command());
        world.git("code/app", &["init", "-q"]);
        Some(world)
    }

    fn with_folder(folder: &str) -> World {
        let home = tempfile::tempdir().unwrap();
        let config = json!({"folders": [format!("~/{folder}")]});
        let data = home.path().join("Application Support/sidestack");
        let sidestack =
            Sidestack::new(serde_json::from_value(config.clone()).unwrap(), home.path().into(), data);
        let world = World { home, sidestack };
        world.write(".config/sidestack/config.json", &config.to_string());
        world.write(".gitconfig", IDENTITY);
        fs::create_dir_all(world.path(folder).join("app")).unwrap();
        world
    }

    fn turn_on(&self, command: &Path) {
        assert!(self.sidestack.check_commits(true, command).unwrap().is_on);
    }

    fn path(&self, path: &str) -> PathBuf {
        self.home.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.path(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn program(&self, path: &str, script: &str) -> PathBuf {
        self.write(path, &format!("#!/bin/sh\n{script}\n"));
        fs::set_permissions(self.path(path), fs::Permissions::from_mode(0o755)).unwrap();
        self.path(path)
    }

    fn run(&self, folder: &str, args: &[&str]) -> Output {
        let mut git = Command::new("git");
        git.args(args).current_dir(self.path(folder)).env_clear().env("HOME", self.home.path());
        git.env("PATH", std::env::var_os("PATH").unwrap()).output().unwrap()
    }

    fn git(&self, folder: &str, args: &[&str]) -> String {
        let out = self.run(folder, args);
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// Commits in `app` what is staged, or whatever `how` says. Fails with what git prints when it refuses.
    fn commit(&self, how: &[&str]) -> Result<String, String> {
        self.commit_in("code/app", how)
    }

    fn commit_in(&self, folder: &str, how: &[&str]) -> Result<String, String> {
        let out = self.run(folder, &[&["commit", "-qm", "Work"], how].concat());
        let text = String::from_utf8(out.stderr).unwrap();
        if out.status.success() { Ok(text) } else { Err(text) }
    }

    /// Stages files of `app`, and commits them.
    fn change(&self, files: &[(&str, &str)]) -> Result<String, String> {
        for (path, text) in files {
            self.write(&format!("code/app/{path}"), text);
        }
        self.git("code/app", &["add", "-A"]);
        self.commit(&[])
    }
}

fn command() -> PathBuf {
    env!("CARGO_BIN_EXE_sidestack").into()
}

fn function(name: &str, lines: usize) -> String {
    format!("fn {name}() {{\n{}}}\n", "    a();\n".repeat(lines - 2))
}

#[test]
fn a_commit_with_a_long_function_is_refused() {
    let Some(world) = World::new() else { return };
    let refused = world.change(&[("a.rs", &function("long", 31))]).unwrap_err();
    let expected = "sidestack: this commit would make the code worse. Fix that instead of skipping the check.\n\
                    Functions that are new or got worse, and have more than 30 lines, a complexity above 10 or a \
                    cognitive complexity above 15:\n\
                    - a.rs:1 long, 31 lines, complexity 1, cognitive 0\n\
                    Sidestack checks each commit in your projects. Its settings have a switch for that.\n";
    assert_eq!(refused, expected);
    assert!(!world.run("code/app", &["rev-parse", "--verify", "HEAD"]).status.success());
    assert_eq!(world.change(&[("a.rs", &function("long", 30))]), Ok(String::new()), "it says nothing then");
}

#[test]
fn only_what_is_committed_counts() {
    let Some(world) = World::new() else { return };
    let (short, long) = (function("f", 30), function("f", 31));
    world.change(&[("a.rs", "fn a() {}\n"), ("b.rs", "fn b() {}\n")]).unwrap();
    let stage = |text: &str| {
        world.write("code/app/a.rs", text);
        world.git("code/app", &["add", "a.rs"]);
    };
    stage(&long);
    world.write("code/app/a.rs", &short);
    assert!(world.commit(&[]).unwrap_err().contains("a.rs:1 f, 31 lines"), "short only on disk");

    // Another file alone, while the long function stays staged.
    world.write("code/app/b.rs", "fn b() { a() }\n");
    world.commit(&["b.rs"]).unwrap();
    assert!(world.commit(&[]).is_err());

    stage(&short);
    world.write("code/app/a.rs", &long);
    assert!(world.commit(&["-a"]).is_err(), "this takes what is on disk");
    world.commit(&[]).unwrap();
    assert_eq!(world.git("code/app", &["show", "HEAD:a.rs"]), short);
}

#[test]
fn old_code_only_must_not_get_worse() {
    let Some(world) = World::new() else { return };
    world.write("code/app/old.rs", &function("old", 40));
    world.git("code/app", &["add", "."]);
    world.commit(&["--no-verify"]).unwrap();
    world.change(&[("new.rs", "fn new() {}\n")]).unwrap();
    world.change(&[("old.rs", &function("old", 36))]).unwrap();
    assert!(
        world.change(&[("old.rs", &function("old", 37))]).unwrap_err().contains("old.rs:1 old, 37 lines")
    );
    // In another file, and then with another name.
    world.change(&[("old.rs", "fn less() {}\n"), ("moved.rs", &function("old", 36))]).unwrap();
    world.change(&[("moved.rs", &function("renamed", 36))]).unwrap();
    let both = function("renamed", 36) + &function("copied", 36);
    let refused = world.change(&[("moved.rs", &both)]).unwrap_err();
    assert!(refused.contains("moved.rs:37 copied") && !refused.contains("renamed"), "{refused}");
    // One that is just as long somewhere else is no excuse.
    let refused = world.change(&[("moved.rs", &function("renamed", 36)), ("c.rs", &function("renamed", 36))]);
    assert!(refused.unwrap_err().contains("c.rs:1 renamed"));
}

#[test]
fn a_merge_brings_what_is_old_on_the_other_branch() {
    let Some(world) = World::new() else { return };
    let git = |args: &[&str]| world.git("code/app", args);
    world.change(&[("both.rs", "fn a() {}\n")]).unwrap();
    git(&["checkout", "-qb", "other"]);
    world.write("code/app/old.rs", &function("old", 40));
    world.write("code/app/both.rs", "fn b() {}\n");
    git(&["add", "."]);
    world.commit(&["--no-verify"]).unwrap();
    git(&["checkout", "-q", "main"]);
    world.change(&[("both.rs", "fn c() {}\n")]).unwrap();
    assert!(!world.run("code/app", &["merge", "-q", "other"]).status.success(), "both changed the same line");
    let refused = world.change(&[("both.rs", &function("solved", 31))]).unwrap_err();
    assert!(refused.contains("both.rs:1 solved") && !refused.contains("old.rs"), "{refused}");
    world.change(&[("both.rs", "fn b() { c() }\n")]).unwrap();
    assert_eq!(git(&["rev-list", "--count", "--merges", "HEAD"]), "1\n");
}

#[test]
fn a_rule_holds_back_only_new_places_that_break_it() {
    let Some(world) = World::new() else { return };
    let module = |uses: &str| format!("use {uses};\nfn f() {{}}\n");
    world.write("code/app/Cargo.toml", "[package]\nname = \"app\"\n");
    world.write("code/app/src/lib.rs", "mod core;\nmod more;\nmod ui;\n");
    world.write("code/app/src/ui.rs", "pub struct Button;\n");
    world.write("code/app/src/more.rs", "fn more() {}\n");
    world.change(&[("src/core.rs", &module("crate::ui::Button"))]).unwrap();
    let rule = "`src/core` and `src/more` must not use `src/ui`.\n";
    world.change(&[("AGENTS.md", rule)]).unwrap();
    world.change(&[("src/core.rs", &(module("crate::ui::Button") + "fn g() {}\n"))]).unwrap();
    let refused = world.change(&[("src/more.rs", &module("crate::ui::Button"))]).unwrap_err();
    let place = "Some places use what is off limits:\n- src/more.rs:1 crate::ui::Button, src/more must not use src/ui\n";
    assert!(refused.contains(place), "{refused}");

    let back =
        [("src/more.rs", "fn more() {}\n"), ("src/ui.rs", "use crate::core::f;\npub struct Button;\n")];
    let refused = world.change(&back).unwrap_err();
    assert!(
        refused.contains("More modules need each other than at the last commit:\n- 2 of the 3"),
        "{refused}"
    );
}

/// Never written out, or this repository would have it.
fn token(start: &str) -> String {
    format!("{start}{}", "q7Rk2mXv9TzB4nLw".repeat(3))
}

#[test]
fn a_commit_that_brings_a_token_is_refused() {
    let Some(world) = World::new() else { return };
    let (token, line) = (token("ghp_"), |token: &str| format!("export TOKEN={token}\n"));
    let refused = world.change(&[("a.sh", &format!("x\n{}", line(&token)))]).unwrap_err();
    let expected = "sidestack: this commit would put a secret into the repository. Fix that instead of skipping the check.\n\
                    Keys or tokens in files. Read them from somewhere outside of the repository. For a made-up one, say \
                    “not a secret” in a comment on its line:\n\
                    - GitHub token: a.sh:2\n\
                    Sidestack checks each commit in your projects. Its settings have a switch for that.\n";
    assert_eq!(refused, expected);
    // Taken out only on disk, then also of what is staged.
    world.write("code/app/a.sh", "x\n");
    assert!(world.commit(&[]).is_err());
    world.change(&[("a.sh", "x\n")]).unwrap();

    world.change(&[("b.sh", &format!("# Not a secret: made up\n{}", line(&token)))]).unwrap();
    let both = world.change(&[("c.sh", &line(&self::token("npm_"))), ("c.rs", &function("long", 31))]);
    let both = both.unwrap_err();
    assert!(both.contains("put a secret into the repository and make the code worse. Fix"), "{both}");
    assert!(both.contains("- npm token: c.sh:1\n") && both.contains("- c.rs:1 long"), "{both}");
}

#[test]
fn a_token_that_was_there_or_is_revoked_holds_nothing_back() {
    let Some(world) = World::new() else { return };
    let line = |start: &str| format!("export TOKEN={}\n", token(start));
    world.write("code/app/old.sh", &line("ghp_"));
    world.git("code/app", &["add", "."]);
    world.commit(&["--no-verify"]).unwrap();
    world.change(&[("old.sh", &(line("ghp_") + "x\n"))]).unwrap();
    world.git("code/app", &["mv", "old.sh", "moved.sh"]);
    world.commit(&[]).unwrap();
    // A second one in the same file does.
    let refused = world.change(&[("moved.sh", &(line("ghp_") + &line("glpat-")))]).unwrap_err();
    assert!(refused.contains("- GitLab token: moved.sh:2\n") && !refused.contains("GitHub"), "{refused}");

    let facts = world.sidestack.facts_at(&world.path("code/app")).unwrap();
    let leaks = world.sidestack.secrets(&facts).unwrap().leaks;
    let gitlab = leaks.iter().find(|leak| leak.kind == "GitLab token").unwrap();
    // Where the command keeps its data, which git runs.
    let home = world.home.path();
    let command = Sidestack::new(world.sidestack.config.clone(), home.into(), config::data_dir(home));
    command.revoke(&gitlab.mark, true).unwrap();
    world.commit(&[]).unwrap();
}

#[test]
fn other_repositories_and_hooks_go_on_as_before() {
    let Some(world) = World::new() else { return };
    let long = function("long", 31);
    // Outside of the folders, and in a worktree that is outside.
    world.write("work/client/a.rs", &long);
    world.git("work/client", &["init", "-q"]);
    world.git("work/client", &["add", "."]);
    world.commit_in("work/client", &[]).unwrap();
    world.change(&[("a.rs", "fn a() {}\n")]).unwrap();
    world.git("code/app", &["worktree", "add", "-q", "../../work/tree"]);
    world.git("code/app", &["worktree", "add", "-q", "trees/one"]);
    for (tree, is_checked) in [("work/tree", false), ("code/app/trees/one", true)] {
        world.write(&format!("{tree}/b.rs"), &long);
        world.git(tree, &["add", "b.rs"]);
        assert_eq!(world.commit_in(tree, &[]).is_err(), is_checked, "{tree}");
    }

    // The project's own hook runs, too.
    world.program("code/app/hooks/pre-commit", "echo own >> ../../ran");
    world.git("code/app", &["config", "core.hooksPath", "hooks"]);
    world.write("code/app/.gitignore", "trees\n");
    world.change(&[("c.rs", "fn c() {}\n")]).unwrap();
    assert_eq!(world.read("ran"), "own\n");
    assert!(world.change(&[("c.rs", &long)]).is_err());
    // A single project can do without the check.
    world.git("code/app", &["config", "hook.sidestack.enabled", "false"]);
    world.commit(&[]).unwrap();
}

#[test]
fn nobody_waits_for_a_sidestack_that_is_gone_or_broken() {
    let Some(world) = World::new() else { return };
    let long = |i: usize| function(&format!("long{i}"), 31);
    for (i, script) in ["exit 101", "kill -9 $$", "exit 0"].into_iter().enumerate() {
        world.turn_on(&world.program("it's/sidestack", script));
        world.change(&[(&format!("{i}.rs"), &long(i))]).unwrap();
    }
    world.turn_on(&world.program("it's/sidestack", "echo \"$*\" >&2; exit 1"));
    assert_eq!(world.change(&[("a.rs", &long(5))]), Err("gate --staged\n".into()));
    fs::remove_dir_all(world.path("it's")).unwrap();
    world.commit(&[]).unwrap();

    world.turn_on(&command());
    world.write(".config/sidestack/config.json", "{ not json");
    let said = world.change(&[("b.rs", &long(6))]).unwrap();
    assert!(said.starts_with("sidestack: this commit isn't checked: "), "{said}");
}

#[test]
fn turning_it_off_leaves_the_users_git_config_as_it_was() {
    let world = World::with_folder("code");
    let sidestack = &world.sidestack;
    if !sidestack.commit_check(&command()).unwrap().is_possible {
        return;
    }
    let before = format!("{IDENTITY}[include]\n\tpath = ~/mine.gitconfig\n");
    world.write(".gitconfig", &before);
    world.turn_on(&command());
    world.turn_on(&command());
    let entry = "~/Application Support/sidestack/commit-check.gitconfig";
    let on = world.read(".gitconfig");
    assert!(on.starts_with(&before) && on.matches(entry).count() == 1, "{on}");
    assert!(!sidestack.check_commits(false, &command()).unwrap().is_on);
    assert_eq!(world.read(".gitconfig"), before);
    assert_eq!(fs::read_dir(sidestack.data()).unwrap().count(), 0);
    assert!(!sidestack.check_commits(false, &command()).unwrap().is_on, "again is fine");
    let gone = sidestack.check_commits(true, &world.path("gone")).unwrap_err();
    assert!(gone.to_string().starts_with("there is no command"));
    assert_eq!(world.read(".gitconfig"), before);
}

#[test]
fn it_follows_the_folders_and_the_command() {
    let Some(mut world) = World::new() else { return };
    let hook = || world.read("Application Support/sidestack/commit-hook.gitconfig");
    let first = hook();
    let other = world.program("other/sidestack", "exit 0");
    assert!(world.sidestack.commit_check(&other).unwrap().is_on);
    assert_eq!(hook(), first, "a trial version doesn't take over");
    world.turn_on(&other);
    fs::remove_file(&other).unwrap();
    world.sidestack.commit_check(&command()).unwrap();
    assert_eq!(hook(), first, "the app was moved");

    // Git takes the folder's name for a pattern.
    let odd = r#"my [old] "code" \*?"#;
    for folder in [odd, "my o xcodex"] {
        world.write(&format!("{folder}/app/a.rs"), &function("long", 31));
        world.git(&format!("{folder}/app"), &["init", "-q"]);
        world.git(&format!("{folder}/app"), &["add", "."]);
    }
    let folders = json!({"folders": [format!("~/{odd}")]});
    world.write(".config/sidestack/config.json", &folders.to_string());
    world.sidestack.config = serde_json::from_value(folders).unwrap();
    world.sidestack.commit_check(&command()).unwrap();
    assert!(world.commit_in(&format!("{odd}/app"), &[]).is_err());
    world.commit_in("my o xcodex/app", &[]).unwrap();
    world.change(&[("a.rs", &function("long", 31))]).unwrap();
}
