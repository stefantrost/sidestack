//! The command on a real repository, as an agent calls it.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

fn insights(home: &Path, folder: &str, what: &[&str]) -> Result<String, String> {
    run(home, folder, &[&["insights"], what].concat())
}

/// What the command prints in this folder, or why it fails.
fn run(home: &Path, folder: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_sidestack"))
        .args(args)
        .current_dir(home.join(folder))
        .env_clear()
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if out.status.success() { Ok(text(out.stdout)) } else { Err(text(out.stderr)) }
}

fn write(home: &Path, path: &str, text: &str) {
    let file = home.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

/// A home folder with the projects `app` and `other` in `code`, and `secret` beside them.
fn home() -> TempDir {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), ".config/sidestack/config.json", r#"{"folders": ["~/code"]}"#);
    write(home.path(), "code/other/src/x.py", "def x():\n    return 1\n");
    write(home.path(), "secret/s.rs", "fn s() {}\n");
    home
}

/// Changes two files of `app` together in each of `commits` commits.
fn work(home: &Path, commits: usize) {
    fs::create_dir_all(home.join("code/app")).unwrap();
    let git = |args: &[&str]| git(home, args);
    git(&["init", "-qb", "main"]);
    for i in 0..commits {
        let small: String = (0..7).map(|n| format!("fn small{n}() {{ {i} }}\n")).collect();
        let long = format!("    a({i});\n").repeat(40);
        let long = format!("fn long() {{\n    if a {{ if b {{ if c {{\n{long}    }} }} }}\n}}\n");
        write(home, "code/app/src/a.rs", &(small + &long));
        write(home, "code/app/core/b.rs", &format!("fn b() {{ {i} }}\n"));
        git(&["add", "."]);
        git(&["commit", "-qm", &format!("fix: count to {i}")]);
    }
}

