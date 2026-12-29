//! Sidestack against real files, repositories and a stand-in LLM server.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use serde_json::{Value, json};
use sidestack_core::agents::{self, Agent};
use sidestack_core::arrangement::{Arrangement, Section};
use sidestack_core::config::{Day, Provider, Reminder};
use sidestack_core::describe::{Topic, signs, timeline};
use sidestack_core::git::{Commit, Git};
use sidestack_core::insights::Insights;
use sidestack_core::map::{Map, Scope};
use sidestack_core::reminder::{self, Log};
use sidestack_core::review::{Left, Review};
use sidestack_core::river::{Kind, River};
use sidestack_core::security::download::Sources;
use sidestack_core::security::requests::{Before, Group, Requests};
use sidestack_core::security::rights::Right;
use sidestack_core::security::secrets::{Leak, Open, Place, Secrets, Why};
use sidestack_core::security::updates::Updates;
use sidestack_core::sessions::Session;
use sidestack_core::tools::Tool;
use sidestack_core::trend::{Change, Measure};
use sidestack_core::turns::State;
use sidestack_core::{
    Config, Facts, Project, Sidestack, Status, describe, docs, facts, git, insights, project,
};
use tempfile::TempDir;

struct World {
    dir: TempDir,
    sidestack: Sidestack,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_owned();
        fs::create_dir_all(home.join("Projects")).unwrap();
        let folders = ["~/Projects/personal", "~/Projects/playground", "~/Projects/techscene"];
        let config = json!({"folders": folders, "llm": {"provider": "openai"}});
        let sidestack =
            Sidestack::new(serde_json::from_value(config).unwrap(), home.clone(), home.join("data"));
        World { dir, sidestack }
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let file = self.dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    }

    /// A Claude Code transcript for `project`, one JSON value per line.
    fn claude(&self, project: &str, id: &str, lines: &[Value]) -> PathBuf {
        let cwd = self.dir.path().join("Projects").join(project);
        let cwd = cwd.to_str().unwrap();
        let folder: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let text: String = lines
            .iter()
            .map(|line| {
                let mut line = line.clone();
                line["cwd"] = json!(cwd);
                format!("{line}\n")
            })
            .collect();
        self.write(&format!(".claude/projects/{folder}/{id}.jsonl"), &text)
    }

    fn scan(&self) -> Vec<Facts> {
        self.sidestack.scan().unwrap()
    }

    fn facts(&self, key: &str) -> Facts {
        self.scan().into_iter().find(|f| f.project.key() == key).unwrap_or_else(|| panic!("no {key}"))
    }

    /// The session of a project with this id.
    fn review(&self, key: &str, id: &str) -> Review {
        let facts = self.facts(key);
        let session = facts.sessions.iter().find(|s| s.id.as_deref() == Some(id)).unwrap();
        self.sidestack.review(&facts, session).unwrap()
    }

    /// Claude Code edits a file of `project`. `lines` are those of the diff.
    fn edit(&self, project: &str, file: &str, time: &str, lines: &[&str]) -> [Value; 2] {
        let mut edit = call(time, time, "Edit", "");
        let path = self.dir.path().join("Projects").join(project).join(file);
        edit[1]["toolUseResult"] = json!({"filePath": path, "structuredPatch": [{"lines": lines}]});
        edit
    }
}

fn user(time: &str, text: &str) -> Value {
    json!({"type": "user", "timestamp": time, "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
}

fn agent(time: &str, text: &str) -> Value {
    json!({"type": "assistant", "timestamp": time, "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
}

/// An agent calls a tool of this name, and has its result at `until`.
fn call(time: &str, until: &str, name: &str, input: &str) -> [Value; 2] {
    let id = format!("{name} {time}");
    let result = json!([{"type": "tool_result", "tool_use_id": id, "content": "ok"}]);
    [
        json!({"type": "assistant", "timestamp": time, "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": id, "name": name, "input": {"text": input}}]}}),
        json!({"type": "user", "timestamp": until, "message": {"role": "user", "content": result}}),
    ]
}

fn run_git(dir: &Path, args: &[&str]) {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
    let out = Command::new("git").args(identity).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// What looks like a token to everybody, also to the check of this repository. So it is never written out.
fn token(start: &str, length: usize) -> String {
    let letters: Vec<char> = ('a'..='z').chain('A'..='Z').chain('0'..='9').collect();
    let mut seed = start.bytes().map(u64::from).sum::<u64>();
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        letters[(seed >> 33) as usize % letters.len()]
    };
    format!("{start}{}", (0..length).map(|_| next()).collect::<String>())
}

/// The kind of each secret, with where it is.
fn places(leaks: &[Leak]) -> Vec<(&str, Vec<String>)> {
    let place = |place: &Place| match place {
        Place::File { path, line } => format!("{path}:{line}"),
        Place::Commit { commit, path, is_pushed } => {
            format!("{path} in {}{}", commit.subject, if *is_pushed { ", pushed" } else { "" })
        }
        Place::Session { title, .. } => format!("session {}", title.as_deref().unwrap_or_default()),
    };
    leaks.iter().map(|leak| (leak.kind, leak.places.iter().map(place).collect())).collect()
}

#[test]
fn secrets_are_found_in_files_commits_and_sessions() {
    let world = World::new();
    let app = world.dir.path().join("Projects/personal/app");
    let write = |path: &str, text: &str| world.write(&format!("Projects/personal/app/{path}"), text);
    let commit = |subject: &str| {
        run_git(&app, &["add", "."]);
        run_git(&app, &["commit", "-qm", subject]);
    };
    let read = || -> Secrets { world.sidestack.secrets(&world.facts("personal/app")).unwrap() };
    let (github, stripe, npm) = (token("ghp_", 36), token("sk_live_", 24), token("npm_", 36));
    let claude = token("sk-ant-oat01-", 95);

    // Without git, a file for secrets is only noted. What is in it isn't a leak.
    write(".env", &format!("STRIPE_KEY={stripe}\nPORT=80\n"));
    write(".env.example", "STRIPE_KEY=your-key-here\n");
    let secrets = read();
    assert!(secrets.leaks.is_empty());
    assert_eq!(secrets.open, [Open { path: ".env".into(), values: 1, why: Why::NoGit }]);

    run_git(&app, &["init", "-qb", "main"]);
    assert_eq!(read().open[0].why, Why::NotIgnored);
    write("a b/deploy.sh", &format!("x\nexport TOKEN={github}\n"));
    write(".gitignore", ".env\nignored.txt\n");
    write("ignored.txt", &npm);
    commit("Deploy");
    write("a b/deploy.sh", "x\n");
    commit("Take it out");
    run_git(&app, &["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
    // One that is only on a branch, twice in the same file.
    run_git(&app, &["switch", "-qc", "other"]);
    write("pay.py", &format!("a = '{stripe}'\n"));
    commit("Pay");
    write("pay.py", &format!("b = 1\na = '{stripe}'\n"));
    commit("Pay again");
    run_git(&app, &["switch", "-q", "main"]);
    write("now.py", &format!("a = '{npm}'\n"));
    world.claude(
        "personal/app",
        "one",
        &[
            json!({"type": "ai-title", "aiTitle": "Log in"}),
            user("2026-01-01T10:00:00Z", "Log in"),
            agent("2026-01-01T10:01:00Z", &format!("env:\n{claude}\n")),
            agent("2026-01-01T10:02:00Z", &format!("{claude} and {npm}")),
        ],
    );
    let secrets = read();
    let expected = [
        ("GitHub token", vec!["a b/deploy.sh in Deploy, pushed".to_owned()]),
        ("Stripe key", vec!["pay.py in Pay".into()]),
        ("npm token", vec!["now.py:1".into(), "session Log in".into()]),
        ("Claude login token", vec!["session Log in".into()]),
    ];
    assert_eq!(places(&secrets.leaks), expected);
    assert!(secrets.open.is_empty(), "git ignores it now");
    assert_eq!((secrets.searched.commits, secrets.searched.sessions), (4, 1));
    let time = secrets.leaks[3].places[0].time().unwrap();
    assert_eq!(time.to_string(), "2026-01-01T10:01:00Z", "when it first was there");
    assert!(!format!("{secrets:?}").contains(&claude[20..40]), "the secret itself stays where it is");

    // What the user has revoked, and what a comment calls harmless, is off the list wherever it is.
    world.sidestack.revoke(&secrets.leaks[0].mark, true).unwrap();
    write("now.py", &format!("# Not a secret: made up\na = '{npm}'\n"));
    let secrets = read();
    assert_eq!(
        secrets.leaks.iter().map(|leak| leak.kind).collect::<Vec<_>>(),
        ["Stripe key", "Claude login token"]
    );
    assert_eq!(secrets.revoked.iter().map(|leak| leak.kind).collect::<Vec<_>>(), ["GitHub token"]);
    let stored = fs::read_to_string(world.dir.path().join("data/revoked.json")).unwrap();
    assert!(stored.len() < 30 && !stored.contains("ghp"), "{stored}");
    world.sidestack.revoke(&secrets.revoked[0].mark, false).unwrap();
    assert_eq!(read().leaks.len(), 3);
}

#[test]
fn passwords_are_found_in_what_agents_may_do() {
    let world = World::new();
    let app = world.dir.path().join("Projects/personal/app");
    let write = |path: &str, text: &str| world.write(&format!("Projects/personal/app/{path}"), text);
    let command = "PGPASSWORD=Hx7rrQ2k psql -h db.dev";
    write(".claude/settings.local.json", &format!("{{\"allow\": [\n\"Bash({command})\"]}}"));
    write("run.sh", &format!("{command}\n"));
    write("subfolder/b.env", "DB_PASSWORD=hunter2222\n");
    fs::create_dir_all(app.join(".cursor")).unwrap();
    let elsewhere = world.write("elsewhere.json", &format!("{{\"token\": \"{}\"}}", token("ghp_", 36)));
    std::os::unix::fs::symlink(elsewhere, app.join(".cursor/mcp.json")).unwrap();
    let secrets = world.sidestack.secrets(&world.facts("personal/app")).unwrap();
    assert_eq!(places(&secrets.leaks), [("Password", vec![".claude/settings.local.json:2".to_owned()])]);

    // One that is committed can't be ignored anymore.
    run_git(&app, &["init", "-qb", "main"]);
    run_git(&app, &["add", "subfolder"]);
    let secrets = world.sidestack.secrets(&world.facts("personal/app")).unwrap();
    assert_eq!(secrets.open, [Open { path: "subfolder/b.env".into(), values: 1, why: Why::Committed }]);
}

/// Stands in for the servers with the lists of known holes.
struct Holes {
    address: String,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// The paths that were asked for.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Holes {
    fn new() -> Holes {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let holes = Holes { address, files: Arc::default(), asked: Arc::default() };
        let (files, asked) = (holes.files.clone(), holes.asked.clone());
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let path = lines.next().and_then(|line| Some(line.split(' ').nth(1)?.to_owned()));
                let path = path.unwrap_or_default();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                let file = files.lock().unwrap().get(&path).cloned();
                asked.lock().unwrap().push(path);
                let status = if file.is_some() { "200 OK" } else { "404 Not Found" };
                let file = file.unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    file.len()
                );
                let _ = stream.write_all(&[head.as_bytes(), &file].concat());
            }
        });
        holes
    }

    fn sources(&self) -> Sources {
        let at = |path: &str| format!("{}/{path}", self.address);
        Sources { holes: at("osv"), exploited: at("kev"), likelihoods: at("epss") }
    }

    fn put(&self, path: &str, content: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(path.into(), content.into());
    }

    fn put_archive(&self, ecosystem: &str, records: &[Value]) {
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for record in records {
            archive
                .start_file(record["id"].as_str().unwrap(), zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(record.to_string().as_bytes()).unwrap();
        }
        self.put(&format!("/osv/{ecosystem}/all.zip"), archive.finish().unwrap().into_inner());
    }

    fn take_asked(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        asked.sort();
        asked
    }
}

/// What OSV has about a hole that is there from the first version on.
fn hole(id: &str, cve: &str, ecosystem: &str, package: &str, fixed: Option<&str>) -> Value {
    let mut events = vec![json!({"introduced": "0"})];
    events.extend(fixed.map(|fixed| json!({"fixed": fixed})));
    json!({"id": id, "modified": "2026-01-02T00:00:00Z", "aliases": [cve], "summary": format!("Bad {package}"),
           "affected": [{"package": {"ecosystem": ecosystem, "name": package},
                         "ranges": [{"type": "ECOSYSTEM", "events": events}]}]})
}

#[test]
fn updates_that_close_known_holes_are_listed_the_most_urgent_first() {
    let mut world = World::new();
    let holes = Holes::new();
    world.sidestack.sources = holes.sources();
    let lines = "rare==1.0\nlikely==1.0\nunrated==1.0\nused==1.0\nevil==1.0\nfine==2.0\n";
    world.write("Projects/personal/app/requirements.txt", lines);
    world.write("Projects/personal/app/lib/requirements-dev.txt", "likely==1.0\n");
    holes.put_archive(
        "PyPI",
        &[
            hole("GHSA-rare", "CVE-1", "PyPI", "rare", Some("1.1")),
            hole("GHSA-likely", "CVE-2", "PyPI", "likely", Some("1.1")),
            hole("PYSEC-likely", "CVE-2", "PyPI", "Likely", Some("1.1")),
            hole("GHSA-likely-too", "CVE-3", "PyPI", "likely", Some("1.3")),
            hole("GHSA-unrated", "CVE-4", "PyPI", "unrated", None),
            hole("GHSA-used", "CVE-5", "PyPI", "used", Some("2.0")),
            hole("MAL-evil", "GHSA-evil", "PyPI", "evil", None),
            hole("GHSA-fine", "CVE-6", "PyPI", "fine", Some("2.0")),
        ],
    );
    holes.put("/kev", json!({"vulnerabilities": [{"cveID": "CVE-5"}]}).to_string());
    let mut scores = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let table =
        "#model:1\ncve,epss,percentile\nCVE-1,0.002,0.1\nCVE-2,0.14,0.9\nCVE-3,0.05,0.8\nCVE-5,0.01,0.5\n";
    scores.write_all(table.as_bytes()).unwrap();
    holes.put("/epss", scores.finish().unwrap());

    // Nothing is asked for until the user says so.
    let read = |world: &World| world.sidestack.updates(&world.facts("personal/app")).unwrap();
    let before = read(&world);
    assert_eq!((before.packages, before.time, before.all.len()), (6, None, 0));
    assert!(before.is_outdated(Timestamp::now()));
    assert!(world.sidestack.refresh_lists(&before.ecosystems).is_err() && holes.take_asked().is_empty());

    world.sidestack.config.known_holes = true;
    world.sidestack.refresh_lists(&before.ecosystems).unwrap();
    assert_eq!(holes.take_asked(), ["/epss", "/kev", "/osv/PyPI/all.zip"], "only what the project needs");
    let updates = read(&world);
    assert!(updates.time.is_some() && !updates.is_outdated(Timestamp::now()));
    let lines: Vec<String> = updates
        .all
        .iter()
        .map(|update| {
            format!("{}: {}", describe::security::update(update), describe::security::holes(update))
        })
        .collect();
    let expected = [
        "evil 1.0, remove it: an attack",
        "used 1.0 → 2.0: 1 hole · in use",
        "likely 1.0 → 1.3: 2 holes · 14 %",
        "unrated 1.0, no update yet: 1 hole · not rated",
        "rare 1.0 → 1.1: 1 hole · 0.2 %",
    ];
    assert_eq!(lines, expected);
    assert_eq!(updates.all[2].package.files, ["requirements.txt", "lib/requirements-dev.txt"]);
    assert_eq!(updates.all[2].holes[0].cve.as_deref(), Some("CVE-2"));
    let words = describe::security::updates(&updates);
    let expected = "1 package is an attack: remove it, and make new keys for all that was on this computer. There are 5 \
                    known holes. 3 updates would close most of them. For 1 package, there is none so far. Attackers are \
                    known to use a hole in 1 package: begin with that one.";
    assert_eq!(words, expected);

    let sign = describe::security::urgent(&Secrets::default(), Some(&updates)).unwrap();
    assert_eq!(
        (sign.count, &*sign.words),
        (2, "1 package is an attack.\nAttackers use a hole in 1 package.")
    );
    assert_eq!(describe::security::urgent(&Secrets::default(), Some(&before)), None);

    // On the same day, the lists are good enough.
    world.sidestack.refresh_lists(&updates.ecosystems).unwrap();
    assert!(holes.take_asked().is_empty());

    // The day after, only what has changed is asked for: one hole is new, and one was taken back.
    let list = rusqlite::Connection::open(world.dir.path().join("data/known-holes.db")).unwrap();
    let another_day = || list.execute("UPDATE lists SET fetched = fetched - 90000", []).unwrap();
    another_day();
    let changed = "2026-01-03T00:00:00.123456Z,GHSA-new\n2026-01-03T00:00:00Z,GHSA-used\n2026-01-02T00:00:00Z,GHSA-rare\n";
    holes.put("/osv/PyPI/modified_id.csv", changed);
    let new = hole("GHSA-new", "CVE-7", "PyPI", "fine", Some("2.1"));
    holes.put("/osv/PyPI/GHSA-new.json", new.to_string());
    assert!(read(&world).is_outdated(Timestamp::now()));
    world.sidestack.refresh_lists(&updates.ecosystems).unwrap();
    let asked =
        ["/epss", "/kev", "/osv/PyPI/GHSA-new.json", "/osv/PyPI/GHSA-used.json", "/osv/PyPI/modified_id.csv"];
    assert_eq!(holes.take_asked(), asked);
    let names = |updates: &Updates| -> Vec<String> {
        updates.all.iter().map(|update| update.package.name.clone()).collect()
    };
    assert_eq!(names(&read(&world)), ["evil", "likely", "fine", "unrated", "rare"]);

    // Without a connection, what is there still counts.
    another_day();
    world.sidestack.sources = Sources { holes: "http://127.0.0.1:9/osv".into(), ..holes.sources() };
    let why = world.sidestack.refresh_lists(&updates.ecosystems).unwrap_err().to_string();
    assert_eq!(why, "can't get the known holes of Python packages");
    assert_eq!(names(&read(&world)).len(), 5);
}

