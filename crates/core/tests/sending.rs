//! Pushing to a stand-in for GitHub, which has a real repository and checks who asks.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use aws_lc_rs::signature::{KeyPair, RSA_PKCS1_2048_8192_SHA256, RsaKeyPair, UnparsedPublicKey};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sidestack_core::Sidestack;
use sidestack_core::github::Site;
use sidestack_core::sending::{Proposal, Sent};
use tempfile::TempDir;

const NEW: Option<Proposal> = Some(Proposal { title: "Add login", body: "- Keeps the session" });

struct GitHub {
    /// Has the repository `zoe/app.git`.
    repositories: PathBuf,
    /// The public key of the app.
    key: Vec<u8>,
    /// What the app may do where it is installed. `None` when it isn't.
    rights: Option<Value>,
    /// What it asks for.
    asks_for: Value,
    pulls: Vec<Value>,
    /// What it tells about merging.
    standing: Value,
    /// Why it merges nothing.
    objection: Option<String>,
    merges: Vec<Value>,
}

struct Request {
    method: String,
    path: String,
    query: String,
    kind: String,
    login: String,
    body: Vec<u8>,
}

fn read(stream: &TcpStream) -> Request {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).unwrap() > 0 {}
    let field = |name: &str| {
        let mut fields = head.lines().filter_map(|line| line.split_once(": "));
        fields.find(|(field, _)| field.eq_ignore_ascii_case(name)).map_or("", |(_, value)| value).to_owned()
    };
    let mut first = head.split(' ');
    let method = first.next().unwrap().to_owned();
    let (path, query) = first.next().map(|path| path.split_once('?').unwrap_or((path, ""))).unwrap();
    let mut body = vec![0; field("content-length").parse().unwrap_or(0)];
    reader.read_exact(&mut body).unwrap();
    let (path, query) = (path.to_owned(), query.to_owned());
    Request { method, path, query, kind: field("content-type"), login: field("authorization"), body }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
    let out = Command::new("git").args(who).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

impl GitHub {
    /// Whether the app has signed this, and may ask with it.
    fn is_app(&self, login: &str) -> bool {
        let Some((text, signature)) = login.strip_prefix("Bearer ").and_then(|pass| pass.rsplit_once('.'))
        else {
            return false;
        };
        let decode = |part: &str| BASE64_URL_SAFE_NO_PAD.decode(part).unwrap();
        let claims: Value = serde_json::from_slice(&decode(text.split_once('.').unwrap().1)).unwrap();
        let length = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
        let key = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, &self.key);
        key.verify(text.as_bytes(), &decode(signature)).is_ok() && claims["iss"] == "Iv1" && length <= 600
    }

    fn answer(&mut self, request: &Request) -> (u16, Value) {
        let repository = "/api/repos/zoe/app";
        let page = request.path.strip_prefix(repository);
        if request.path.starts_with("/api/app") || page == Some("/installation") {
            return if self.is_app(&request.login) {
                self.app(request)
            } else {
                (401, json!({"message": "Who?"}))
            };
        }
        if request.login != "Bearer bot-token" {
            return (401, json!({"message": "Bad credentials"}));
        }
        if request.path == "/api/graphql" {
            let asked: Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(
                asked["variables"],
                json!({"owner": "zoe", "name": "app", "number": 12, "user": "zoe"})
            );
            return (200, json!({"data": {"repository": self.standing}}));
        }
        match (&*request.method, page) {
            ("GET", Some("")) => (200, json!({"default_branch": "main"})),
            ("GET", Some("/pulls")) => {
                let head = request.query.split_once("head=zoe:").unwrap().1;
                let is_it = |pull: &&Value| pull["head"] == head;
                (200, self.pulls.iter().filter(is_it).cloned().collect())
            }
            ("POST", Some("/pulls")) => {
                let mut pull: Value = serde_json::from_slice(&request.body).unwrap();
                pull["number"] = json!(self.pulls.len() + 1);
                pull["html_url"] = json!(format!("https://github.com/zoe/app/pull/{}", self.pulls.len() + 1));
                self.pulls.push(pull.clone());
                (201, pull)
            }
            ("PUT", Some("/pulls/12/merge")) => match &self.objection {
                Some(why) => (405, json!({"message": why})),
                None => {
                    self.merges.push(serde_json::from_slice(&request.body).unwrap());
                    (200, json!({"merged": true}))
                }
            },
            ("GET", Some(page)) if page.starts_with("/git/ref/heads/") => {
                match self.head_of(&page["/git/ref/heads/".len()..]) {
                    Some(head) => (200, json!({"object": {"sha": head}})),
                    None => (404, json!({"message": "Not Found"})),
                }
            }
            _ => (404, json!({"message": "Not Found"})),
        }
    }

    fn app(&self, request: &Request) -> (u16, Value) {
        match (&self.rights, &*request.path) {
            (_, "/api/app") => (200, json!({"permissions": self.asks_for})),
            (Some(_), "/api/app/installations/7/access_tokens") => {
                let wanted: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(wanted["repositories"], json!(["app"]));
                (201, json!({"token": "bot-token"}))
            }
            (Some(rights), _) => {
                let page = "https://github.com/settings/installations/7";
                (200, json!({"id": 7, "html_url": page, "permissions": rights}))
            }
            (None, _) => (404, json!({"message": "Not Found"})),
        }
    }

    fn head_of(&self, branch: &str) -> Option<String> {
        let refs = git(
            &self.repositories.join("zoe/app.git"),
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        );
        let name = format!("refs/heads/{branch} ");
        refs.lines().find_map(|line| line.strip_prefix(&name)).map(str::to_owned)
    }

    /// What git gets, from its own server.
    fn repository(&self, request: &Request) -> Vec<u8> {
        if request.login != format!("Basic {}", BASE64_STANDARD.encode("x-access-token:bot-token")) {
            return b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic\r\nContent-Length: 0\r\n\r\n"
                .into();
        }
        let mut server = Command::new("git")
            .arg("http-backend")
            .env("GIT_PROJECT_ROOT", &self.repositories)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("REMOTE_USER", "bot")
            .env("PATH_INFO", &request.path)
            .env("QUERY_STRING", &request.query)
            .env("REQUEST_METHOD", &request.method)
            .env("CONTENT_TYPE", &request.kind)
            .env("CONTENT_LENGTH", request.body.len().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        server.stdin.take().unwrap().write_all(&request.body).unwrap();
        let out = server.wait_with_output().unwrap().stdout;
        [b"HTTP/1.1 200 OK\r\nConnection: close\r\n", &*out].concat()
    }

    fn serve(&mut self, mut stream: TcpStream) {
        let request = read(&stream);
        let answer = if request.path.starts_with("/zoe/app.git/") {
            self.repository(&request)
        } else {
            let (status, body) = self.answer(&request);
            let body = body.to_string();
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close", body.len());
            format!("{head}\r\n\r\n{body}").into_bytes()
        };
        let _ = stream.write_all(&answer);
    }
}

