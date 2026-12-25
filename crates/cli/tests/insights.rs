//! The command on a real repository, as an agent calls it.

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// What the command prints in this folder, or why it fails.
fn insights(home: &Path, folder: &str, what: &[&str]) -> Result<String, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_sidestack"))
        .arg("insights")
        .args(what)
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
    let app = home.join("code/app");
    fs::create_dir_all(&app).unwrap();
    let git = |args: &[&str]| {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let out = Command::new("git").args(identity).args(args).current_dir(&app).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-qb", "main"]);
    for i in 0..commits {
        let small: String = (0..7).map(|n| format!("fn small{n}() {{ {i} }}\n")).collect();
        let long = format!("fn long() {{\n{}}}\n", format!("    a({i});\n").repeat(40));
        write(home, "code/app/src/a.rs", &(small + &long));
        write(home, "code/app/core/b.rs", &format!("fn b() {{ {i} }}\n"));
        git(&["add", "."]);
        git(&["commit", "-qm", &format!("fix: count to {i}")]);
    }
}

#[test]
fn a_project_shows_the_worst_of_each_list_and_one_in_full() {
    let home = home();
    let home = home.path();
    work(home, 6);
    // From any folder of the project.
    let short = insights(home, "code/app/core", &[]).unwrap();
    assert!(short.starts_with("code/app\n\nSIZE\n50 lines of code, in 2 files.\n"), "{short}");
    let hotspot = "- src/a.rs:8 long, 42 lines, complexity 1, file changed 6 times\n";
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
    assert!(file.starts_with("src/a.rs\n49 lines of code\nchanged 6 times, 235 lines replaced; "), "{file}");
    assert!(file.contains("\n1 with more than 15 lines or a complexity above 5, and 7 smaller.\n"));
    assert!(file.contains("\n- line 8: long, 42 lines, complexity 1\n") && !file.contains("small0"));
    assert!(file.contains("\nCOUPLING\n") && file.contains("\n- core/b.rs, together 6 times"), "{file}");
    for path in ["src/a.rs", home.join("code/app/src/a.rs").to_str().unwrap()] {
        assert_eq!(insights(home, "code/app/core", &[path]).as_ref(), Ok(&file), "{path}");
    }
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