#[test]
fn all_packages_are_listed_with_what_brings_them_and_written_as_an_sbom() {
    let world = World::new();
    let app = |path: &str, text: &str| world.write(&format!("Projects/personal/app/{path}"), text);
    app("README.md", "# App\n");
    assert!(world.sidestack.sbom(&world.facts("personal/app")).is_err(), "there is no lockfile");
    let lock = r#"{"packages": {
        "": {"dependencies": {"@a/web": "^1"}, "devDependencies": {"test": "^3"}},
        "node_modules/@a/web": {"version": "1.0.0", "license": "MIT", "dependencies": {"left": "^2"}},
        "node_modules/left": {"version": "2.0.0"},
        "node_modules/test": {"version": "3.0.0", "dev": true, "dependencies": {"left": "^2"}}}}"#;
    app("web/package-lock.json", lock);
    app("web/node_modules/left/package.json", r#"{"version": "2.0.0", "license": {"type": "WTFPL"}}"#);
    app("web/node_modules/test/package.json", r#"{"version": "2.9.0", "license": "MIT"}"#);
    app("requirements.txt", "Some_Tool==1.0+cu1\n");
    let about = "Name: some.tool\nVersion: 1.0+cu1\nLicense: See the file\n\nLicense-Expression: MIT\n";
    app(".venv/lib/python3.13/site-packages/some_tool-1.0.dist-info/METADATA", about);
    let registry = "registry+https://github.com/rust-lang/crates.io-index";
    let cargo = format!(
        "[[package]]\nname = \"own\"\nversion = \"0.1.0\"\ndependencies = [\n \"ui\",\n]\n\n[[package]]\nname = \"ui\"\nversion = \
         \"0.2.0\"\nsource = \"git+https://a.dev/me/ui?rev=1#1\"\ndependencies = [\n \"left\",\n]\n\n[[package]]\nname = \
         \"left\"\nversion = \"2.0.0\"\nsource = \"{registry}\"\n"
    );
    app("Cargo.lock", &cargo);

    let facts = world.facts("personal/app");
    let read = world.sidestack.packages(&facts).unwrap();
    let line = |at: usize| {
        let about = describe::security::about_package(&read, at);
        format!("{} {}: {about}", read.all[at].ecosystem.label(), describe::security::package(&read.all[at]))
    };
    let expected = [
        "Rust left 2.0.0: comes with ui",
        "Rust ui 0.2.0: from a.dev/me/ui",
        "npm @a/web 1.0.0: MIT",
        "npm left 2.0.0: WTFPL, comes with @a/web and test",
        "npm test 3.0.0: ",
        "Python some-tool 1.0+cu1: See the file",
    ];
    assert_eq!((0..read.all.len()).map(line).collect::<Vec<_>>(), expected);
    assert_eq!((&read.brings[..], read.with_all_it_needs(4)), (&[0, 1, 1, 0, 1, 0][..], vec![3]));
    let words = "6 packages: 2 Rust, 3 npm and 1 Python. The project itself asks for 4 of them, and those bring the others. 1 is \
                 only there for development.";
    assert_eq!(describe::security::packages(&read), words);
    let licenses = "Licenses: 1 MIT, 1 See the file, 1 WTFPL, 3 not known.";
    assert_eq!(describe::security::licenses(&read), licenses);
    assert_eq!(describe::security::package_page(&read.all[1]), "https://a.dev/me/ui");

    let sbom: Value = serde_json::from_str(&world.sidestack.sbom(&facts).unwrap()).unwrap();
    assert_eq!((&sbom["bomFormat"], &sbom["specVersion"]), (&json!("CycloneDX"), &json!("1.6")));
    assert_eq!(sbom["metadata"]["component"]["name"], "app");
    let part = |at: usize, key: &str| sbom["components"][at][key].clone();
    let ui = "pkg:cargo/ui@0.2.0?vcs_url=git%2Bhttps:%2F%2Fa.dev%2Fme%2Fui%3Frev%3D1%231";
    assert_eq!((part(1, "purl"), part(5, "purl")), (json!(ui), json!("pkg:pypi/some-tool@1.0%2Bcu1")));
    assert_eq!((part(2, "group"), part(2, "name")), (json!("@a"), json!("web")));
    assert_eq!((part(2, "scope"), part(4, "scope")), (json!("required"), json!("excluded")));
    assert_eq!(part(2, "licenses"), json!([{"expression": "MIT"}]));
    assert_eq!(part(5, "licenses"), json!([{"license": {"name": "See the file"}}]));
    let web = "pkg:npm/%40a/web@1.0.0";
    let test = "pkg:npm/test@3.0.0";
    let expected = json!([
        {"ref": "project", "dependsOn": [ui, web, test, "pkg:pypi/some-tool@1.0%2Bcu1"]},
        {"ref": ui, "dependsOn": ["pkg:cargo/left@2.0.0"]},
        {"ref": web, "dependsOn": ["pkg:npm/left@2.0.0"]},
        {"ref": test, "dependsOn": ["pkg:npm/left@2.0.0"]},
    ]);
    assert_eq!(sbom["dependencies"], expected);

    // The lists of known holes have nothing about what comes from a repository.
    assert_eq!(world.sidestack.updates(&facts).unwrap().packages, 5);
}

#[test]
fn licenses_of_rust_and_go_packages_are_only_read_when_the_user_allows_it() {
    let mut world = World::new();
    let registry = "registry+https://github.com/rust-lang/crates.io-index";
    let git = "git+https://a.dev/me/ui?rev=abcdef0#abcdef0123456789";
    let packages = [
        ("left", "1.0.0", registry),
        // No program writes such a name, but a lockfile can come from anybody.
        ("../../../../Projects/work/client", "1.0.0", registry),
        ("linked", "1.0.0", registry),
        ("ui", "0.2.0", git),
        ("ui-parts", "0.2.0", git),
        ("windows", "1.0.0", registry),
    ];
    let lock = packages.map(|(name, version, source)| {
        format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{source}\"\n\n")
    });
    world.write("Projects/personal/app/Cargo.lock", &lock.concat());
    let modules = "module a.dev/app\n\nrequire (\n\tgithub.com/Burnt/toml v1.4.0\n\ta.dev/own v0.1.0\n)\n";
    world.write("Projects/personal/app/go.mod", modules);

    let crates = ".cargo/registry/src/index.crates.io-1";
    let manifest = |license: &str| format!("[package]\nname = \"x\"\nlicense = \"{license}\"\n");
    world.write(&format!("{crates}/left-1.0.0/Cargo.toml"), &manifest("MIT/Apache-2.0"));
    let secret = world.write("Projects/work/client-1.0.0/Cargo.toml", &manifest("Client"));
    fs::create_dir_all(world.dir.path().join(crates).join("linked-1.0.0")).unwrap();
    let link = world.dir.path().join(crates).join("linked-1.0.0/Cargo.toml");
    std::os::unix::fs::symlink(secret, link).unwrap();
    let checkout = ".cargo/git/checkouts/ui-1/abcdef0";
    world.write(&format!("{checkout}/Cargo.toml"), "[workspace.package]\nlicense = \"MPL-2.0\"\n");
    let shared = "[package]\nname = \"ui\"\nlicense.workspace = true\n";
    world.write(&format!("{checkout}/crates/ui/Cargo.toml"), shared);
    let own = "[package]\nname = \"ui-parts\"\nlicense = \"ISC\"\n";
    world.write(&format!("{checkout}/crates/ui/parts/Cargo.toml"), own);
    // The same repository at another commit.
    world.write(".cargo/git/checkouts/ui-1/1234567/Cargo.toml", &manifest("Old").replace("\"x\"", "\"ui\""));
    let toml = "go/pkg/mod/github.com/!burnt/toml@v1.4.0";
    world.write(&format!("{toml}/COPYING.md"), "Apache License\nVersion 2.0, January 2004\n");
    world.write(&format!("{toml}/LICENSE-3RD-PARTY"), "Mozilla Public License Version 2.0\n");

    let licenses = |world: &World| -> Vec<(String, Option<String>)> {
        let read = world.sidestack.packages(&world.facts("personal/app")).unwrap();
        // Go itself is only there when it is installed.
        let all = read.all.into_iter().filter(|package| package.name != "stdlib");
        all.map(|package| (package.name, package.license)).collect()
    };
    assert!(licenses(&world).iter().all(|(_, license)| license.is_none()));

    world.sidestack.config.package_folders = true;
    let read = licenses(&world);
    let known: Vec<(&str, &str)> =
        read.iter().filter_map(|(name, license)| Some((name.as_str(), license.as_deref()?))).collect();
    let expected = [
        ("left", "Apache-2.0 OR MIT"),
        ("ui", "MPL-2.0"),
        ("ui-parts", "ISC"),
        ("github.com/Burnt/toml", "Apache-2.0"),
    ];
    assert_eq!((read.len(), known), (8, expected.to_vec()));
}