struct World {
    dir: TempDir,
    sidestack: Sidestack,
    github: Arc<Mutex<GitHub>>,
}

impl World {
    /// The project `app` with a commit on `main`, which GitHub has, too. The user has connected GitHub.
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        // Made up here, as a key that is written out would be found in this repository.
        let key = home.join("key");
        let make = ["-q", "-t", "rsa", "-b", "2048", "-m", "PEM", "-N", "", "-f"];
        assert!(Command::new("ssh-keygen").args(make).arg(&key).status().unwrap().success());
        let pem = fs::read_to_string(&key).unwrap();
        let lines: String = pem.lines().filter(|line| !line.starts_with("---")).collect();
        let pair = RsaKeyPair::from_der(&BASE64_STANDARD.decode(lines).unwrap()).unwrap();

        let app =
            json!({"id": 7, "slug": "zoe-agents", "client_id": "Iv1", "client_secret": "secret", "pem": pem});
        let login = json!({"app": app, "port": 0, "user": null});
        fs::create_dir_all(home.join("data")).unwrap();
        fs::write(home.join("data/github.json"), login.to_string()).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let github = Arc::new(Mutex::new(GitHub {
            repositories: home.join("github"),
            key: pair.public_key().as_ref().to_vec(),
            rights: Some(json!({"contents": "write", "pull_requests": "write", "metadata": "read"})),
            asks_for: json!({"contents": "read", "pull_requests": "write"}),
            pulls: Vec::new(),
            standing: Value::Null,
            objection: None,
            merges: Vec::new(),
        }));
        let server = github.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                server.lock().unwrap().serve(stream);
            }
        });
        let config = serde_json::from_value(json!({"folders": ["~/code"]})).unwrap();
        let mut sidestack = Sidestack::new(config, home.clone(), home.join("data"));
        sidestack.site = Site::at(&address);

        fs::create_dir_all(home.join("github/zoe/app.git")).unwrap();
        git(&home.join("github/zoe/app.git"), &["init", "-q", "--bare", "-b", "main"]);
        fs::create_dir_all(home.join("code/app")).unwrap();
        let world = World { dir, sidestack, github };
        world.git(&["init", "-qb", "main"]);
        world.git(&["remote", "add", "origin", "git@github.com:zoe/app.git"]);
        world.commit("First", "one");
        world.push_main();
        world
    }

    fn app(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join("code/app")
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.app(), args)
    }

    fn commit(&self, subject: &str, text: &str) {
        fs::write(self.app().join("a.txt"), text).unwrap();
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", subject]);
    }

    /// As the user does it.
    fn push_main(&self) {
        self.git(&["push", "-q", "../../github/zoe/app.git", "main"]);
        self.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    }

    fn send(&self, proposal: Option<Proposal>) -> Result<Sent, String> {
        let facts = self.sidestack.facts_at(&self.app()).unwrap();
        self.sidestack.send(&facts, proposal).map_err(|e| format!("{e:#}"))
    }

    /// Why nothing is sent.
    fn refusal(&self, proposal: Option<Proposal>) -> String {
        let before = self.on_github();
        let why = self.send(proposal).unwrap_err();
        assert_eq!(self.on_github(), before, "{why}");
        why
    }

    /// All branches and tags there, and how many pull requests.
    fn on_github(&self) -> (String, usize) {
        let refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
        let refs = git(&self.dir.path().join("github/zoe/app.git"), &refs);
        (refs, self.github.lock().unwrap().pulls.len())
    }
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
    assert!(world.refusal(None).contains("has no open pull request"));

    let sent = world.send(NEW).unwrap();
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
    let sent = world.send(None).unwrap();
    assert_eq!((sent.number, sent.is_new, sent.commits), (1, false, 1));
    world.commit("Once more", "four");
    assert!(!world.send(NEW).unwrap().is_new);
    assert_eq!(world.github.lock().unwrap().pulls.len(), 1);

    // What is on GitHub isn't overwritten.
    world.git(&["commit", "-q", "--amend", "-m", "Rewritten"]);
    let why = world.refusal(None);
    assert!(why.contains("git push failed") && !why.contains("bot-token"), "{why}");
}