/// Runs git in `app`.
fn git(home: &Path, args: &[&str]) {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
    let out =
        Command::new("git").args(identity).args(args).current_dir(home.join("code/app")).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Makes `app` a crate with the modules `a` to `e`. `a` takes two things from `b`, and what `b` uses is up to the test.
fn modules(home: &Path, b: &str) {
    write(home, "code/app/Cargo.toml", "[package]\nname = \"app\"\n");
    write(home, "code/app/src/lib.rs", "mod a;\nmod b;\nmod c;\nmod d;\nmod e;\n");
    write(home, "code/app/src/a.rs", "mod inner;\nuse crate::b::{B, b};\n");
    write(home, "code/app/src/a/inner.rs", "use super::c::C;\nuse ui_kit::Button;\n");
    write(home, "code/app/src/b.rs", b);
    write(home, "code/app/src/c.rs", "pub struct C;\n");
    write(home, "code/app/src/d.rs", "use crate::a;\nfn d() { a::a() }\n");
    write(home, "code/app/src/e.rs", "fn e() {}\n");
}

#[test]
fn secrets_are_named_by_kind_and_place_but_never_printed() {
    let home = home();
    let home = home.path();
    let security = |folder: &str| run(home, folder, &["security"]).unwrap();
    let nothing = "code/other\n\nSECRETS\nNothing that looks like a key or token is in 1 file.\n\nUPDATES\nNo lockfile here \
                   names the packages that the project is built from.\n";
    assert_eq!(security("code/other"), nothing);

    // Never written out, or this repository would have one.
    let token = format!("ghp_{}", "q7Rk2mXv9TzB4nLw".repeat(3));
    write(home, "code/other/src/x.py", &format!("a = 1\nb = '{token}'\n"));
    write(home, "code/other/.env", "API_KEY=abc12345\n");
    let out = security("code/other/src");
    assert!(out.contains("SECRETS\n1 secret is where it doesn't belong. Make a new one"), "{out}");
    assert!(out.contains("\n- GitHub token: src/x.py:2\n") && !out.contains(&token[8..20]), "{out}");
    let files = "FILES FOR SECRETS\n1 file with secrets could get into a commit.\n- .env, 1 secret value, no git here yet\n";
    assert!(out.contains(files), "{out}");
    assert!(run(home, "secret", &["security"]).unwrap_err().contains("in none of the projects"));

    // Lists are only downloaded when the user has allowed that.
    write(home, "code/other/requirements.txt", "Django==5.2.8\n");
    let out = security("code/other");
    let ask = "UPDATES\nHoles in packages aren't known without public lists (about Python packages, 44 MB). The user can \
               allow to download them in the Security tab.\n";
    assert!(out.ends_with(ask), "{out}");
    let uses = |package: &str| run(home, "", &["security", "uses", package]).unwrap();
    assert_eq!(uses("django"), "code/other has django 5.2.8 (Python) in requirements.txt\n");
    assert_eq!(uses("flask"), "No lockfile of your projects names flask.\n");
    assert!(!out.contains("REQUESTS"), "{out}");
    let listed = || run(home, "code/other", &["security", "packages"]).unwrap();
    let packages = "1 Python package.\nTheir licenses aren't in the files that Sidestack may read.\n\ndjango 5.2.8 (Python), \
                    asked for in requirements.txt\n";
    assert_eq!(listed(), packages);
    let lock = "[[package]]\nname = \"left\"\nversion = \"1.0.0\"\nsource = \"registry+https://a.dev/crates.io-index\"\n";
    write(home, "code/other/Cargo.lock", lock);
    let ask = "may read. Those of Rust and Go are in ~/.cargo and ~/go. The user can allow to read them there in the Security \
               tab.\n\n";
    assert!(listed().contains(ask), "{}", listed());
    fs::remove_file(home.join("code/other/Cargo.lock")).unwrap();
    let sbom = run(home, "code/other", &["security", "sbom"]).unwrap();
    let sbom: serde_json::Value = serde_json::from_str(&sbom).unwrap();
    assert_eq!(sbom["components"][0]["purl"], "pkg:pypi/django@5.2.8");
    assert!(run(home, "code/other", &["security", "nothing"]).unwrap_err().contains("unknown command"));

    let shop = "@app.get('/orders')\ndef show(): ...\n\n@app.post('/orders')\n@signed_in\ndef create(): ...\n\n# Lets only \
                users in.\ndef signed_in(f): ...\n";
    write(home, "code/other/shop.py", shop);
    let out = security("code/other");
    let requests = "REQUESTS\nNothing was found that runs before 1 of the 2 requests. A name doesn't tell whether the login \
                    is checked there, and a check can also be in the function of the request itself.\n- signed_in is in \
                    shop.py:9: Lets only users in.\n- Nothing before: 1 request: GET /orders\n- signed_in: 1 request: POST \
                    /orders\n";
    assert!(out.ends_with(requests), "{out}");

    write(home, "code/other/.claude/settings.json", r#"{"permissions": {"allow": ["Bash(curl:*)"]}}"#);
    let out = security("code/other");
    let rights = "\n- .claude/settings.json:1: Bash(curl:*): any address on the network\n";
    assert!(
        out.contains("\nRIGHTS\n1 rule lets agents do a lot without asking.") && out.ends_with(rights),
        "{out}"
    );
}

#[test]
fn modules_have_lists_of_their_own() {
    let home = home();
    let home = home.path();
    modules(home, "// The first line.\nfn b() { crate::a::a() }\n");
    write(
        home,
        "code/app/AGENTS.md",
        "# App\n\n`src/a` must not use `ui-kit`, and `src/x` must not use `y`.\n",
    );
    let list = |what: &str| insights(home, "code/app/src", &[what]).unwrap();
    let conclusion =
        "40 % of the modules are in a loop, where each needs all others. It has 2 of the 5 modules.";
    let loops = "- 2 of the 5 modules: a, b\n- src/b.rs:2 b → a closes a loop\n";
    assert_eq!(list("loops"), format!("LOOPS\n{conclusion}\n{loops}"));
    let rules = "RULES\n1 of 2 rules is broken, in 1 place. 1 of 2 rules is about code that isn't there.\n\
                 - src/a/inner.rs:2 ui_kit::Button, src/a must not use ui-kit\n\
                 - AGENTS.md:3 src/a must not use ui-kit\n\
                 - AGENTS.md:3 src/x must not use y, but there is no such code\n";
    assert_eq!(list("rules"), rules);
    let links = list("links");
    let conclusion =
        "a uses 1 of the other 4 modules and is used by 2. On average, a module uses 0.6 others.";
    assert!(
        links.starts_with(&format!("LINKS\n{conclusion}\n- src/a.rs, uses 1 and is used by 2 of 4")),
        "{links}"
    );
    let reach = list("reach");
    // `a` and `b` reach each other and `d`, all others only themselves.
    let conclusion = "On average, a change to one module can reach 36 % of the modules.";
    let first = "- src/a.rs, 60 %: 2 of 4 others, 2 of them directly\n";
    assert!(reach.starts_with(&format!("REACH\n{conclusion}\n{first}")), "{reach}");
    assert!(list("pairs").starts_with("What the history tells shows here after 5 commits"));

    // A file inside of a module says what there is to know about the module.
    let file = list("a/inner.rs");
    let module = "MODULE\na uses 1 of the other 4 modules and is used by 2. A change to it can reach 2 of the other 4 modules, \
                  2 of them directly. It is in a loop of 2 of the 5 modules.\n- uses b\n- used by b, d\n";
    assert!(file.contains(module), "{file}");

    let python = insights(home, "code/other", &[]).unwrap();
    assert!(python.contains("\nWhich module uses which shows here when there are at least two"), "{python}");
    assert!(insights(home, "code/other", &["loops"]).unwrap().starts_with("Which module uses which"));
}

#[test]
fn modules_that_change_together_are_listed_when_they_are_more_than_files() {
    let home = home();
    let home = home.path();
    modules(home, "fn b() {}\n");
    git(home, &["init", "-qb", "main"]);
    for i in 0..5 {
        write(home, "code/app/src/a/inner.rs", &format!("fn inner() {{ {i} }}\n"));
        write(home, "code/app/src/c.rs", &format!("fn c() {{ {i} }}\n"));
        write(home, "code/app/src/b.rs", &format!("fn b() {{ {i} }}\n"));
        git(home, &["add", "."]);
        git(home, &["commit", "-qm", "Work"]);
    }
    let pairs = insights(home, "code/app", &["pairs"]).unwrap();
    let conclusion =
        "a and b changed together in 5 commits, the most of any pair. In 2 pairs, neither uses the other.";
    assert!(
        pairs.starts_with(&format!("PAIRS\n{conclusion}\n- src/a.rs + src/b.rs, together 5 times, 100 %")),
        "{pairs}"
    );
    assert!(pairs.contains(
        "- src/b.rs + src/c.rs, together 5 times, 100 % of their changes, neither uses the other\n"
    ));

    fs::remove_file(home.join("code/app/src/a/inner.rs")).unwrap();
    let pairs = insights(home, "code/app", &["pairs"]).unwrap();
    assert_eq!(pairs, "Each module is a file here, so the list `coupling` says the same.\n");
}

#[test]
fn the_gate_wants_no_more_loops_than_at_the_last_commit_and_no_broken_rule() {
    let home = home();
    let home = home.path();
    let gate = || run(home, "code/app/src", &["gate"]);
    let passed =
        Ok("Passed: none of the 3 functions has more than 30 lines, a complexity above 10 or a cognitive complexity \
            above 15. No rule is broken, no more modules need each other than at the last commit, and no key or \
            token is in a file.\n"
            .to_owned());
    let commit = || {
        git(home, &["add", "."]);
        git(home, &["commit", "-qm", "Work"]);
    };
    let looped = "fn b() { crate::a::a() }\n";
    let fails = "sidestack: More modules need each other than at the last commit:\n- 2 of the 5 modules: a, b\n\
                 - src/b.rs:1 b → a closes a loop\n";
    modules(home, looped);
    git(home, &["init", "-qb", "main"]);
    assert_eq!(gate(), Err(fails.into()), "all is new before the first commit");
    modules(home, "fn b() {}\n");
    assert_eq!(gate(), passed);
    commit();
    assert_eq!(gate(), passed, "nothing has changed");
    modules(home, looped);
    assert_eq!(gate(), Err(fails.into()));
    git(home, &["add", "."]);
    assert_eq!(gate(), Err(fails.into()), "also when it is about to be committed");

    // Work can go on with a loop that is there already, but not make it larger.
    commit();
    write(home, "code/app/src/e.rs", "fn e() { new() }\n");
    assert_eq!(gate(), passed);
    write(home, "code/app/src/c.rs", "use crate::a::A;\npub struct C;\n");
    write(home, "code/app/src/a/inner.rs", "use crate::c::C;\n");
    let larger = gate().unwrap_err();
    assert!(larger.contains("- 3 of the 5 modules: a, b, c\n"), "{larger}");
    git(home, &["checkout", "-q", "."]);

    write(home, "code/app/CLAUDE.md", "`src` must not use `ui_kit`.\n");
    commit();
    let broken = "sidestack: Some places use what is off limits:\n- src/a/inner.rs:2 ui_kit::Button, src must not use ui_kit\n";
    assert_eq!(gate(), Err(broken.into()), "a rule counts whatever was committed");
}

#[test]
fn a_project_shows_the_worst_of_each_list_and_one_in_full() {
    let home = home();
    let home = home.path();
    work(home, 6);
    // From any folder of the project.
    let short = insights(home, "code/app/core", &[]).unwrap();
    assert!(
        short.starts_with("code/app\n\nSIZE\n52 lines of code, in 2 files. Hardly changed since "),
        "{short}"
    );
    let hotspot = "- src/a.rs:8 long, 44 lines, complexity 4, cognitive 6, changed 5 times\n";
    assert!(short.contains(hotspot), "{short}");
    assert!(short.contains("- core/b.rs + src/a.rs, together 6 times, 100 % of their changes, in different"));
    assert!(short.contains("a.rs, 6 fixes, the latest ") && short.contains(" fix: count to 5\n"));
    assert!(short.contains("4 more: sidestack insights length\n"), "{short}");

    let length = insights(home, "code/app", &["length"]).unwrap();
    assert!(length.starts_with("LENGTH\n") && !length.contains("more:"), "{length}");
    assert_eq!(length.matches("\n- ").count(), 9);
    let other = insights(home, "code/app", &["../other"]).unwrap();
    assert!(other.starts_with("code/other\n") && other.contains("src/x.py:1 x, 2 lines"), "{other}");
    assert!(!other.contains("HOTSPOTS") && other.contains("So far, there is none."));
    let hotspots = insights(home, "code/other", &["hotspots"]).unwrap();
    assert!(hotspots.starts_with("What the history tells shows here after 5 commits"), "{hotspots}");
}

#[test]
fn a_file_is_found_by_the_paths_that_are_printed() {
    let home = home();
    let home = home.path();
    work(home, 6);
    let file = insights(home, "code/app/src", &["a.rs"]).unwrap();
    assert!(file.starts_with("src/a.rs\n51 lines of code\nchanged 6 times, 235 lines replaced; "), "{file}");
    assert!(
        file.contains("\n1 with more than 15 lines or a complexity of either kind above 5, and 7 smaller.\n")
    );
    assert!(file.contains("\n- line 8: long, 44 lines, complexity 4, cognitive 6, changed 5 times\n"));
    assert!(!file.contains("small0") && !file.contains("ERRORS") && !file.contains("DUPLICATES"), "{file}");
    assert!(file.contains("\nCOUPLING\n") && file.contains("\n- core/b.rs, together 6 times"), "{file}");
    for path in ["src/a.rs", home.join("code/app/src/a.rs").to_str().unwrap()] {
        assert_eq!(insights(home, "code/app/core", &[path]).as_ref(), Ok(&file), "{path}");
    }
}

#[test]
fn duplicates_and_ignored_errors_are_listed_with_their_places() {
    let home = home();
    let home = home.path();
    let same: String = (0..6).map(|i| format!("    a({i});\n")).collect();
    write(home, "code/app/src/a.rs", &format!("fn a() {{\n{same}}}\n"));
    write(home, "code/app/src/b.rs", &format!("fn b() {{\n    let _ = c();\n{same}}}\n"));
    let list = |what: &str| insights(home, "code/app", &[what]).unwrap();
    let copy = "- 6 lines: src/a.rs:2 a + src/b.rs:3 b\n";
    let conclusion = "1 piece of code is there more than once. Exact copies are 71 % of all lines.";
    assert_eq!(list("duplicates"), format!("DUPLICATES\n{conclusion}\n{copy}"));
    let expected = "ERRORS\n1 place goes on after an error without a word.\n- src/b.rs:2 let _ = c();\n";
    assert_eq!(list("errors"), expected);
    let file = list("src/b.rs");
    assert!(file.contains(copy) && file.contains("\n- line 2: let _ = c();\n"), "{file}");

    // A copy of it that was changed: a line is new, and another one gone.
    let same: Vec<String> = (0..12).map(|i| format!("    b({i});\n")).collect();
    write(home, "code/app/src/a.rs", &format!("fn a() {{\n{}}}\n", same.concat()));
    write(
        home,
        "code/app/src/b.rs",
        &format!("fn b() {{\n{}    c();\n{}}}\n", same[..5].concat(), same[6..].concat()),
    );
    let copy = "- 11 of 13 lines: src/a.rs:1 a + src/b.rs:1 b\n";
    let conclusion =
        "1 piece of code is there more than once, with differences. Exact copies are 43 % of all lines.";
    assert_eq!(list("duplicates"), format!("DUPLICATES\n{conclusion}\n{copy}"));

    // In any language, and with the first places only.
    let style: String = (0..6).map(|i| format!("  a{i}: b;\n")).collect();
    for i in 0..7 {
        write(home, &format!("code/other/{i}.css"), &format!("a{i} {{\n{style}}}\n"));
    }
    let styles = insights(home, "code/other", &["duplicates"]).unwrap();
    assert!(
        styles.contains("- 6 lines: 0.css:2 + 1.css:2 + 2.css:2 + 3.css:2 + 4.css:2 + 2 more\n"),
        "{styles}"
    );

    write(home, "code/other/run.sh", "a || true\n");
    fs::remove_file(home.join("code/other/src/x.py")).unwrap();
    let errors = insights(home, "code/other", &["errors"]).unwrap();
    assert_eq!(errors, "ERRORS\nThis can't be told for the languages here.\n");
}

#[test]
fn the_gate_names_the_functions_over_a_limit() {
    let home = home();
    let home = home.path();
    let gate = || run(home, "code/app/src", &["gate"]);
    let long = |name: &str, lines: usize| format!("fn {name}() {{\n{}}}\n", "    a();\n".repeat(lines - 2));
    let complex =
        |name: &str, complexity: usize| format!("fn {name}() {{ {}}}\n", "if a {} ".repeat(complexity - 1));
    // Each `if` counts one more than the one around it, which makes 15 with five of them.
    let nested = |name: &str, depth: usize| {
        format!("fn {name}() {{ {}{}}}\n", "if a { ".repeat(depth), "} ".repeat(depth))
    };
    let limits = "more than 30 lines, a complexity above 10 or a cognitive complexity above 15";
    let fits = long("full", 30) + &complex("dense", 10) + &nested("deep", 5);
    write(home, "code/app/src/a.rs", &fits);
    write(home, "code/app/tests/t.rs", &long("test", 90));
    let rest = "No rule is broken, no more modules need each other than at the last commit, and no key or token is in \
                a file.";
    assert_eq!(gate(), Ok(format!("Passed: none of the 3 functions has {limits}. {rest}\n")));

    write(home, "code/app/src/a.rs", &(fits.clone() + &long("long", 31)));
    let one = format!(
        "sidestack: 1 of the 4 functions has {limits}:\n- src/a.rs:33 long, 31 lines, complexity 1, cognitive 0\n"
    );
    assert_eq!(gate(), Err(one));
    write(
        home,
        "code/app/src/a.rs",
        &(fits + &long("long", 31) + &complex("tangled", 11) + &nested("deeper", 6)),
    );
    let all = format!(
        "sidestack: 3 of the 6 functions have {limits}:\n- src/a.rs:65 deeper, 1 line, complexity 7, cognitive 21\n\
         - src/a.rs:64 tangled, 1 line, complexity 11, cognitive 10\n\
         - src/a.rs:33 long, 31 lines, complexity 1, cognitive 0\n"
    );
    assert_eq!(gate(), Err(all));

    let many: String = (0..25).map(|i| long(&format!("f{i}"), 31)).collect();
    write(home, "code/app/src/a.rs", &many);
    let many = gate().unwrap_err();
    assert!(many.matches("\n- ").count() == 20 && many.ends_with("\n5 more.\n"), "{many}");
    // What can't be measured doesn't pass.
    assert!(run(home, "secret", &["gate"]).unwrap_err().contains("in none of the projects"));
}

#[test]
fn what_has_no_insights_says_why() {
    let home = home();
    let home = home.path();
    write(home, "code/other/README.md", "# Other\n");
    let why = |folder: &str, what: &[&str]| insights(home, folder, what).unwrap_err();
    // Nothing outside the user's folders is read, also not through a link.
    assert!(why("secret", &[]).contains("in none of the projects"));
    assert!(why("code/other", &["../../secret/s.rs"]).contains("in none of the projects"));
    std::os::unix::fs::symlink(home.join("secret/s.rs"), home.join("code/other/link.rs")).unwrap();
    assert!(why("code/other", &["link.rs"]).contains("in none of the projects"));
    assert!(why("code", &[]).contains("in none of the projects"), "it only holds them");

    assert!(why("code/other", &["hotspot"]).contains("The lists: size, length, "));
    assert!(why("code/other", &["src"]).contains("is a folder"));
    assert!(why("code/other", &["README.md"]).contains("README.md has no code"));
    assert!(why("code/other", &["--json"]).contains("unknown option --json"));
    assert!(why("code/other", &["size", "focus"]).contains("unknown command"));
}