#[test]
fn workflows_and_agents_that_may_do_a_lot_are_listed() {
    let world = World::new();
    let rights = || -> (Option<String>, Vec<String>) {
        let read = world.sidestack.rights(&world.facts("personal/app")).unwrap();
        let line =
            |right: &Right| format!("{}:{}: {}", right.path, right.line, describe::security::right(right));
        (describe::security::rights(&read), read.iter().map(line).collect())
    };
    let open = "on: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n";
    // GitHub only looks at the top.
    world.write("Projects/personal/app/web/.github/workflows/test.yml", open);
    world.write("Projects/personal/app/.github/dependabot.yml", open);
    world.write("Projects/personal/app/.github/workflows/safe.yml", &format!("permissions: {{}}\n{open}"));
    world.write("other.json", r#"{"permissions": {"allow": ["Bash"]}}"#);
    fs::create_dir_all(world.dir.path().join("Projects/personal/app/.claude")).unwrap();
    let link = world.dir.path().join("Projects/personal/app/.claude/settings.json");
    std::os::unix::fs::symlink(world.dir.path().join("other.json"), link).unwrap();
    assert_eq!(rights(), (None, vec![]));

    world.write("Projects/personal/app/.github/workflows/test.yaml", open);
    world
        .write("Projects/personal/app/.github/workflows/all.yml", &format!("permissions: write-all\n{open}"));
    let settings = "{\"permissions\": {\"allow\": [\n  \"Bash(git status)\",\n  \"Bash(python3:*)\",\n  \"Bash(rm *)\"\n]}}";
    world.write("Projects/personal/app/.claude/settings.local.json", settings);
    let (words, lines) = rights();
    let expected = "1 workflow doesn't say what it may do. 1 workflow may change everything in the repository. 2 rules let \
                    agents do a lot without asking.";
    assert_eq!(words.as_deref(), Some(expected));
    let expected = [
        ".github/workflows/all.yml:1: may change everything in the repository",
        ".github/workflows/test.yaml:3: doesn't say what it may do",
        ".claude/settings.local.json:3: Bash(python3:*): any code",
        ".claude/settings.local.json:4: Bash(rm *): any file, to delete it",
    ];
    assert_eq!(lines, expected);
}

#[test]
fn requests_are_told_apart_by_what_runs_before_them() {
    let world = World::new();
    world.write("Projects/personal/app/go.mod", "module example.org/app\n");
    let go = r#"package app

func Run() {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /login", login)
	mux.Handle("GET /orders", signedIn(http.HandlerFunc(list)))
	mux.Handle("POST /orders", signedIn(http.HandlerFunc(create)))
	mux.HandleFunc("DELETE /orders", remove)
	http.ListenAndServe(":80", logged(mux))
}

// logged writes a line for each request.
func logged(next http.Handler) http.Handler { return next }

func signedIn(next http.Handler) http.Handler { return next }

func login(w http.ResponseWriter, r *http.Request)  {}
func list(w http.ResponseWriter, r *http.Request)   { db.Query("SELECT * FROM orders") }
func create(w http.ResponseWriter, r *http.Request) { db.Exec("INSERT INTO orders (id) VALUES (1)") }
func remove(w http.ResponseWriter, r *http.Request) { db.Exec("DELETE FROM orders") }
"#;
    world.write("Projects/personal/app/app.go", go);
    world.write("Projects/personal/app/schema.sql", "CREATE TABLE orders (id int);\n");
    let read = world.sidestack.requests(&world.facts("personal/app")).unwrap();
    let logged = Before {
        name: "logged".into(),
        about: "Writes a line for each request.".into(),
        place: Some(("app.go".into(), 13)),
    };
    assert_eq!(read.common, [logged]);
    let words = |read: &Requests| -> Vec<String> {
        let names =
            |group: &Group| group.requests.iter().map(|one| one.name.as_str()).collect::<Vec<_>>().join(", ");
        let about = |group: &Group| {
            [describe::security::before(group, read), describe::security::group(group)].join(", ")
        };
        read.groups.iter().map(|group| format!("{}: {}", about(group), names(group))).collect()
    };
    let expected = [
        "Nothing else before, 2 requests · 1 changes data: DELETE /orders, GET /login",
        "signedIn, 2 requests · 1 changes data: POST /orders, GET /orders",
    ];
    assert_eq!(words(&read), expected);
    assert_eq!(read.groups[0].requests[0].place, ("app.go".into(), 20));
    let all = "logged runs before all of the 4 requests. What comes after that differs.";
    assert_eq!(describe::security::requests(&read), all);

    // Two files with a check of the same name, and one check from a library.
    let python = "@app.get('/a')\n@check\ndef a(): ...\n\n@app.get('/b')\ndef b(): ...\n\ndef check(f):\n    return f\n";
    world.write("Projects/playground/tool/one.py", python);
    world.write(
        "Projects/playground/tool/two.py",
        "@app.get('/c')\n@check\ndef c(): ...\n\n@app.get('/d')\n@other\ndef d(): ...\n",
    );
    world.write("Projects/playground/tool/check.py", "def check(f):\n    return f\n");
    world.write("Projects/playground/tool/main.py", "app.add_middleware(CORSMiddleware)\n");
    let read = world.sidestack.requests(&world.facts("playground/tool")).unwrap();
    let expected = [
        "Nothing before, 1 request: GET /b",
        "check in one.py, 1 request: GET /a",
        "check in check.py, 1 request: GET /c",
        "other, 1 request: GET /d",
    ];
    assert_eq!(words(&read), expected);
    assert_eq!(read.groups[3].before[0].place, None);
    let all = "Nothing was found that runs before 1 of the 4 requests.";
    assert_eq!(describe::security::requests(&read), all);
    assert_eq!(read.shared, ["CORSMiddleware"]);

    // A project without any.
    world.write("Projects/playground/tool/one.py", "");
    world.write("Projects/playground/tool/two.py", "");
    let read = world.sidestack.requests(&world.facts("playground/tool")).unwrap();
    assert!(read.groups.is_empty() && read.shared.is_empty());
}

#[test]
fn a_package_is_found_in_all_projects_and_the_project_of_somebody_else_is_known() {
    let world = World::new();
    let lock = r#"{"packages": {"node_modules/axios": {"version": "1.2.3"}, "node_modules/b/node_modules/axios": {"version": "0.9.0"}}}"#;
    world.write("Projects/personal/app/web/package-lock.json", lock);
    world.write("Projects/personal/app/node_modules/x/package-lock.json", lock);
    world.write("Projects/playground/tool/yarn.lock", "axios@^1:\n  version \"1.2.3\"\n");
    world.write("Projects/work/client/yarn.lock", "axios@^1:\n  version \"1.2.3\"\n");
    let found = world.sidestack.uses("Axios").unwrap();
    let found: Vec<String> = found
        .iter()
        .map(|(project, package)| {
            format!("{} {} {}", project.key(), package.version, package.files.join(" "))
        })
        .collect();
    let expected = [
        "personal/app 0.9.0 web/package-lock.json",
        "personal/app 1.2.3 web/package-lock.json",
        "playground/tool 1.2.3 yarn.lock",
    ];
    assert_eq!(found, expected);
    assert!(world.sidestack.uses("axio").unwrap().is_empty());

    let app = world.dir.path().join("Projects/personal/app");
    run_git(&app, &["init", "-qb", "main"]);
    run_git(&app, &["config", "user.email", "me@example.com"]);
    assert!(git::has_own_commits(&app).unwrap(), "there are none yet");
    run_git(&app, &["add", "web"]);
    run_git(&app, &["commit", "-qm", "Theirs"]);
    assert!(!git::has_own_commits(&app).unwrap());
    let mine = ["commit", "-q", "--allow-empty", "-m", "Mine", "--author", "Me <ME@example.com>"];
    run_git(&app, &mine);
    assert!(git::has_own_commits(&app).unwrap());
}

#[test]
fn only_visible_folders_in_the_groups_are_projects() {
    let world = World::new();
    for file in
        ["personal/zeta/a", "personal/Alpha/a", "personal/.hidden/a", "work/client/a", "personal/file"]
    {
        world.write(&format!("Projects/{file}"), "");
    }
    let mut keys: Vec<String> = world.scan().iter().map(|f| f.project.key()).collect();
    keys.sort();
    assert_eq!(keys, ["personal/Alpha", "personal/zeta"]);
}

#[test]
fn projects_can_be_anywhere_the_user_says() {
    let mut world = World::new();
    for file in ["code/apps/one/a", "code/tool/a", "old/apps/two/a", "code/my/app/a", "code/my-app/a"] {
        world.write(file, "a");
    }
    world.sidestack.config.folders = vec!["~/code/apps".into(), "~/old/apps".into(), "~/nowhere".into()];
    world.sidestack.config.projects =
        vec!["~/code/tool".into(), "~/code/my-app".into(), "~/code/gone".into()];
    let home = world.dir.path().to_owned();
    let session = |world: &World, path: &str| {
        let folder: String =
            home.join(path).to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let line = |role: &str| {
            json!({"type": role, "timestamp": "2026-01-02T10:00:00Z", "cwd": home.join(path),
                   "message": {"role": role, "content": format!("About {path}")}})
        };
        let text = format!("{}\n{}\n", line("user"), line("assistant"));
        world.write(&format!(".claude/projects/{folder}/{}.jsonl", path.replace('/', "_")), &text);
    };
    for path in ["code/tool", "code/my-app", "code/my/app", "code/gone/src", "code/other"] {
        session(&world, path);
    }
    // Each project with the folders its sessions ran in.
    let shown = |world: &World| -> Vec<(String, Vec<PathBuf>)> {
        let mut all: Vec<_> = world
            .scan()
            .into_iter()
            .map(|f| (f.project.key(), f.sessions.into_iter().map(|s| s.cwd).collect()))
            .collect();
        all.sort();
        all
    };
    let about = |path: &str| vec![home.join(path)];
    assert_eq!(
        shown(&world),
        [
            ("apps/one".into(), vec![]),
            ("code/gone".into(), about("code/gone/src")),
            ("code/my-app".into(), about("code/my-app")),
            ("code/tool".into(), about("code/tool")),
            ("old/apps/two".into(), vec![]),
        ],
    );
    // `my/app` looks like `my-app`, so its session was opened and dropped before. Now it is wanted.
    world.sidestack.config.folders = vec!["~/code/my".into()];
    world.sidestack.config.projects = vec!["~/code/my-app".into()];
    let both = [("code/my-app".into(), about("code/my-app")), ("my/app".into(), about("code/my/app"))];
    assert_eq!(shown(&world), both);

    for (folders, projects, why) in [
        (vec!["~/code", "~/code/"], vec![], "already there"),
        (vec!["~/code"], vec!["~/code/tool"], "~/code/tool is inside ~/code"),
        (vec!["~/code/apps", "~/code"], vec![], "Remove it first"),
        (vec!["code"], vec![], "name a folder"),
        (vec!["/"], vec![], "name a folder"),
    ] {
        world.sidestack.config.folders = folders.into_iter().map(String::from).collect();
        world.sidestack.config.projects = projects.into_iter().map(String::from).collect();
        let error = world.sidestack.scan().unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn a_new_project_is_an_empty_folder_and_shows_up_wherever_it_is() {
    let world = World::new();
    let home = world.dir.path();
    let file = world.write("Projects/personal/app/a.txt", "a");
    world.write(".config/sidestack/config.json", r#"{"folders": ["~/Projects/personal"]}"#);
    let personal = home.join("Projects/personal");
    let (same, key) = world.sidestack.create_project(&personal, " my idea ").unwrap();
    assert_eq!((key.as_str(), same.config.projects.len()), ("personal/my idea", 0));
    assert_eq!(world.facts("personal/my idea").status, Status::Empty);

    fs::create_dir_all(home.join("elsewhere")).unwrap();
    let (changed, key) = world.sidestack.create_project(&home.join("elsewhere"), "tool").unwrap();
    assert_eq!(
        (key.as_str(), &changed.config.projects[..]),
        ("elsewhere/tool", &["~/elsewhere/tool".to_owned()][..])
    );
    assert!(changed.scan().unwrap().iter().any(|f| f.project.key() == key));

    for (place, name, why) in [
        (&personal, "app", "app already exists"),
        (&personal, "a/b", "can't start with"),
        (&personal, "..", "can't start with"),
        (&personal, " ", "can't start with"),
        (&personal.join("app"), "sub", "in the project app"),
        (&home.join("nowhere"), "x", "Can't create"),
    ] {
        let error = changed.create_project(place, name).err().unwrap().to_string();
        assert!(error.contains(why), "{name}: {error}");
    }
    assert_eq!(fs::read_to_string(file).unwrap(), "a");
    // The folder goes again when the config can't be changed.
    world.write(".config/sidestack/config.json", "{ not json");
    assert!(changed.create_project(&home.join("elsewhere"), "other").is_err());
    assert!(!home.join("elsewhere/other").exists() && home.join("elsewhere/tool").exists());
}

#[test]
fn the_users_groups_come_first_and_the_rest_is_listed_by_folder() {
    let world = World::new();
    for project in ["personal/a", "personal/b", "playground/c", "playground/d"] {
        world.write(&format!("Projects/{project}/file"), "");
    }
    let all = world.scan();
    let sections = |arrangement: &Arrangement| -> Vec<String> {
        let sections = arrangement.sections(&all).into_iter().map(|(section, projects)| {
            let mut names: Vec<&str> = projects.iter().map(|f| f.project.name.as_str()).collect();
            names.sort();
            format!("{}: {}", section.title(), names.join(" "))
        });
        sections.collect()
    };
    let mut arrangement = Arrangement::load(world.sidestack.data()).unwrap();
    assert_eq!(sections(&arrangement), ["personal: a b", "playground: c d"]);
    arrangement.put("personal/a", Some("Work"));
    arrangement.put("playground/c", Some("Work"));
    arrangement.put("personal/gone", Some("Work"));
    arrangement.add("Later");
    assert_eq!(sections(&arrangement), ["Work: a c", "Later: ", "personal: b", "playground: d"]);

    arrangement.put("personal/a", Some("Later"));
    arrangement.put("playground/c", None);
    arrangement.shift("Later", true);
    arrangement.shift("Later", true);
    arrangement.rename("Later", "Soon").unwrap();
    assert!(arrangement.rename("Soon", "Work").is_err());
    let (group, folder) = (Section::Group("Soon".into()), Section::Folder("personal".into()));
    arrangement.toggle(&group);
    arrangement.toggle(&folder);
    arrangement.save(world.sidestack.data()).unwrap();
    let mut arrangement = Arrangement::load(world.sidestack.data()).unwrap();
    assert_eq!(sections(&arrangement), ["Soon: a", "Work: ", "personal: b", "playground: c d"]);
    assert!(arrangement.is_closed(&group) && arrangement.is_closed(&folder));
    assert_eq!(
        (arrangement.group_of("personal/a"), arrangement.group_of("personal/b")),
        (Some("Soon"), None)
    );
    arrangement.remove("Soon");
    assert_eq!(sections(&arrangement), ["Work: ", "personal: a b", "playground: c d"]);
}

#[test]
fn a_shared_name_must_be_qualified() {
    let project = |group: &str| Project { group: group.into(), name: "Twin".into(), path: PathBuf::new() };
    let all = [project("a"), project("b")];
    let error = project::find(&all, "twin", |p| p).unwrap_err().to_string();
    assert!(error.contains("a/Twin or b/Twin"), "{error}");
    assert_eq!(project::find(&all, "B/twin", |p| p).unwrap().group, "b");
    assert!(project::find(&all, "nope", |p| p).is_err());
}

#[test]
fn status_follows_the_days_since_the_last_activity() {
    let now = Timestamp::now();
    let status = |days: i64| facts::status(now - SignedDuration::from_hours(days * 24), now);
    assert_eq!(status(13), Status::Active);
    assert_eq!([status(14), status(60)], [Status::Cooling; 2]);
    assert_eq!(status(61), Status::Dormant);
}

#[test]
fn git_facts_cover_new_repositories_renames_and_unpushed_commits() {
    let world = World::new();
    let file = world.write("Projects/personal/app/old name.txt", "some content\n");
    let dir = file.parent().unwrap();
    assert!(git::look(dir).unwrap().is_none());
    let read = || git::read(dir, &git::look(dir).unwrap().unwrap()).unwrap();

    run_git(dir, &["init", "-q", "-b", "main"]);
    let git = read();
    assert_eq!((git.branch.as_deref(), git.changed.len(), git.commits.len()), (Some("main"), 1, 0));

    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-qm", "First"]);
    let git = read();
    assert_eq!((git.has_remote, git.commits[0].subject.as_str()), (false, "First"));

    let remote = world.dir.path().join("remote.git");
    run_git(dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    run_git(dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
    run_git(dir, &["push", "-qu", "origin", "main"]);
    run_git(dir, &["checkout", "-qb", "side"]);
    run_git(dir, &["commit", "-qm", "Second", "--allow-empty"]);
    run_git(dir, &["checkout", "-q", "main"]);
    run_git(dir, &["mv", "old name.txt", "new name.txt"]);
    let git = read();
    assert_eq!((git.has_remote, git.unpushed, git.ahead, git.branches), (true, 1, 0, 2));
    assert_eq!(git.changed, [PathBuf::from("new name.txt")]);
}

#[test]
fn a_project_has_signs_only_for_what_there_is_to_tell() {
    let world = World::new();
    let file = world.write("Projects/personal/app/a.txt", "a");
    let dir = file.parent().unwrap();
    let signs = || -> Vec<(Topic, usize, String)> {
        signs(&world.facts("personal/app")).into_iter().map(|s| (s.about, s.count, s.words)).collect()
    };
    assert_eq!(signs(), [(Topic::NoGit, 0, "Not under git.".into())]);

    run_git(dir, &["init", "-qb", "main"]);
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-qm", "First"]);
    let alone = "On main, nothing uncommitted, no remote.".to_owned();
    assert_eq!(signs(), [(Topic::Repository, 0, alone), (Topic::NoRemote, 0, "No remote.".into())]);

    let remote = world.dir.path().join("remote.git");
    run_git(dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    run_git(dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
    run_git(dir, &["push", "-qu", "origin", "main"]);
    let pushed = "On main, nothing uncommitted, everything pushed as of the last fetch.".to_owned();
    assert_eq!(signs(), [(Topic::Repository, 0, pushed)]);

    // One commit only on the remote, one only here, one change put aside and one not.
    run_git(dir, &["commit", "-qm", "Theirs", "--allow-empty"]);
    run_git(dir, &["push", "-q"]);
    run_git(dir, &["reset", "-q", "--hard", "HEAD~1"]);
    run_git(dir, &["commit", "-qm", "Ours", "--allow-empty"]);
    fs::write(&file, "b").unwrap();
    run_git(dir, &["stash", "-q"]);
    fs::write(&file, "c").unwrap();
    let all = "On main, 1 changed file, 1 stashed, 1 commit not on a remote as of the last fetch, \
               1 behind origin/main.";
    assert_eq!(
        signs(),
        [
            (Topic::Repository, 0, all.into()),
            (Topic::Changed, 1, "1 changed file.".into()),
            (Topic::Stashed, 1, "1 stashed.".into()),
            (Topic::Behind, 1, "1 behind origin/main.".into()),
            (Topic::Unpushed, 1, "1 commit not on a remote as of the last fetch.".into()),
        ],
    );
}

#[test]
fn work_is_at_risk_when_it_is_recent_and_only_here() {
    let world = World::new();
    let file = world.write("Projects/personal/app/a.txt", "a");
    let dir = file.parent().unwrap();
    assert!(world.facts("personal/app").work_at_risk());
    let remote = world.dir.path().join("remote.git");
    run_git(dir, &["init", "-qb", "main"]);
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-qm", "First"]);
    assert!(world.facts("personal/app").work_at_risk());
    run_git(dir, &["init", "-q", "--bare", remote.to_str().unwrap()]);
    run_git(dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
    run_git(dir, &["push", "-qu", "origin", "main"]);
    assert!(!world.facts("personal/app").work_at_risk());

    let old = world.write("Projects/personal/old/a.txt", "a");
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(90 * 86_400);
    fs::File::options().write(true).open(old).unwrap().set_modified(then).unwrap();
    assert!(!world.facts("personal/old").work_at_risk());
}

#[test]
fn reading_a_repository_leaves_its_index_alone() {
    let world = World::new();
    let file = world.write("Projects/personal/app/a.rs", "fn a() {}");
    let dir = file.parent().unwrap();
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["add", "."]);
    run_git(dir, &["commit", "-qm", "First"]);
    // A newer time with the same content makes a plain `git status` or `git diff` rewrite the index.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
    let before = fs::read(dir.join(".git/index")).unwrap();
    git::read(dir, &git::look(dir).unwrap().unwrap()).unwrap();
    assert_eq!(git::patches(dir, Timestamp::UNIX_EPOCH).unwrap().0, "");
    assert_eq!(fs::read(dir.join(".git/index")).unwrap(), before);
}

#[test]
fn a_trend_goes_through_the_versions_of_the_main_branch() {
    let world = World::new();
    let dir = world.dir.path().join("Projects/personal/app");
    let write = |name: &str, lines: usize| {
        let text = format!("fn f() {{\n{}}}\n", "    a();\n".repeat(lines - 2));
        world.write(&format!("Projects/personal/app/{name}"), &text)
    };
    let commit = || {
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-qm", "Work"]);
    };
    let read = |known| world.sidestack.insights(&world.facts("personal/app"), known).unwrap();
    let past = |insights: &Insights, measure| {
        insights.trend(measure).map(|trend| trend.past.iter().map(|(_, value)| *value).collect::<Vec<_>>())
    };

    write("ä.rs", 40);
    // None of these count, now or then.
    write("tests/t.rs", 90);
    write("vendor/v.rs", 90);
    std::os::unix::fs::symlink(dir.join("ä.rs"), dir.join("link.rs")).unwrap();
    fs::write(dir.join("e.rs"), b"fn e() {} // \xff\n").unwrap();
    run_git(&dir, &["init", "-qb", "main"]);
    commit();
    world.write("Projects/personal/app/README.md", "# App");
    commit();
    write("b.rs", 10);
    commit();
    // What was only on a branch was no version.
    run_git(&dir, &["checkout", "-qb", "work"]);
    write("c.rs", 100);
    commit();
    write("c.rs", 20);
    commit();
    run_git(&dir, &["checkout", "-q", "main"]);
    run_git(&dir, &["merge", "-q", "--no-ff", "-m", "Merge", "work"]);
    write("ä.rs", 10);
    commit();
    let few = read(None);
    assert_eq!(past(&few, Measure::Lines), None, "after 4 commits with code");

    write("d.rs", 5);
    commit();
    // Not committed, so only the code as it is now has it.
    write("d.rs", 6);
    let insights = read(Some(&few.earlier));
    assert_eq!(past(&insights, Measure::Lines), Some(vec![40.0, 50.0, 70.0, 40.0]));
    assert_eq!(past(&insights, Measure::Long), Some(vec![1.0, 0.8, 40.0 / 70.0, 0.0]));
    let trend = insights.trend(Measure::Long).unwrap();
    assert_eq!((trend.now, trend.change()), (0.0, Change::Better));
    assert_eq!(insights.trend(Measure::Lines).unwrap().now, 46.0);
    assert_eq!(read(Some(&insights.earlier)).earlier, insights.earlier);

    // Next to that much, all but one version are too small to say anything.
    write("large.rs", 280);
    assert_eq!(past(&read(None), Measure::Lines), None);
}

#[test]
fn modules_have_a_trend_with_the_packages_of_the_time() {
    let world = World::new();
    let dir = world.dir.path().join("Projects/personal/app");
    let write = |name: &str, text: &str| world.write(&format!("Projects/personal/app/{name}"), text);
    let commit = || {
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-qm", "Work"]);
    };
    write("old/Cargo.toml", "[package]\nname = \"old\"\n");
    write("old/src/lib.rs", "mod a;\nmod b;\nmod c;\nmod d;\n");
    write("old/src/a.rs", "use old::b::B;\nuse crate::b::B;\n");
    ["b", "c", "d"].iter().for_each(|name| _ = write(&format!("old/src/{name}.rs"), "fn f() {}\n"));
    run_git(&dir, &["init", "-qb", "main"]);
    commit();
    write("old/src/b.rs", "use crate::a::A;\n");
    commit();
    run_git(&dir, &["mv", "old", "new"]);
    write("new/Cargo.toml", "[package]\nname = \"new\"\n");
    write("new/src/a.rs", "use new::b::B;\n");
    commit();
    write("new/src/e.rs", "fn e() {}\n");
    commit();
    write("new/src/e.rs", "use new::d;\n");
    commit();

    let insights = world.sidestack.insights(&world.facts("personal/app"), None).unwrap();
    let values = |measure| {
        let trend = insights.trend(measure)?;
        Some((trend.past.iter().map(|(_, value)| *value).collect::<Vec<_>>(), trend.now))
    };
    assert_eq!(values(Measure::Looped), Some((vec![0.0, 0.5, 0.5, 0.4], 0.4)));
    // Four modules are too few to say how much they use each other.
    assert_eq!(values(Measure::Linked), None);
    let now = &insights.now.shape;
    assert_eq!((now.links, now.reached, now.reachable), (3, 2 + 2 + 1 + 2 + 1, 25));
}

#[test]
fn insights_come_from_the_projects_own_code_and_its_commits() {
    let world = World::new();
    let dir = world.dir.path().join("Projects/personal/app");
    let long = |mark: &str| {
        let lines = format!("    a({mark});\n").repeat(40);
        format!("fn long() {{\n    if a {{ if b {{ if c {{\n{lines}    }} }} }}\n}}\n")
    };
    world.write("Projects/personal/app/ä b.rs", &long("0"));
    world.write("Projects/personal/app/vendor/c.rs", "fn c() {}\n");
    world.write("Projects/personal/app/tests/d.rs", "fn d() {}\n");
    world.write("Projects/personal/app/data.py", &format!("# {}\n", "x".repeat(2 << 20)));
    fs::write(dir.join("e.rs"), b"fn e() {} // \xff\n").unwrap();
    let outside = world.write("secret.rs", "fn secret() {}\n");
    std::os::unix::fs::symlink(outside, dir.join("link.rs")).unwrap();
    let read = || world.sidestack.insights(&world.facts("personal/app"), None).unwrap();

    let without_git = read();
    assert_eq!((without_git.files, without_git.now.lines, without_git.tests), (2, 44, 1));
    assert!(without_git.history.is_none());
    run_git(&dir, &["init", "-qb", "main"]);
    assert!(read().history.is_none(), "there is no commit yet");

    // Settings that change what git prints.
    run_git(&dir, &["config", "diff.renames", "false"]);
    run_git(&dir, &["config", "log.showSignature", "true"]);
    let commit = |subject: &str| {
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-qm", subject]);
    };
    commit("First");
    for i in 1..=3 {
        world.write("Projects/personal/app/ä b.rs", &long(&i.to_string()));
        commit("Fix the count");
    }
    fs::create_dir(dir.join("src")).unwrap();
    run_git(&dir, &["mv", "ä b.rs", "src/b.rs"]);
    commit("Move it");
    let insights = read();
    assert_eq!((insights.files, insights.now.lines, insights.tests), (2, 44, 1));
    assert_eq!(insights.now.lengths, [0, 0, 44, 0]);
    assert_eq!((insights.now.cognitive, insights.ignored), ([0, 44, 0, 0], Some(vec![])));
    let history = insights.history.unwrap();
    assert_eq!((history.commits, history.fixes, history.spans.len()), (5, 3, 1));
    let [(place, changes)] = &history.hotspots[..] else { panic!("{:?}", history.hotspots) };
    assert_eq!(
        (&*place.path, &*place.function.name, *changes),
        ("src/b.rs", "long", 3),
        "not when it was written or moved"
    );
    let [file] = &history.rewritten[..] else { panic!("{:?}", history.rewritten) };
    assert_eq!((file.replaced, file.length), (120, 44));
    let [(path, fixes)] = &history.fixed[..] else { panic!("{:?}", history.fixed) };
    assert_eq!((&**path, fixes.len()), ("src/b.rs", 3));

    // A later commit that has nothing to do with code doesn't hide the rest.
    world.write("Projects/personal/app/README.md", "# App");
    commit("Describe it");
    run_git(&dir, &["commit", "-qm", "Nothing", "--allow-empty"]);
    assert_eq!(read().history.unwrap().commits, 5);
}

#[test]
fn a_map_follows_a_command_through_its_parts() {
    let world = World::new();
    let write = |name: &str, text: &str| world.write(&format!("Projects/personal/app/{name}"), text);
    write("Cargo.toml", "[package]\nname = \"shop\"\n");
    let main = "mod order;\nmod store;\n\nfn main() {\n    match std::env::args().nth(1).as_deref() {\n        Some(\"buy\") => order::buy(),\n        Some(\"list\") => store::list(),\n        _ => {}\n    }\n}\n";
    write("src/main.rs", main);
    write(
        "src/order.rs",
        "/// Takes an order.\npub fn buy() {\n    check();\n    crate::store::save();\n}\nfn check() {}\n",
    );
    let store = "pub fn list() {}\npub fn save() {\n    std::fs::write(\"x\", \"INSERT INTO orders\");\n}\n";
    write("src/store.rs", store);
    write("schema.sql", "create table orders (id int);\n");

    let map = world.sidestack.map(&world.facts("personal/app")).unwrap();
    let picture = map.picture(&Scope::All);
    let names: Vec<&str> = map.calls.flows.ways.iter().map(|way| &*way.name).collect();
    assert_eq!(names, ["shop buy", "shop list"]);
    assert_eq!(describe::flows::outcome(&map.calls.outcomes[0]), "changes orders, writes files");
    let (flow, passed) = map.follow(&map.calls.flows.ways[0], Some(&picture), false);
    let steps: Vec<(&str, String)> = flow
        .steps
        .iter()
        .map(|step| (&*passed.parts[step.part].name, describe::flows::step(&map, step)))
        .collect();
    let expected = [("main.rs", ""), ("order", "+1 inside"), ("store", "changes orders, writes files")];
    assert_eq!(steps, expected.map(|(part, words)| (part, words.to_owned())));
    let links = (passed.arrows.len(), &passed.groups);
    assert_eq!(links, (2, &vec![vec![0], vec![1], vec![2]]));
    let far = describe::flows::flow(&flow, &passed, &picture);
    assert_eq!(far, "3 steps through 3 of the 3 parts. 1 more call stays inside of a part.");
    let (flow, passed) = map.follow(&map.calls.flows.ways[1], Some(&picture), false);
    let far = describe::flows::flow(&flow, &passed, &picture);
    assert_eq!(far, "2 steps through 2 of the 3 parts.");
    // By file, what stays inside of a part shows, too.
    let (flow, files) = map.follow(&map.calls.flows.ways[0], None, false);
    let names: Vec<&str> = files.parts.iter().map(|part| &*part.name).collect();
    assert_eq!(names, ["main.rs", "order.rs", "store.rs"]);
    let far = describe::flows::flow_by_file(&flow, &files);
    assert_eq!(far, "3 steps through 3 files. 1 more call stays inside of a file.");
    assert_eq!(map.home_of(&files.parts[1], &picture), "order");
    assert_eq!(map.page_of(files.parts[1].scope.clone()), Scope::Module("src/order.rs".into()));
    assert_eq!(map.page_of(Scope::File("gone.rs".into())), Scope::All);
    write("src/alone.rs", "fn f() {}\n");
    let map = world.sidestack.map(&world.facts("personal/app")).unwrap();
    let alone = map.picture(&Scope::Module("src/alone.rs".into()));
    let (flow, passed) = map.follow(&map.calls.flows.ways[1], Some(&alone), false);
    let far = describe::flows::flow(&flow, &passed, &alone);
    assert_eq!(far, "2 steps through 0 of the 1 part and 2 outside of it.");
}

/// A function from end to end, and by column its boxes.
fn from_end_to_end(map: &Map, name: &str, is_by_file: bool) -> (River, Vec<String>) {
    let function = map.calls.code.symbols.iter().position(|symbol| symbol.label() == name).unwrap();
    let river = map.river(function, &describe::flows::short_groups(&map.calls), is_by_file);
    let names = by_column(map, &river);
    (river, names)
}

/// The boxes of each column, each with its second line.
fn by_column(map: &Map, river: &River) -> Vec<String> {
    let mut names = vec![Vec::new(); river.columns];
    for (stop, [name, second]) in river.stops.iter().zip(describe::flows::stops(map, river)) {
        let name = if stop.kind == Kind::Past { "past".into() } else { format!("{name} ({second})") };
        names[stop.column].push(name);
    }
    names.iter_mut().for_each(|names| names.sort_unstable());
    names.into_iter().map(|names| names.join(", ")).collect()
}

#[test]
fn a_function_is_traced_from_where_it_begins_to_what_it_does_in_the_end() {
    let world = World::new();
    let write = |name: &str, text: &str| world.write(&format!("Projects/personal/app/{name}"), text);
    write("go.mod", "module x.org/shop\n");
    write(
        "main.go",
        "package main\n\nimport \"x.org/shop/client\"\n\nfunc main() {\n\tswitch os.Args[1] {\n\tcase \"buy\":\n\t\tclient.Create()\n\tcase \"show\":\n\t\tclient.Show(\"1\")\n\t}\n}\n",
    );
    write(
        "client/client.go",
        "package client\n\nfunc Create() { do(\"POST\", \"/orders\", nil) }\n\nfunc Show(id string) { do(\"GET\", \"/orders/\"+id, nil) }\n\nfunc do(method, path string, body any) { log() }\n\nfunc log() { os.WriteFile(\"log\", nil, 0) }\n",
    );
    write(
        "server/server.go",
        "package server\n\nimport \"net/http\"\n\nfunc Run() {\n\tmux := http.NewServeMux()\n\tmux.Handle(\"GET /orders/{id}\", logged(http.HandlerFunc(show)))\n\tmux.Handle(\"POST /orders\", logged(http.HandlerFunc(create)))\n}\n\nfunc logged(next http.Handler) http.Handler { return next }\n\nfunc show(w http.ResponseWriter, r *http.Request) { db.Query(\"SELECT * FROM orders\") }\n\nfunc create(w http.ResponseWriter, r *http.Request) { check(); save(r) }\n\nfunc check() {}\n",
    );
    // It calls itself, over another one.
    write(
        "server/store.go",
        "package server\n\nfunc save(r *http.Request) { db.Exec(\"INSERT INTO orders (id) VALUES ($1)\"); again(r) }\n\nfunc again(r *http.Request) { save(r) }\n",
    );
    write("schema.sql", "CREATE TABLE orders (id int);\n");
    let map = world.sidestack.map(&world.facts("personal/app")).unwrap();

    // The command sends a request to the project itself. The other one goes over `main`, `do` and `logged`, too, but never
    // gets here.
    let (river, names) = from_end_to_end(&map, "save", false);
    let expected = [
        "shop buy (Command)",
        "main (main.go)",
        "Create (client.go)",
        "POST /orders (Request)",
        "logged (server.go)",
        "create (server.go)",
        "save (store.go)",
        "Changes orders (save), again (store.go)",
    ];
    assert_eq!(names, expected);
    let words = describe::flows::river(&map.calls, &river);
    assert_eq!(words, "save begins with 1 request and 1 command. In the end, it changes orders.");

    // The other direction. Each band leads one column on, also where a file is left out in between.
    let (river, names) = from_end_to_end(&map, "Create", true);
    let expected = [
        "shop buy (Command)",
        "main.go (main)",
        "Create (client.go)",
        "POST /orders (Request), client.go (do and log)",
        "past, server.go (logged, create and check)",
        "past, store.go (save and again)",
        "Changes orders (save), Writes files (log)",
    ];
    assert_eq!(names, expected);
    let column = |at: usize| river.stops[at].column;
    assert!(river.streams.iter().all(|stream| column(stream.from) + 1 == column(stream.to)));
    let place = |name: &str| {
        let names = describe::flows::stops(&map, &river);
        names.iter().position(|[own, _]| own == name).unwrap()
    };
    // What leads to the store and on from there, but not what is beside it.
    let passing = river.passing(place("store.go"));
    let marked = |name: &str| passing.stops[place(name)] > 0.0;
    assert!(marked("shop buy") && marked("server.go") && marked("Changes orders"));
    assert!(!marked("client.go") && !marked("Writes files"));

    let (river, names) = from_end_to_end(&map, "Run", true);
    assert_eq!(names, ["Run (server.go)", "server.go (logged)"]);
    let words = describe::flows::river(&map.calls, &river);
    assert_eq!(words, "Nothing else calls Run, so it begins here. It does nothing outside of the code.");

    // All of them together, with how many go where. The request that a command sends has a way of its own.
    let groups = describe::flows::short_groups(&map.calls);
    let river = map.whole(&groups, None);
    let names = by_column(&map, &river);
    let begin = "GET /orders/{id} (Request), POST /orders (Request), shop buy (Command), shop show (Command)";
    let end =
        "Calls its own API (2 of 4), Changes orders (1 of 4), Reads orders (1 of 4), Writes files (2 of 4)";
    let expected =
        [begin, "main.go (2 of 4), server.go (2 of 4)", "client.go (2 of 4), past, store.go (1 of 4)", end];
    assert_eq!(names, expected);
    let by_part = map.whole(&groups, Some(&map.picture(&Scope::All)));
    let expected = [begin, "server (2 of 4), shop (2 of 4)", "client (2 of 4), past, past", end];
    assert_eq!(by_column(&map, &by_part), expected);
    let words = describe::flows::whole(&map.calls);
    assert_eq!(
        words,
        "2 requests and 2 commands, from where they begin on the left to what they do on the right."
    );
    let beside = describe::flows::beside(&map).unwrap();
    assert_eq!(beside, "1 of 12 functions isn't in it: nothing that leads to it was found.", "Run");
    // Only one of the requests changes something, though both go through the same file.
    let names = describe::flows::stops(&map, &river);
    let place = |name: &str| names.iter().position(|[own, _]| own == name).unwrap();
    let passing = river.passing(place("Changes orders"));
    let share = |name: &str| passing.stops[place(name)];
    assert_eq!([share("POST /orders"), share("server.go"), share("store.go")], [1.0, 0.5, 1.0]);
    assert_eq!([share("GET /orders/{id}"), share("Reads orders"), share("shop buy")], [0.0; 3]);
}

#[test]
fn a_file_with_the_name_of_a_deleted_one_has_its_past_only_when_it_was_brought_back() {
    let world = World::new();
    let dir = world.dir.path().join("Projects/personal/app");
    let write = |name: &str, code: &str| {
        world.write(&format!("Projects/personal/app/{name}.rs"), &format!("fn {name}() {{ {code} }}\n"));
    };
    let commit = |subject: &str| {
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-qm", subject]);
    };
    write("other", "0");
    run_git(&dir, &["init", "-qb", "main"]);
    let names = ["anew", "moved", "back"];
    for i in 1..=3 {
        names.iter().for_each(|name| write(name, &i.to_string()));
        commit("Fix the count");
    }
    names.iter().for_each(|name| fs::remove_file(dir.join(format!("{name}.rs"))).unwrap());
    commit("Delete them");
    run_git(&dir, &["mv", "other.rs", "moved.rs"]);
    write("anew", "nothing_like(the, old, one)");
    write("back", "3");
    commit("Use the names again");

    let facts = world.facts("personal/app");
    let past = names.map(|name| {
        let file = insights::read_file(&facts, &format!("{name}.rs")).unwrap().unwrap();
        let past = file.past.unwrap();
        (name, past.churn.changes, past.fixes.len())
    });
    assert_eq!(past, [("anew", 1, 0), ("moved", 2, 1), ("back", 5, 3)]);
}

#[test]
fn a_project_inside_another_repository_has_no_git_of_its_own() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    run_git(&world.dir.path().join("Projects"), &["init", "-q"]);
    assert!(world.facts("personal/app").git.is_none());
}

#[test]
fn plans_list_open_work_and_say_when_they_are_frozen() {
    let world = World::new();
    let filler = "text\n".repeat(2000);
    let late = "  - [ ] late task\n    goes on\n    - a detail\n";
    world.write("Projects/personal/app/docs/Roadmap.md", &format!("- [x] done\n{filler}{late}"));
    world.write("Projects/personal/app/node_modules/dep/TODO.md", "- [ ] not ours");
    world.write(
        "Projects/personal/app/tickets/1.md",
        "---\ntitle: Low one\nstatus: todo\npriority: low\n---\n",
    );
    world.write(
        "Projects/personal/app/tickets/2.md",
        "---\ntitle: \"High one\"\nstatus: blocked # x\npriority: high\n---\n",
    );
    world.write("Projects/personal/app/tickets/3.md", "---\ntitle: Finished\nstatus: done\n---\n");
    world.write("Projects/personal/app/tickets/README.md", "# Tickets");
    world.write("Projects/personal/app/tickets/FROZEN", "");
    let plans = docs::plans(&world.dir.path().join("Projects/personal/app")).unwrap();
    let shape: Vec<_> = plans.iter().map(|p| (p.path.as_str(), p.open, p.frozen)).collect();
    assert_eq!(shape, [("docs/Roadmap.md", 1, false), ("tickets/", 2, true)]);
    assert_eq!(plans[0].left[0].items, ["late task goes on"]);
    assert!(plans[0].file.as_ref().unwrap().ends_with(late) && plans[1].file.is_none());
    let tickets = &plans[1].left[0];
    assert!(tickets.items[0].contains("High one") && tickets.items.len() == 2 && tickets.done == 1);
}

#[test]
fn a_plans_open_items_are_under_their_headings_without_what_is_finished() {
    let world = World::new();
    let plan = "# App\n\n- [ ] first\n\n## One\n- [x] a\n\n## **Two**: `b`\n- [X] c\n* [ ] d\n- [x](link)\n\
                ### Deep\n- [ ] e\n```sh\n# not a heading\n- [ ] not a task\n```\n- [ ] f\n## Three\ntext\n";
    world.write("Projects/personal/app/a/b/plan.md", plan);
    world.write("Projects/personal/app/a/b/c/todo.md", "- [ ] too deep");
    let plans = docs::plans(&world.dir.path().join("Projects/personal/app")).unwrap();
    assert_eq!((plans.len(), plans[0].path.as_str()), (1, "a/b/plan.md"));
    assert_eq!((plans[0].open, plans[0].done), (4, 2));
    let left: Vec<_> = plans[0].left.iter().map(|p| (p.heading.as_deref(), p.done, &p.items[..])).collect();
    let items = |items: &[&str]| items.iter().map(|i| i.to_string()).collect::<Vec<_>>();
    let expected = [
        (Some("App"), 0, &items(&["first"])[..]),
        (Some("Two: b"), 1, &items(&["d"])[..]),
        (Some("Two: b › Deep"), 0, &items(&["e", "f"])[..]),
    ];
    assert_eq!(left, expected);
}

#[test]
fn only_the_projects_own_todo_file_holds_tickets() {
    let world = World::new();
    let list = "# Mine\n## Next\n- [ ] a\n## New\n- [ ] b\n## Later\n- [ ] c\n";
    for path in ["ROADMAP.md", "Todo.md", "sub/TODO.md"] {
        world.write(&format!("Projects/personal/app/{path}"), list);
    }
    let dir = world.dir.path().join("Projects/personal/app");
    let shape = || -> Vec<_> {
        let plans = docs::plans(&dir).unwrap();
        let shape = plans.iter().map(|p| (p.path.clone(), p.tickets.as_ref().map(Vec::len), p.left.len()));
        shape.collect()
    };
    let plain = |path: &str| (path.to_owned(), None, 3);
    let expected = [("Todo.md".to_owned(), Some(2), 1), plain("ROADMAP.md"), plain("sub/TODO.md")];
    assert_eq!(shape(), expected);
    world.write("Projects/personal/app/FROZEN", "");
    assert_eq!(shape()[0], plain("Todo.md"), "nothing is done there anymore");
}

#[test]
fn a_plan_tells_when_it_last_changed_and_what_was_committed_since() {
    let world = World::new();
    let plan = world.write("Projects/personal/app/docs/plan.md", "- [ ] a");
    let app = world.dir.path().join("Projects/personal/app");
    let age = || {
        let plan = &world.facts("personal/app").plans[0];
        (describe::age(plan, Timestamp::now()).unwrap(), plan.commits_since)
    };
    let touch = |days: u64| {
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
        fs::File::options().write(true).open(&plan).unwrap().set_modified(then).unwrap();
    };
    touch(3);
    assert_eq!(age(), ("Last changed 3 days ago.".into(), None), "without git");
    run_git(&app, &["init", "-q"]);
    assert_eq!(age(), ("Last changed 3 days ago.".into(), None), "before the first commit");
    let commit = || {
        run_git(&app, &["add", "."]);
        run_git(&app, &["commit", "-q", "--allow-empty", "-m", "x"]);
    };
    commit();
    assert_eq!(age(), ("Last changed just now.".into(), Some(0)), "the commit counts, not the file's time");
    commit();
    commit();
    assert_eq!(age(), ("Last changed just now, 2 commits since.".into(), Some(2)));
    fs::write(&plan, "- [ ] b").unwrap();
    touch(2);
    assert_eq!(age(), ("Last changed 2 days ago.".into(), None), "changed since its commit");
}

#[test]
fn changed_files_commits_and_branches_are_noticed() {
    let world = World::new();
    let file = world.write("Projects/personal/app/a.txt", "a");
    let dir = file.parent().unwrap();
    let steps: [(&str, &dyn Fn()); 6] = [
        ("a new repository", &|| run_git(dir, &["init", "-qb", "main"])),
        ("a file to commit", &|| run_git(dir, &["add", "."])),
        ("a commit", &|| run_git(dir, &["commit", "-qm", "First"])),
        ("a changed file", &|| fs::write(&file, "b").unwrap()),
        ("its commit", &|| run_git(dir, &["commit", "-qam", "Second"])),
        ("a branch", &|| run_git(dir, &["branch", "side"])),
    ];
    for (what, step) in steps {
        let seen = world.facts("personal/app");
        assert!(!seen.is_outdated(), "before {what}");
        step();
        assert!(seen.is_outdated(), "{what}");
    }
    // What can't be read isn't new each time.
    fs::write(dir.join(".git/HEAD"), "broken").unwrap();
    let seen = world.facts("personal/app");
    assert!(seen.git.is_none() && !seen.problems.is_empty() && !seen.is_outdated());
}

#[test]
fn a_commit_belongs_to_the_session_whose_command_is_still_running() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let [asks, _] = call("2026-01-05T10:00:00Z", "", "Bash", "cargo test && git commit && ./install");
    let said = [user("2026-01-05T09:59:00Z", "go"), agent("2026-01-05T09:59:30Z", "Ok."), asks];
    world.claude("personal/app", "one", &said);
    let session = world.facts("personal/app").sessions.remove(0);
    let made = |time: &str| session.may_have_committed(format!("2026-01-05T{time}Z").parse().unwrap());
    assert!(made("10:03:00") && !made("09:59:59"));
    assert!(!made("10:30:00"), "it was stopped, and somebody else made this one");
}

#[test]
fn a_changed_added_or_removed_plan_is_noticed() {
    let world = World::new();
    let ticket = |name: &str| {
        let ticket = "---\ntitle: A\nstatus: todo\n---\n";
        world.write(&format!("Projects/personal/app/tickets/{name}.md"), ticket)
    };
    let first = ticket("1");
    let facts = || world.facts("personal/app");
    let seen = facts();
    assert!(!seen.is_outdated());
    world.write("Projects/personal/app/src/main.rs", "");
    assert!(!seen.is_outdated(), "it is no document");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    fs::File::options().write(true).open(&first).unwrap().set_modified(later).unwrap();
    assert!(seen.is_outdated(), "a ticket changed in its place");
    for path in ["docs/todo.md", "README.md"] {
        let seen = facts();
        let file = world.write(&format!("Projects/personal/app/{path}"), "- [ ] a");
        assert!(seen.is_outdated(), "{path} is new");
        let seen = facts();
        fs::remove_file(file).unwrap();
        assert!(seen.is_outdated(), "{path} is gone");
    }
}

#[test]
fn links_in_documents_lead_to_files_of_the_project() {
    let world = World::new();
    for path in ["app/README.md", "app/docs/50% done.md", "app/docs/b\u{3}.md", "other/README.md"] {
        world.write(&format!("Projects/personal/{path}"), "");
    }
    let app = world.dir.path().join("Projects/personal/app");
    std::os::unix::fs::symlink(world.dir.path().join("Projects/personal/other"), app.join("way-out"))
        .unwrap();
    let found = |doc: &str, link: &str| docs::linked(&app, doc, link).map_err(|e| e.to_string());
    for (doc, link, path) in [
        ("README.md", "docs", "docs"),
        ("README.md", "./docs/50%25%20done.md#part", "docs/50% done.md"),
        ("README.md", "docs/50% done.md", "docs/50% done.md"),
        ("docs/plan.md", "../README.md?plain=1", "README.md"),
        ("docs/plan.md", "/docs/", "docs"),
        ("docs/plan.md", "..", "."),
        ("", "README.md", "README.md"),
    ] {
        assert_eq!(found(doc, link).as_deref(), Ok(path), "{link} in {doc}");
    }
    for link in ["../other/README.md", "way-out/README.md", "//etc/hosts", "%2e%2e/other", ".."] {
        assert_eq!(found("README.md", link), Err("it is outside of the project".into()), "{link}");
    }
    assert_eq!(docs::file(&app, "docs/50% done.md").as_deref(), Some("docs/50% done.md"));
    for path in ["docs", "docs/none.md", "docs/b\u{3}.md", "way-out/README.md", "/etc/hosts"] {
        assert_eq!(docs::file(&app, path), None, "{path}");
    }
    assert!(found("README.md", "docs/b%03.md").unwrap_err().contains("control characters"));
    assert!(found("README.md", "docs/none.md").unwrap_err().contains("No such file"));
}

#[test]
fn documents_that_only_lead_to_another_are_left_out() {
    let world = World::new();
    let found = |project: &str| {
        let docs = world.facts(project).docs;
        docs.into_iter().map(|d| d.path).collect::<Vec<_>>()
    };
    world.write("Projects/personal/pointer/Readme.md", "# Pointer");
    world.write("Projects/personal/pointer/AGENTS.md", "Rules");
    world.write("Projects/personal/pointer/CLAUDE.md", "@AGENTS.md\n");
    assert_eq!(found("personal/pointer"), ["Readme.md", "AGENTS.md"]);

    let agents = world.write("Projects/personal/link/AGENTS.md", "Rules");
    std::os::unix::fs::symlink(&agents, agents.with_file_name("CLAUDE.md")).unwrap();
    assert_eq!(found("personal/link"), ["AGENTS.md"]);

    world.write("Projects/personal/own/AGENTS.md", "Rules");
    world.write("Projects/personal/own/CLAUDE.md", "@AGENTS.md\n\nAlso this.");
    assert_eq!(found("personal/own"), ["AGENTS.md", "CLAUDE.md"]);
}

#[test]
fn the_timeline_shows_commits_below_the_session_that_made_them() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let login = [
        &[user("2026-01-05T10:00:00Z", "add login")][..],
        &call("2026-01-05T10:04:00.2Z", "2026-01-05T10:04:01Z", "Bash", "git commit -m both"),
        &call("2026-01-05T10:05:00.7Z", "2026-01-05T10:05:02Z", "Bash", "git commit -m login"),
        &[agent("2026-01-05T10:06:00Z", "Done.")],
        // In Berlin, midnight is in between.
        &[user("2026-01-06T22:50:00Z", "more"), agent("2026-01-06T23:10:00Z", "Done.")],
    ];
    world.claude("personal/app", "login", &login.concat());
    let tax = [
        &[user("2026-01-05T10:02:00Z", "add tax")][..],
        &call("2026-01-05T10:04:00.4Z", "2026-01-05T10:04:01Z", "Bash", "git commit -m both"),
        &call("2026-01-05T10:07:00Z", "2026-01-05T10:20:00Z", "AskUserQuestion", "Shall I commit?"),
        &call("2026-01-05T10:21:00Z", "2026-01-05T10:21:01Z", "Bash", "./release --commit"),
        &call("2026-01-05T10:21:30Z", "2026-01-05T10:21:40Z", "Bash", "cargo test"),
        &[agent("2026-01-05T10:22:00Z", "Done.")],
    ];
    world.claude("personal/app", "tax", &tax.concat());
    let mut facts = world.facts("personal/app");
    let commit = |hash: &str, time: &str| Commit {
        hash: hash.into(),
        time: "2026-01-07T09:00:00Z".parse().unwrap(),
        authored: time.parse().unwrap(),
        subject: String::new(),
        branch: None,
    };
    let commits = vec![
        commit("by-hand", "2026-01-05T10:21:35Z"),
        commit("tax", "2026-01-05T10:21:00Z"),
        commit("while-asked", "2026-01-05T10:10:00Z"),
        commit("both", "2026-01-05T10:04:00Z"),
        commit("old", "2025-12-31T10:00:00Z"),
    ];
    let elsewhere = vec![commit("login", "2026-01-05T10:05:00Z")];
    facts.git = Some(Git { commits, elsewhere, ..Git::default() });

    let now: ZonedDateTime = "2026-01-07T12:00:00+01:00[Europe/Berlin]".parse().unwrap();
    let mut shown = Vec::new();
    let hashes = |commits: &[&Commit]| -> String { commits.iter().map(|c| format!(" {}", c.hash)).collect() };
    for day in timeline(&facts, &now) {
        shown.push(day.title);
        for stint in &day.stints {
            let latest = if stint.is_latest { ", latest" } else { "" };
            let id = stint.session.id.as_deref().unwrap();
            shown.push(format!("{id}: {}{latest}:{}", stint.about(), hashes(&stint.commits)));
        }
        shown.push(format!("none:{}", hashes(&day.others)));
    }
    assert_eq!(
        shown,
        [
            "Today",
            "login: Claude Code · 00:00–00:10, latest:",
            "none:",
            "Yesterday",
            "login: Claude Code · 23:50–00:00:",
            "none:",
            "Monday, 5 January",
            "tax: Claude Code · 11:02–11:22, latest: tax",
            "login: Claude Code · 11:00–11:06 · at the same time: login",
            "none: by-hand while-asked both",
            "Wednesday, 31 December 2025",
            "none: old",
        ]
    );
}

#[test]
fn a_fork_has_only_its_own_work() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let title = |t: &str| json!({"type": "custom-title", "customTitle": t});
    let commit = |day: u8| {
        let at = |time: &str| format!("2026-01-0{day}T{time}Z");
        let [asks, answered] = call(&at("10:00:00"), &at("10:00:05"), "Bash", "git commit");
        [user(&at("09:59:00"), "commit it"), asks, answered, agent(&at("10:01:00"), "Done.")]
    };
    let copied = commit(1).map(|mut line| {
        line["forkedFrom"] = json!({"sessionId": "first"});
        line
    });
    world.claude("personal/app", "first", &[&[title("Plan")][..], &commit(1)].concat());
    let renamed = [&[title("Build")][..], &copied, &commit(2)].concat();
    world.claude("personal/app", "renamed", &renamed);
    // Shown as one with the first, so it has the work of both.
    world.claude("personal/app", "same", &[&[title("Plan (fork)")][..], &copied, &commit(3)].concat());

    // omp doesn't mark what it copies, but it is older than the session.
    let omp = |began: &str, days: &[u8]| {
        let cwd = world.dir.path().join("Projects/personal/app");
        let head = json!({"type": "session", "cwd": cwd, "title": began, "timestamp": began});
        let message =
            |time: String, message: Value| json!({"type": "message", "timestamp": time, "message": message});
        let mut lines = vec![head];
        for day in days {
            let at = |time: &str| format!("2026-01-0{day}T{time}Z");
            let run = json!({"type": "toolCall", "id": at(""), "name": "bash", "arguments": {"command": "git commit"}});
            lines.extend([
                message(at("09:59:00"), json!({"role": "user", "content": "commit it"})),
                message(at("10:00:00"), json!({"role": "assistant", "content": [run]})),
                message(at("10:00:05"), json!({"role": "toolResult", "toolCallId": at(""), "content": []})),
                message(
                    at("10:01:00"),
                    json!({"role": "assistant", "content": [{"type": "text", "text": "Done."}]}),
                ),
            ]);
        }
        lines.iter().map(|line| format!("{line}\n")).collect::<String>()
    };
    let folder = ".omp/agent/sessions/-Projects-personal-app";
    world.write(&format!("{folder}/a_omp1.jsonl"), &omp("2026-01-04T09:00:00Z", &[4]));
    world.write(&format!("{folder}/b_omp2.jsonl"), &omp("2026-01-05T09:00:00Z", &[4, 5]));

    let sessions = world.facts("personal/app").sessions;
    let made = |session: &Session| -> Vec<u8> {
        let on = |day: &u8| format!("2026-01-0{day}T10:00:03Z").parse().unwrap();
        (1..=5).filter(|day| session.may_have_committed(on(day))).collect()
    };
    let mut found: Vec<_> =
        sessions.iter().map(|s| (s.id.as_deref().unwrap(), made(s), s.active.len())).collect();
    found.sort();
    let own = [("omp1", vec![4], 1), ("omp2", vec![5], 1), ("renamed", vec![2], 1), ("same", vec![1, 3], 2)];
    assert_eq!(found, own);
}

#[test]
fn what_was_said_is_read_from_the_transcripts() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let title = |t: &str| json!({"type": "custom-title", "customTitle": t});
    let first = [
        user("2026-01-01T10:00:00Z", "add login"),
        agent("2026-01-01T10:01:00Z", "Looking."),
        agent("2026-01-01T10:02:00Z", "Done, with password=hunter2secret now."),
    ];
    let copied = first.clone().map(|mut line| {
        line["forkedFrom"] = json!({"sessionId": "first"});
        line
    });
    let last = [user("2026-01-02T10:00:00Z", "add logout"), agent("2026-01-02T10:01:00Z", "Added.")];
    let original = world.claude("personal/app", "first", &[&[title("Plan")][..], &first].concat());
    world.claude("personal/app", "same", &[&[title("Plan (fork)")][..], &copied, &last].concat());
    let other = [user("2026-01-03T10:00:00Z", "test it"), user("2026-01-03T10:00:30Z", "quickly")];
    world.claude(
        "personal/app",
        "other",
        &[&[title("Test")][..], &copied, &other, &[agent("2026-01-03T10:01:00Z", "It works.")]].concat(),
    );
    let said = |id: &str| -> Vec<(String, String)> {
        let turns = world.review("personal/app", id).turns;
        turns.into_iter().map(|turn| (turn.question, turn.answer)).collect()
    };
    let turn = |question: &str, answer: &str| (question.to_owned(), answer.to_owned());
    let whole = [turn("add login", "Done, with password=[redacted] now."), turn("add logout", "Added.")];
    assert_eq!(said("same"), whole, "what both have is there once");
    assert_eq!(said("other"), [turn("test it", ""), turn("quickly", "It works.")]);
    // The copy is all that is left.
    fs::remove_file(original).unwrap();
    assert_eq!(said("same"), whole);
    let facts = world.facts("personal/app");
    fs::remove_file(&facts.sessions[0].sources[0]).unwrap();
    let gone = world.sidestack.review(&facts, &facts.sessions[0]).unwrap();
    assert_eq!((gone.turns.len(), gone.state, gone.cost, gone.left), (0, None, None, vec![]));
}

#[test]
fn a_session_tells_what_is_left_for_the_user_and_what_came_out() {
    let world = World::new();
    let todo = "# To do\n\n## Next\n\n- [ ] Guest checkout\n- [ ] Email login\n\n## New\n\n- [ ] Old\n  Question: from \
                before?\n";
    let dir = world.write("Projects/personal/app/TODO.md", todo).parent().unwrap().to_owned();
    world.write("Projects/personal/app/src/b.rs", "1");
    let commit = |subject: &str, time: &str| {
        run_git(&dir, &["add", "TODO.md", "src/b.rs"]);
        let date = format!("--date=2026-01-05T{time}Z");
        run_git(&dir, &["commit", "--allow-empty", "-m", subject, &date]);
    };
    run_git(&dir, &["init", "-b", "main"]);
    commit("start", "09:00:00");
    world.write("Projects/personal/app/src/b.rs", "2");
    let done = todo.replace(
        "- [ ] Guest checkout\n",
        "- [x] Guest checkout\n  Assumed: orders are kept\n  for 30 days\n",
    ) + "- [ ] Refunds\n  Question: how long?\n";
    world.write("Projects/personal/app/TODO.md", &done);
    commit("checkout", "10:10:00");
    run_git(&dir, &["checkout", "-b", "email-login"]);
    commit("form", "10:20:00");
    commit("check", "10:21:00");
    run_git(&dir, &["checkout", "main"]);
    // Not from the session, though it changed that file, too.
    world.write("Projects/personal/app/src/b.rs", "3");
    commit("by hand", "10:25:00");
    world.write("Projects/personal/app/src/b.rs", "4");
    world.write("Projects/personal/app/src/new/a.rs", "a");
    let noted = done.clone() + "  Assumed: only cards\n";
    world.write("Projects/personal/app/TODO.md", &noted);

    let file = |file: &str, time: &str, lines: &[&str]| world.edit("personal/app", file, time, lines);
    let ran = |time: &str| call(time, time, "Bash", "git commit");
    let message = "Do this ticket from TODO.md: \"Guest checkout\". Do only this one, and keep to Sidestack's \
                   instructions for tickets.";
    let mut lines = [
        &[user("2026-01-05T10:00:00Z", message)][..],
        &file("src/b.rs", "2026-01-05T10:05:00Z", &["-1", "+2"]),
        &ran("2026-01-05T10:10:00Z"),
        &ran("2026-01-05T10:20:00Z"),
        &ran("2026-01-05T10:21:00Z"),
        &file("src/new/a.rs", "2026-01-05T10:30:00Z", &["+a"]),
        &file("TODO.md", "2026-01-05T10:31:00Z", &["   Question: how long?", "+  Assumed: only cards"]),
        &file("../other/c.rs", "2026-01-05T10:32:00Z", &["+c"]),
        &[user("2026-01-05T10:40:00Z", "and email?")],
        &[agent("2026-01-05T10:41:00Z", "All done. Which tax rate applies abroad?")],
        &[json!({"type": "cost-state", "totalCostUSD": 6.2, "hasUnknownModelCost": false})],
    ]
    .concat();
    world.claude("personal/app", "one", &lines);
    let review = world.review("personal/app", "one");
    assert_eq!((review.state, review.cost), (Some(State::Asked), Some(6.2)));
    let left: Vec<_> = review.left.iter().map(describe::left).collect();
    let row = |what, about: &str, ticket: Option<&str>| {
        (what, about.to_owned(), ticket.map(|t| format!("TODO.md: {t}")))
    };
    let rest = [
        row("Answer", "how long?", Some("Refunds")),
        row("Check", "Assumed: orders are kept for 30 days", Some("Guest checkout")),
        row("Check", "Assumed: only cards", Some("Refunds")),
        row("Not merged", "Branch `email-login`, 2 commits", None),
    ];
    let files = row("Not committed", "`src/new/a.rs`", None);
    let question = row("Answer", "Which tax rate applies abroad?", None);
    assert_eq!(left, [&[question][..], &rest, std::slice::from_ref(&files)].concat());
    assert_eq!(describe::came_out(&review).as_deref(), Some("1 ticket finished, 3 commits"));
    assert_eq!(review.tickets, ["Guest checkout"]);

    // The user answers both, and the agent hasn't said what that costs.
    world.write("Projects/personal/app/TODO.md", &(noted + "  Answer: a year\n"));
    lines.push(user("2026-01-05T10:50:00Z", "19 %"));
    lines.push(agent("2026-01-05T10:51:00Z", "Done."));
    world.claude("personal/app", "one", &lines);
    // The checked out branch isn't merged either.
    run_git(&dir, &["checkout", "-m", "email-login"]);
    let review = world.review("personal/app", "one");
    assert_eq!((review.state, review.cost), (Some(State::Done), None));
    let left: Vec<_> = review.left.iter().map(describe::left).collect();
    assert_eq!(left, [&rest[1..], &[files]].concat());
}

#[test]
fn a_review_of_an_omp_session_counts_all_of_its_own_work() {
    let world = World::new();
    let cwd = world.dir.path().join("Projects/personal/app");
    world.write("Projects/personal/app/TODO.md", "## Next\n\n- [x] a\n- [ ] b\n");
    let line = |time: &str, message: Value| json!({"type": "message", "timestamp": format!("2026-01-05T{time}Z"), "message": message});
    let says = |time: &str, content: Value, cost: Value| {
        line(
            time,
            json!({"role": "assistant", "content": content, "usage": {"input": 1, "cost": cost}, "stopReason": "toolUse"}),
        )
    };
    let text = |text: &str| json!([{"type": "text", "text": text}]);
    let edited = |time: &str, name: &str, is_error: bool, details: Value| {
        line(
            time,
            json!({"role": "toolResult", "toolCallId": time, "toolName": name, "isError": is_error, "content": [], "details": details}),
        )
    };
    let form = "<form><p>Two things</p><fieldset><legend>1. Keep <b>it</b>?</legend></fieldset><fieldset><legend>2. \
                Why &amp; when?</legend></fieldset></form>";
    let ask = json!([{"type": "toolCall", "id": "ask-1", "name": "ask", "arguments": {"html": form}}]);
    let head = json!({"type": "session", "cwd": cwd, "timestamp": "2026-01-05T10:00:00Z"});
    let ticked = " 1|## Next\n 2|\n-3|- [ ] a\n+3|- [x] a\n 4|- [ ] b";
    let mut lines = vec![
        head.clone(),
        // From the session it was forked from.
        says("09:00:00", text("Old."), json!({"total": 100})),
        line("10:00:01", json!({"role": "user", "content": "do a"})),
        says("10:01:00", text("On it."), json!({"total": 1.5})),
        json!({"type": "model_usage", "timestamp": "2026-01-05T10:02:00Z", "usage": {"cost": {"total": 0.25}}}),
        edited(
            "10:03:00",
            "edit",
            false,
            json!({"diff": "", "perFileResults": [
            {"path": cwd.join("TODO.md"), "diff": ticked}, {"path": cwd.join("x.rs"), "diff": "+1|x"}]}),
        ),
        edited("10:04:00", "read", false, json!({"path": cwd.join("TODO.md"), "diff": "+1|- [x] b"})),
        edited("10:05:00", "edit", true, json!({"path": cwd.join("TODO.md"), "diff": "+1|- [x] b"})),
        says("10:06:00", ask, json!({"total": 1})),
    ];
    let folder = ".omp/agent/sessions/-Projects-personal-app";
    let write = |file: &str, lines: &[Value]| {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        world.write(&format!("{folder}/{file}.jsonl"), &text);
    };
    write("t_1", &lines);
    write("t_1/Helper", &[head, says("10:03:30", text("Helped."), json!({"total": 0.5}))]);
    let review = world.review("personal/app", "1");
    assert_eq!(review.cost, Some(3.25));
    assert_eq!(review.tickets, ["a"]);
    assert_eq!(review.left, [Left::Question("1. Keep it ?".into()), Left::Question("2. Why & when?".into())]);

    // Answered. Something without a price makes the sum wrong.
    lines.push(edited("10:07:00", "ask", false, json!({"answers": []})));
    lines.last_mut().unwrap()["message"]["toolCallId"] = json!("ask-1");
    lines.push(says("10:08:00", text("Done."), Value::Null));
    write("t_1", &lines);
    let review = world.review("personal/app", "1");
    assert_eq!((review.cost, &review.left[..]), (None, &[][..]));
    assert_eq!(describe::came_out(&review).as_deref(), Some("1 ticket finished"));
}

#[test]
fn the_times_of_a_session_name_the_day_when_it_was_not_today() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let session = |id: &str, from: &str, to: &str| {
        world.claude("personal/app", id, &[user(from, "a"), agent(to, "b")]);
        let sessions = world.facts("personal/app").sessions;
        let session = sessions.iter().find(|s| s.id.as_deref() == Some(id)).unwrap();
        describe::times(session, &"2026-01-07T12:00:00+01:00[Europe/Berlin]".parse().unwrap())
    };
    assert_eq!(session("a", "2026-01-07T09:02:00Z", "2026-01-07T09:20:00Z"), "10:02–10:20");
    assert_eq!(session("b", "2026-01-06T09:02:00Z", "2026-01-06T09:20:00Z"), "Yesterday, 10:02–10:20");
    let long = session("c", "2025-12-31T09:02:00Z", "2026-01-02T09:20:00Z");
    assert_eq!(long, "31 December 2025, 10:02 – 2 January, 10:20");
}

#[test]
fn a_session_has_its_commits_below_what_led_to_them() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let commit_at = |time: &str| call(time, time, "Bash", "git commit");
    let lines = [
        &[user("2026-01-05T10:00:00Z", "add login")][..],
        &commit_at("2026-01-05T10:05:00Z"),
        &commit_at("2026-01-05T10:06:00Z"),
        &[user("2026-01-05T10:10:00Z", "add logout")],
        &commit_at("2026-01-05T10:15:00Z"),
        &[user("2026-01-05T22:50:00Z", "test it")],
        &commit_at("2026-01-05T23:10:00Z"),
        &[agent("2026-01-05T23:11:00Z", "Done.")],
    ];
    world.claude("personal/app", "one", &lines.concat());
    let session = world.facts("personal/app").sessions.remove(0);
    let commit = |time: &str| Commit {
        hash: time[11..16].into(),
        time: time.parse().unwrap(),
        authored: time.parse().unwrap(),
        subject: String::new(),
        branch: None,
    };
    let times = ["05T23:10", "05T10:15", "05T10:06", "05T10:05"];
    let commits = times.map(|time| commit(&format!("2026-01-{time}:00Z")));
    let turns = world.review("personal/app", "one").turns;
    let now: ZonedDateTime = "2026-01-06T12:00:00+01:00[Europe/Berlin]".parse().unwrap();
    let hashes = |commits: &[&Commit]| -> String { commits.iter().map(|c| format!(" {}", c.hash)).collect() };
    let shown = |turns| -> Vec<String> {
        let mut shown = Vec::new();
        for day in describe::session_days(&session, turns, &commits, &now) {
            shown.push(day.title);
            shown.extend(day.turns.iter().map(|(t, commits)| format!("{}:{}", t.question, hashes(commits))));
            shown.push(format!("before:{}", hashes(&day.commits)));
        }
        shown
    };
    let days = ["Today, 00:00–00:11", "Yesterday, 11:00–00:00"];
    let expected = [
        days[0],
        "before: 23:10",
        days[1],
        "test it:",
        "add logout: 10:15",
        "add login: 10:06 10:05",
        "before:",
    ];
    assert_eq!(shown(&turns), expected);
}

#[test]
fn commits_on_other_branches_are_known_and_keep_the_time_they_were_made() {
    let world = World::new();
    let dir = world.write("Projects/personal/app/a.txt", "a").parent().unwrap().to_owned();
    let commit = |subject: &str, day: u8| {
        let date = format!("--date=2026-01-0{day}T10:00:00Z");
        run_git(&dir, &["commit", "--allow-empty", "-m", subject, &date]);
    };
    run_git(&dir, &["init", "-b", "main"]);
    commit("first", 1);
    commit("rebased", 2);
    run_git(&dir, &["checkout", "-b", "tickets/one"]);
    commit("on a branch", 3);
    run_git(&dir, &["checkout", "main"]);
    let elsewhere = || world.facts("personal/app").git.unwrap().elsewhere;
    assert_eq!(elsewhere().len(), 1);
    // The branch still has the commit as it was before.
    run_git(&dir, &["commit", "--allow-empty", "--amend", "--no-edit"]);
    let of = |commits: &[Commit]| -> Vec<(String, String, Option<String>)> {
        commits.iter().map(|c| (c.subject.clone(), c.authored.to_string(), c.branch.clone())).collect()
    };
    let known = |subject: &str, day: u8, branch: Option<&str>| {
        (subject.to_owned(), format!("2026-01-0{day}T10:00:00Z"), branch.map(str::to_owned))
    };
    let git = world.facts("personal/app").git.unwrap();
    assert_eq!(of(&git.commits), [known("rebased", 2, None), known("first", 1, None)]);
    assert_eq!(of(&git.elsewhere), [known("on a branch", 3, Some("tickets/one"))]);
    // What counts is the main branch, not the one that is checked out.
    commit("later", 4);
    run_git(&dir, &["checkout", "tickets/one"]);
    let git = world.facts("personal/app").git.unwrap();
    let here =
        [known("on a branch", 3, Some("tickets/one")), known("rebased", 2, None), known("first", 1, None)];
    assert_eq!(of(&git.commits), here);
    assert_eq!(of(&git.elsewhere), [known("later", 4, None)]);
    run_git(&dir, &["checkout", "main"]);
    run_git(&dir, &["merge", "--no-edit", "tickets/one"]);
    assert_eq!(elsewhere().len(), 0);
}

#[test]
fn the_main_branch_is_the_one_the_remote_names() {
    let world = World::new();
    let dir = world.write("Projects/personal/app/a.txt", "a").parent().unwrap().to_owned();
    run_git(&dir, &["init", "-b", "develop"]);
    run_git(&dir, &["commit", "--allow-empty", "-m", "first"]);
    run_git(&dir, &["checkout", "-b", "main"]);
    run_git(&dir, &["commit", "--allow-empty", "-m", "release"]);
    let remote = world.dir.path().join("remote.git");
    run_git(&dir, &["clone", "--bare", ".", remote.to_str().unwrap()]);
    run_git(&remote, &["symbolic-ref", "HEAD", "refs/heads/develop"]);
    run_git(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]);
    let branches = || -> Vec<Option<String>> {
        world.facts("personal/app").git.unwrap().commits.into_iter().map(|commit| commit.branch).collect()
    };
    assert_eq!(branches(), [None, None], "it isn't known yet");
    run_git(&dir, &["fetch", "origin"]);
    run_git(&dir, &["remote", "set-head", "origin", "--auto"]);
    assert_eq!(branches(), [Some("main".into()), None]);
}