#[test]
fn what_is_the_users_to_publish_stays_here() {
    let world = World::new();
    assert!(world.refusal(NEW).contains("main is the user's to push"));

    // The user hasn't pushed this one.
    world.commit("Not yet public", "secret plan");
    world.git(&["switch", "-qc", "work"]);
    world.commit("Work", "two");
    let why = world.refusal(NEW);
    assert!(why.contains("contains 1 commit of main that GitHub doesn't have"), "{why}");
    world.push_main();

    // A token stays in the history, also when it is gone from the file.
    let token = format!("ghp_{}", "q7Rk2mXv9TzB4nLw".repeat(3));
    world.commit("Deploy", &format!("TOKEN={token}"));
    world.commit("Take it out", "");
    let why = world.refusal(NEW);
    assert!(why.contains("GitHub token") && why.contains("a.txt") && !why.contains(&token[8..20]), "{why}");
    world.git(&["reset", "-q", "--hard", "HEAD~2"]);

    // Somebody else's branch, such as the pages of a website.
    world.git(&["push", "-q", "../../github/zoe/app.git", "main:refs/heads/work"]);
    assert!(world.refusal(NEW).contains("GitHub has a branch work already"));
    world.git(&["switch", "-qc", "other"]);
    world.send(NEW).unwrap();
    world.git(&["checkout", "-q", "--detach"]);
    assert!(world.refusal(NEW).contains("no branch is checked out"));
}

#[test]
fn an_app_that_may_not_push_says_what_the_user_has_to_do() {
    let world = World::new();
    world.git(&["switch", "-qc", "work"]);
    world.commit("Work", "two");
    world.github.lock().unwrap().rights = Some(json!({"contents": "read", "pull_requests": "write"}));
    let why = world.refusal(NEW);
    assert!(why.contains("doesn't have the right") && why.contains("“Let agents push” turned on"), "{why}");
    assert!(why.contains("/settings/apps/zoe-agents/permissions"), "{why}");
    // The app has it by now, but it isn't accepted.
    world.github.lock().unwrap().asks_for = json!({"contents": "write", "pull_requests": "write"});
    let why = world.refusal(NEW);
    assert!(why.contains("yet to accept") && !why.contains("/permissions"), "{why}");
    assert!(why.contains("https://github.com/settings/installations/7"), "{why}");
    world.github.lock().unwrap().rights = None;
    assert!(world.refusal(NEW).contains("isn't installed on zoe/app"));
    // Another key than the one GitHub knows.
    world.github.lock().unwrap().key[20] ^= 1;
    assert!(world.refusal(NEW).contains("401"));
    world.sidestack.disconnect().unwrap();
    assert!(world.refusal(NEW).contains("GitHub isn't connected"));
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
    let file = world.dir.path().join("data/github.json");
    let mut login: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    login["user"] =
        json!({"name": "zoe", "tokens": {"access": "of-the-user", "refresh": null, "until": null}});
    fs::write(&file, login.to_string()).unwrap();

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