#[test]
fn sessions_keep_their_title_and_times_but_nothing_that_was_said() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let transcript = world.claude(
        "personal/app",
        "one",
        &[
            json!({"type": "ai-title", "aiTitle": "Login with ghp_abcdefghijklmnopqrstuvwxyz0123456789"}),
            user("2026-01-01T10:00:00Z", "add login"),
            json!({"type": "user", "promptSource": "system", "timestamp": "2026-01-01T10:01:00Z", "message": {"role": "user", "content": "task finished"}}),
            json!({"type": "user", "timestamp": "2026-01-01T10:02:00Z", "message": {"role": "user", "content": [{"type": "tool_result", "content": "output"}]}}),
            agent("2026-01-01T10:03:00Z", "Done. Should I add logout?"),
        ],
    );
    fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap()
        .write_all(b"{\"type\":\"user\",\"mess")
        .unwrap();
    let sessions = world.facts("personal/app").sessions;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].title.as_deref(), Some("Login with [redacted]"));
    assert_eq!(sessions[0].asked.unwrap().to_string(), "2026-01-01T10:00:00Z");
    assert_eq!(sessions[0].ended.to_string(), "2026-01-01T10:03:00Z");
    let stored = fs::read_to_string(world.dir.path().join("data/sessions.json")).unwrap();
    assert!(!stored.contains("add log") && !stored.contains("task finished"), "{stored}");
}

#[test]
fn a_question_is_settled_once_the_user_wrote_to_another_session() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let agent_in = |state| Agent {
        project: "personal/app".into(),
        tool: Tool::Claude,
        state,
        since: Some("2026-01-01T10:00:00Z".parse().unwrap()),
        cwd: world.dir.path().join("Projects/personal/app"),
        pid: 1,
        tty: "ttys001".into(),
    };
    let states = || {
        let mut agents = vec![agent_in(State::Waiting), agent_in(State::Asked), agent_in(State::Working)];
        agents::settle(&mut agents, &world.scan());
        agents.iter().map(|a| a.state).collect::<Vec<_>>()
    };
    let asks = [user("2026-01-01T09:00:00Z", "build it"), agent("2026-01-01T10:00:00Z", "Go on?")];
    world.claude("personal/app", "one", &asks);
    // Another agent goes on by itself: the user may not have seen the question yet.
    let works = [user("2026-01-01T09:30:00Z", "test it"), agent("2026-01-01T12:00:00Z", "Testing.")];
    world.claude("personal/app", "two", &works);
    assert_eq!(states(), [State::Waiting, State::Asked, State::Working]);
    let more = [user("2026-01-01T12:30:00Z", "and now this"), agent("2026-01-01T12:31:00Z", "Sure.")];
    world.claude("personal/app", "two", &[&works[..], &more].concat());
    assert_eq!(states(), [State::Waiting, State::Working, State::Idle]);
}

#[test]
fn forks_merge_and_scripted_or_unanswered_sessions_are_skipped() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let title = |t: &str| json!({"type": "custom-title", "customTitle": t});
    let answer = agent("2026-01-01T10:00:00Z", "ok");
    let old = [title("Plan"), answer.clone(), user("2026-01-01T10:00:00Z", "old")];
    world.claude("personal/app", "old", &old);
    let new = [title("Plan (fork) (fork)"), answer.clone(), user("2026-01-02T10:00:00Z", "new")];
    world.claude("personal/app", "new", &new);
    let mut scripted = user("2026-01-03T10:00:00Z", "Name this chat");
    scripted["entrypoint"] = json!("sdk-cli");
    world.claude("personal/app", "scripted", &[scripted, answer]);
    world.claude("personal/app", "unanswered", &[user("2026-01-04T10:00:00Z", "hi")]);
    let sessions = world.facts("personal/app").sessions;
    let ended: Vec<_> = sessions.iter().map(|s| s.ended.to_string()).collect();
    assert_eq!(ended, ["2026-01-02T10:00:00Z"], "only the newer fork is left");
}

#[test]
fn agents_get_the_rules_for_tickets_as_each_one_takes_them() {
    let home = tempfile::tempdir().unwrap();
    let sidestack = Sidestack::new(Config::default(), home.path().into(), home.path().join("it's data"));
    let rules = sidestack.ticket_rules().unwrap();
    let text = fs::read_to_string(&rules).unwrap();
    assert!(text.contains("`Question: ...`") && text.contains("`Answer: ...`"));
    fs::write(&rules, "of an older version").unwrap();
    assert_eq!(fs::read_to_string(sidestack.ticket_rules().unwrap()).unwrap(), text);

    // The arguments as they come out of the shell, each with a mark behind it.
    let arguments = |tool: Tool, command: &str| {
        let script = format!("{}() {{ printf '%s<end>' \"$@\"; }}; {command}", tool.command());
        let out = Command::new("/bin/sh").args(["-c", &script]).output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        out.split_terminator("<end>").map(str::to_owned).collect::<Vec<_>>()
    };
    let (message, file) = ("Do `it`, it's $HOME", rules.to_str().unwrap());
    for (tool, flag) in [
        (Tool::Claude, "--append-system-prompt-file"),
        (Tool::Omp, "--append-system-prompt"),
        (Tool::Pi, "--append-system-prompt"),
    ] {
        assert_eq!(arguments(tool, &tool.with_rules(tool.command(), &rules)), [flag, file]);
        assert_eq!(arguments(tool, &tool.command_with(message, &rules)), [message, flag, file]);
    }
    let whole = format!("{message}\n\n{}", text.trim_end());
    let started = |tool: Tool| arguments(tool, &tool.command_with(message, &rules));
    assert_eq!(started(Tool::Opencode), ["--prompt", &whole]);
    assert_eq!(started(Tool::Hermes), ["chat", "-q", &whole]);
    assert_eq!(Tool::Opencode.with_rules("opencode --session x", &rules), "opencode --session x");
}

#[test]
fn omp_and_pi_sessions_are_found_under_their_folder_names() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let cwd = world.dir.path().join("Projects/personal/app");
    let lines = |title: &str| {
        let head =
            json!({"type": "session", "cwd": cwd, "title": title, "timestamp": "2026-01-01T10:00:00Z"});
        let ask = json!({"type": "message", "timestamp": "2026-01-01T10:01:00Z", "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}});
        let answer = json!({"type": "message", "timestamp": "2026-01-01T10:02:00Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "hello"}]}});
        format!("{head}\n{ask}\n{answer}\n")
    };
    world.write(".omp/agent/sessions/-Projects-personal-app/2026-01-01T10_01a2-b3.jsonl", &lines("From omp"));
    let absolute = cwd.to_str().unwrap().trim_start_matches('/').replace(['/', '.', '_'], "-");
    world.write(&format!(".pi/agent/sessions/--{absolute}--/s.jsonl"), &lines("From pi"));
    let sessions = world.facts("personal/app").sessions;
    let mut found: Vec<_> =
        sessions.iter().map(|s| (s.title.as_deref().unwrap(), s.resume().unwrap())).collect();
    found.sort();
    assert_eq!(
        found,
        [("From omp", "omp --resume 01a2-b3".to_owned()), ("From pi", "pi --session s".to_owned())]
    );
}

#[cfg(unix)]
#[test]
fn transcripts_of_other_folders_are_not_opened() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let secret = world.claude("work/client", "s", &[user("2026-01-01T10:00:00Z", "client secret")]);
    // Encoded, this one looks just like `personal/taxes`.
    world.write("Projects/personal-taxes/2025.pdf", "");
    let taxes = world.claude("personal-taxes", "s", &[user("2026-01-01T10:00:00Z", "tax secret")]);
    for file in [secret, taxes] {
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    }
    world.claude("personal-deleted", "s", &[user("2026-01-01T10:00:00Z", "old secret")]);
    assert!(world.scan().is_empty());
    let stored = fs::read_to_string(world.dir.path().join("data/sessions.json")).unwrap();
    assert!(!stored.contains("secret"));
}

#[test]
fn sessions_outlive_their_transcript_and_their_project() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let lines = [user("2026-01-01T10:00:00Z", "build it"), agent("2026-01-01T10:01:00Z", "Built.")];
    let transcript = world.claude("personal/app", "s", &lines);
    let resume = |facts: Facts| facts.sessions[0].resume();
    assert_eq!(resume(world.facts("personal/app")).as_deref(), Some("claude --resume s"));
    // Earlier versions also kept what was said. That goes, even when the transcript is gone already.
    let file = world.dir.path().join("data/sessions.json");
    let mut old: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    old["version"] = json!(4);
    let entry = &mut old["transcripts"][transcript.to_str().unwrap()]["session"];
    (entry["prompts"], entry["closing"]) = (json!(["build it"]), json!("Built."));
    fs::write(&file, old.to_string()).unwrap();
    fs::remove_file(transcript).unwrap();
    assert_eq!(resume(world.facts("personal/app")), None, "it is known, but can't be continued");
    let stored = fs::read_to_string(&file).unwrap();
    assert!(!stored.contains("build it") && !stored.contains("Built."), "{stored}");
    fs::remove_dir_all(world.dir.path().join("Projects/personal/app")).unwrap();
    assert_eq!(world.facts("personal/app").status, Status::Gone);
}

/// The parts of opencode 2.6's and Hermes' databases that are read.
const OPENCODE: &str = "
    CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT NOT NULL, title TEXT,
        time_updated INTEGER NOT NULL, time_busy INTEGER, time_idle INTEGER);
    CREATE TABLE session_message (id INTEGER PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER,
        time_created INTEGER, data TEXT);
    CREATE TABLE session_part (message_id INTEGER, ordinal INTEGER, type TEXT, data TEXT);";
const HERMES: &str = "
    CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, parent_session_id TEXT, title TEXT, cwd TEXT);
    CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT,
        timestamp REAL, active INTEGER DEFAULT 1);";

impl World {
    fn database(&self, path: &str, layout: &str) -> rusqlite::Connection {
        let file = self.write(path, "");
        let db = rusqlite::Connection::open(file).unwrap();
        db.execute_batch(&format!("PRAGMA journal_mode = WAL; {layout}")).unwrap();
        db
    }
}

#[test]
fn opencode_sessions_come_from_its_database() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let db = world.database(".local/share/opencode/opencode.db", OPENCODE);
    let root = world.dir.path().join("Projects");
    let session = |id: &str, parent: Option<&str>, dir: &str| {
        let dir = root.join(dir);
        let values = rusqlite::params![id, parent, dir.to_str(), format!("Title {id}")];
        db.execute("INSERT INTO session_v2 VALUES (?1, ?2, ?3, ?4, 1, NULL, NULL)", values).unwrap();
    };
    let say = |id: &str, seq: i64, kind: &str, data: Value| {
        let values = rusqlite::params![id, kind, seq, 1_794_862_435_000_i64 + seq, data.to_string()];
        db.execute("INSERT INTO session_message VALUES (NULL, ?1, ?2, ?3, ?4, ?5)", values).unwrap();
    };
    let answer = |text: &str| json!({"content": [{"type": "reasoning", "text": "hmm"}, {"type": "text", "text": text}, {"type": "tool"}]});
    for (id, parent, dir) in [
        ("ses_1", None, "personal/app"),
        ("ses_2", Some("ses_1"), "personal/app"),
        ("ses_3", None, "work/client"),
    ] {
        session(id, parent, dir);
        say(id, 1, "user", json!({"text": format!("ask {id}"), "files": []}));
        say(id, 2, "assistant", answer("Did it."));
    }
    let sessions = world.facts("personal/app").sessions;
    assert_eq!(sessions.len(), 1, "subagents and other projects are left out");
    assert_eq!(sessions[0].resume().as_deref(), Some("opencode --session ses_1"));
    let stored = fs::read_to_string(world.dir.path().join("data/sessions.json")).unwrap();
    assert!(!stored.contains("ses_3") && !stored.contains("client"));

    // Newer messages have their parts in another table.
    session("ses_4", None, "personal/app");
    say("ses_4", 1, "user", json!({"text": "ask ses_4", "files": []}));
    say("ses_4", 3, "assistant", json!({"content": []}));
    let message = db.last_insert_rowid();
    assert_eq!(world.facts("personal/app").sessions.len(), 1, "the agent hasn't said anything");
    for (ordinal, kind, text) in
        [(3, "text", "Then more."), (0, "reasoning", "hmm"), (1, "text", "Did more."), (2, "tool", "ls")]
    {
        let data = json!({"type": kind, "text": text}).to_string();
        let values = rusqlite::params![message, ordinal, kind, data];
        db.execute("INSERT INTO session_part VALUES (?1, ?2, ?3, ?4)", values).unwrap();
    }
    db.execute("UPDATE session_v2 SET time_updated = 2 WHERE id = 'ses_4'", []).unwrap();
    let sessions = world.facts("personal/app").sessions;
    assert_eq!((sessions.len(), sessions[0].title.as_deref()), (2, Some("Title ses_4")));
    let review = world.review("personal/app", "ses_4");
    let turn = &review.turns[0];
    assert_eq!((&*turn.question, &*turn.answer), ("ask ses_4", "Did more.\nThen more."));
    assert_eq!((review.tells_commits, review.cost), (false, None));

    db.execute("DELETE FROM session_v2", []).unwrap();
    let sessions = world.facts("personal/app").sessions;
    assert_eq!((sessions.len(), sessions[0].resume()), (2, None), "they are known, but can't be continued");
}

#[test]
fn hermes_sessions_come_from_its_database() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let db = world.database(".hermes/state.db", HERMES);
    let cwd = world.dir.path().join("Projects/personal/app");
    for (id, source, parent) in [
        ("20260101_100000_aaaaaa", "cli", None),
        ("20260102_100000_bbbbbb", "cli", Some("20260101_100000_aaaaaa")),
        ("20260103_100000_cccccc", "telegram", None),
        ("20260104_100000_dddddd", "subagent", Some("20260102_100000_bbbbbb")),
    ] {
        let values = rusqlite::params![id, source, parent, cwd.to_str()];
        db.execute("INSERT INTO sessions VALUES (?1, ?2, ?3, NULL, ?4)", values).unwrap();
        for (role, text) in
            [("user", "plan it"), ("tool", "output"), ("assistant", "Planned."), ("assistant", "")]
        {
            let values = rusqlite::params![id, role, text];
            db.execute("INSERT INTO messages VALUES (NULL, ?1, ?2, ?3, 1767261600.5, 1)", values).unwrap();
        }
    }
    let sessions = world.facts("personal/app").sessions;
    assert_eq!(sessions.len(), 1, "only the end of a compressed conversation counts");
    assert_eq!(sessions[0].resume().as_deref(), Some("hermes --resume 20260102_100000_bbbbbb"));
    assert_eq!(sessions[0].ended.as_second(), 1_767_261_600);
}

#[test]
fn a_database_with_an_unknown_layout_hides_nothing_else() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    world.database(".local/share/opencode/opencode.db", "CREATE TABLE other (id);");
    world.write(".hermes/state.db", "not a database");
    let lines = [user("2026-01-01T10:00:00Z", "build it"), agent("2026-01-01T10:01:00Z", "Built.")];
    world.claude("personal/app", "s", &lines);
    assert_eq!(world.facts("personal/app").sessions.len(), 1);
}

#[test]
fn a_session_whose_name_could_run_a_command_is_not_continued() {
    let world = World::new();
    world.write("Projects/personal/app/a.txt", "a");
    let lines = [user("2026-01-01T10:00:00Z", "build it"), agent("2026-01-01T10:01:00Z", "Built.")];
    world.claude("personal/app", "x; touch y", &lines);
    assert_eq!(world.facts("personal/app").sessions[0].resume(), None);
}

#[test]
fn a_folder_with_only_dependencies_is_empty() {
    let world = World::new();
    world.write("Projects/personal/app/.venv/lib.py", "");
    assert_eq!(world.facts("personal/app").status, Status::Empty);
}

/// Answers one request with `answer` and returns what was sent.
fn llm(world: &mut World, answer: Value) -> thread::JoinHandle<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    world.sidestack.config.llm.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let reply = json!({"choices": [{"message": {"content": answer.to_string()}}]}).to_string();
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        serde_json::from_slice(&body).unwrap()
    })
}

#[cfg(unix)]
#[test]
fn a_readme_is_written_from_the_projects_own_files() {
    let mut world = World::new();
    for (path, text) in [
        ("src/main.rs", "fn main() {} // the entry"),
        ("Cargo.toml", "name = \"app\"\ntoken = \"abcdefghijkl\""),
        ("Cargo.lock", "locked"),
        ("secrets.json", "hush"),
        (".env", "LOCAL=1"),
        ("node_modules/dep/index.js", "not ours"),
        ("logo.png", "PNG\0"),
    ] {
        world.write(&format!("Projects/personal/app/{path}"), text);
    }
    let outside = world.write("Documents/diary.txt", "dear diary");
    let app = world.dir.path().join("Projects/personal/app");
    std::os::unix::fs::symlink(outside, app.join("diary.txt")).unwrap();
    let server = llm(&mut world, json!({"readme": "# App\n\nRuns.\n\n"}));
    world.sidestack.write_readme(&world.facts("personal/app")).unwrap();
    assert_eq!(fs::read_to_string(app.join("README.md")).unwrap(), "# App\n\nRuns.\n");
    let sent = server.join().unwrap();
    let sent = sent["messages"][1]["content"].as_str().unwrap();
    for there in ["src/main.rs", "// the entry", "name = \"app\"", "[redacted]", "secrets.json", "logo.png"] {
        assert!(sent.contains(there), "{there} is missing:\n{sent}");
    }
    for private in ["abcdefghijkl", "locked", "hush", "LOCAL", "not ours", "diary", "PNG"] {
        assert!(!sent.contains(private), "{private} was sent:\n{sent}");
    }

    let facts = world.facts("personal/app");
    assert_eq!(facts.readme().unwrap().text, "# App\n\nRuns.\n");
    let error = world.sidestack.write_readme(&facts).unwrap_err().to_string();
    assert!(error.contains("README.md already"), "{error}");

    // With git, what it ignores stays here.
    let repo = world.dir.path().join("Projects/personal/repo");
    world.write("Projects/personal/repo/.gitignore", "notes.txt");
    world.write("Projects/personal/repo/notes.txt", "just for me");
    world.write("Projects/personal/repo/a.txt", "for all");
    for i in 0..30 {
        world.write(&format!("Projects/personal/repo/db/{i}.sql"), &"x".repeat(5000));
    }
    world.write("Projects/personal/repo/cmd/app/run.go", "package run");
    run_git(&repo, &["init", "--quiet"]);
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "--quiet", "--message", "Begin with a"]);
    let server = llm(&mut world, json!({"readme": "# Repo"}));
    world.sidestack.write_readme(&world.facts("personal/repo")).unwrap();
    let sent = server.join().unwrap()["messages"][1]["content"].to_string();
    assert!(sent.contains("for all") && sent.contains("Begin with a") && !sent.contains("notes.txt"));
    assert!(sent.contains("package run"), "files that are alike leave room for others");
    assert!(sent.len() < 70_000);

    fs::create_dir(world.dir.path().join("Projects/personal/new")).unwrap();
    let error = world.sidestack.write_readme(&world.facts("personal/new")).unwrap_err().to_string();
    assert!(error.contains("no files"), "{error}");
}

#[test]
fn a_readme_can_have_other_endings_and_the_first_one_counts() {
    let world = World::new();
    world.write("Projects/personal/app/README.rst", "App");
    world.write("Projects/personal/app/readme.txt", "app");
    world.write("Projects/personal/app/AGENTS.md", "Rules");
    let paths: Vec<_> = world.facts("personal/app").docs.into_iter().map(|doc| doc.path).collect();
    assert_eq!(paths, ["README.rst", "AGENTS.md"]);
    let error = world.sidestack.write_readme(&world.facts("personal/app")).unwrap_err().to_string();
    assert!(error.contains("README.rst already"), "{error}");
}

#[cfg(unix)]
#[test]
fn claude_writes_a_readme_only_when_allowed_and_its_errors_are_reported() {
    use std::os::unix::fs::PermissionsExt;
    let mut world = World::new();
    // More than fits into a pipe.
    for i in 0..30 {
        world.write(&format!("Projects/personal/app/{i}.txt"), &format!("ship it {}", "é".repeat(5000)));
    }
    let readme = world.dir.path().join("Projects/personal/app/README.md");
    let command = |name: &str, script: &str| {
        let file = world.write(name, &format!("#!/bin/sh\n{script}\n"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let reply = json!({"is_error": false, "structured_output": {"readme": "# Fine"}});
    let seen = world.dir.path().join("seen");
    let good = command(
        "good",
        &format!(
            r#"[ -z "$ANTHROPIC_API_KEY" ] || exit 1; cat > '{}'; echo noise; echo '{reply}'"#,
            seen.display()
        ),
    );
    // Somebody else writes one meanwhile.
    let late =
        command("late", &format!("cat > /dev/null; echo mine > '{}'; echo '{reply}'", readme.display()));
    // Quits without reading its input, as a logged-out `claude` may.
    let bad = command("bad", r#"echo '{"is_error": true, "result": "Please log in"}'; exit 1"#);
    let facts = world.facts("personal/app");
    world.sidestack.config.llm.provider = Provider::ClaudeCode;

    world.sidestack.config.llm.command = good;
    let error = world.sidestack.write_readme(&facts).unwrap_err().to_string();
    assert!(error.contains("allow_remote") && !seen.exists(), "{error}");
    world.sidestack.config.llm.allow_remote = true;
    for login_shell in [false, true] {
        world.sidestack.config.llm.login_shell = login_shell;
        world.sidestack.write_readme(&facts).unwrap();
        assert_eq!(fs::read_to_string(&readme).unwrap(), "# Fine\n");
        assert!(fs::read_to_string(&seen).unwrap().contains("ship it"));
        fs::remove_file(&seen).unwrap();
        fs::remove_file(&readme).unwrap();
    }

    world.sidestack.config.llm.command = bad;
    let error = world.sidestack.write_readme(&facts).unwrap_err().to_string();
    assert!(error.contains("Please log in"), "{error}");
    world.sidestack.config.llm.command = "/missing/claude".into();
    assert!(world.sidestack.write_readme(&facts).is_err());
    world.sidestack.config.llm.provider = Provider::Nobody;
    let error = world.sidestack.write_readme(&facts).unwrap_err().to_string();
    assert!(error.contains("no LLM") && !readme.exists(), "{error}");

    world.sidestack.config.llm.provider = Provider::ClaudeCode;
    world.sidestack.config.llm.command = late;
    assert!(world.sidestack.write_readme(&facts).is_err());
    assert_eq!(fs::read_to_string(&readme).unwrap(), "mine\n");
}

#[test]
fn project_data_stays_on_this_computer_unless_allowed() {
    let mut world = World::new();
    world.write("Projects/personal/app/TODO.md", "- [ ] ship it");
    let facts = world.facts("personal/app");
    for url in
        ["https://api.example.com/v1", "http://localhost@example.com/v1", "http://localhost.example.com/v1"]
    {
        world.sidestack.config.llm.base_url = url.into();
        let error = world.sidestack.write_readme(&facts).unwrap_err().to_string();
        assert!(error.contains("allow_remote"), "{url}: {error}");
    }
}

#[test]
fn changing_a_setting_keeps_the_rest_of_the_file() {
    let world = World::new();
    let file = world.write(
        "dotfiles/config.json",
        r#"{"folders": ["~/mine"], "llm": {"model": "m", "allow_remote": true}}"#,
    );
    let link = world.dir.path().join(".config/sidestack/config.json");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&file, &link).unwrap();

    let changes = json!({"reminder": {"day": "monday", "time": "09:30"}, "llm": {"model": null}});
    let config = world.sidestack.change_config(changes).unwrap().config;
    assert_eq!((config.reminder.day, config.reminder.time_label().as_str()), (Day::Monday, "09:30"));
    assert_eq!((&config.folders[..], config.llm.allow_remote), (&["~/mine".to_owned()][..], true));
    assert_eq!(config.llm.model, Config::default().llm.model);
    let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        written,
        json!({"folders": ["~/mine"], "llm": {"allow_remote": true},
               "reminder": {"day": "monday", "time": "09:30"}})
    );
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());

    let before = fs::read_to_string(&file).unwrap();
    for bad in [
        json!({"reminder": {"time": "25:00"}}),
        json!({"reminder": {"day": "someday"}}),
        json!({"projects": ["~/mine/app"]}),
    ] {
        assert!(world.sidestack.change_config(bad).is_err());
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn a_reminder_is_due_once_after_its_time() {
    let zoned = |text: &str| text.parse::<ZonedDateTime>().unwrap();
    let reminder = Reminder::default(); // Fridays at 16:00. 2026-01-09 is a Friday.
    let due = |last: &str, now: &str| {
        let mut log = Log::default();
        log.restart(zoned(last).timestamp());
        reminder::is_due(&reminder, &log, &zoned(now)).unwrap()
    };
    let berlin = |time: &str| format!("{time}[Europe/Berlin]");
    let last = berlin("2026-01-02T16:00:00");
    assert!(!due(&last, &berlin("2026-01-09T15:59:00")));
    assert!(due(&last, &berlin("2026-01-09T16:00:00")));
    // The Mac was off on Friday, or for weeks.
    assert!(due(&last, &berlin("2026-01-12T08:00:00")));
    assert!(due(&last, &berlin("2026-02-04T08:00:00")));
    assert!(!due(&berlin("2026-02-04T08:00:00"), &berlin("2026-02-06T15:00:00")));
    // Summer time began in between.
    assert!(!due(&berlin("2026-03-27T16:00:00"), &berlin("2026-04-03T15:30:00")));
    assert!(due(&berlin("2026-03-27T16:00:00"), &berlin("2026-04-03T16:00:00")));

    let now = zoned(&berlin("2026-01-09T17:00:00"));
    assert!(!reminder::is_due(&reminder, &Log::default(), &now).unwrap());
    let off = Reminder { enabled: false, ..reminder };
    let mut log = Log::default();
    log.restart(zoned(&last).timestamp());
    assert!(!reminder::is_due(&off, &log, &now).unwrap());
}

#[test]
fn reminders_take_turns_among_projects_left_hanging() {
    let world = World::new();
    let now = Timestamp::now();
    let touched = |path: &str, text: &str, days: u64| {
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
        let file = world.write(&format!("Projects/{path}"), text);
        fs::File::options().write(true).open(file).unwrap().set_modified(then).unwrap();
    };
    for (path, days) in [("personal/a", 10), ("personal/b", 20), ("personal/twin", 30), ("personal/d", 90)] {
        touched(&format!("{path}/file"), "", days);
    }
    touched("playground/twin/file", "", 2);
    let all = world.scan();
    let mut log = Log::default();
    let names = |log: &Log| -> Vec<String> {
        reminder::choose(&all, log, now).iter().map(|f| f.project.key()).collect()
    };
    assert_eq!(names(&log), ["personal/a", "personal/b", "personal/twin"]);
    let message = reminder::message(&reminder::choose(&all, &log, now), &all, now).unwrap();
    assert_eq!((message.title.as_str(), message.project.as_str()), ("3 projects left hanging", "personal/a"));
    assert!(message.body.starts_with("a: 10 days ago, no git\n"), "{}", message.body);
    assert!(message.body.contains("personal/twin: 30 days ago"), "{}", message.body);

    log.record(reminder::choose(&all, &log, now).into_iter().map(|f| &f.project), now);
    assert_eq!(names(&log), ["personal/d", "personal/a", "personal/b"]);
    log.save(&world.dir.path().join("data")).unwrap();
    assert_eq!(names(&Log::load(&world.dir.path().join("data")).unwrap()), names(&log));
    assert!(reminder::message::<Facts>(&[], &all, now).is_none());
}
