//! GitHub, with a stand-in for it and for the user's browser.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use sidestack_core::describe::pulls as words;
use sidestack_core::github::pulls::{Found, Verdict};
use sidestack_core::github::{Repository, Site, Visit};
use sidestack_core::{Config, Sidestack};
use tempfile::TempDir;

/// How GitHub answers.
struct Answers {
    /// The token that it accepts, and the one that gets the next.
    access: String,
    refresh: String,
    installations: u32,
    list: Value,
    pull: Value,
    /// `None` when it is too large.
    patch: Option<String>,
    /// All requests, with the token or form of those that have one.
    asked: Vec<String>,
}

struct World {
    dir: TempDir,
    sidestack: Sidestack,
    address: String,
    github: Arc<Mutex<Answers>>,
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all((head + body).as_bytes());
}

impl Answers {
    /// The new tokens for a form, or that it is refused.
    fn tokens(&mut self, form: &str) -> Value {
        if !form.contains("code=signed") && !form.contains(&format!("refresh_token={}", self.refresh)) {
            return json!({"error": "bad_refresh_token"});
        }
        (self.access, self.refresh) = (format!("{}+", self.access), format!("{}+", self.refresh));
        json!({"access_token": self.access, "refresh_token": self.refresh, "expires_in": 28800, "scope": ""})
    }

    fn answer(&mut self, path: &str, token: &str, body: &str) -> (&'static str, String) {
        let app = json!({"id": 7, "slug": "zoe-agents", "client_id": "Iv1", "client_secret": "secret", "pem": "key",
                         "webhook_secret": "unused"});
        let open = match path {
            "/api/app-manifests/created/conversions" => Some(app),
            "/login/oauth/access_token" => Some(self.tokens(&body.replace("%2B", "+"))),
            _ => None,
        };
        if let Some(open) = open {
            return ("200 OK", open.to_string());
        }
        if token != format!("Bearer {}", self.access) {
            return ("401 Unauthorized", json!({"message": "Bad credentials"}).to_string());
        }
        match path {
            "/api/user" => ("200 OK", json!({"login": "zoe"}).to_string()),
            "/api/user/installations" => ("200 OK", json!({"total_count": self.installations}).to_string()),
            "/api/graphql" if body.contains("$number") => ("200 OK", self.pull.to_string()),
            "/api/graphql" => ("200 OK", self.list.to_string()),
            "/api/repos/zoe/app/pulls/12" => match &self.patch {
                Some(patch) => ("200 OK", patch.clone()),
                None => ("406 Not Acceptable", json!({"message": "too large"}).to_string()),
            },
            _ => ("404 Not Found", json!({"message": "Not Found"}).to_string()),
        }
    }

    /// Reads a request and answers it.
    fn serve(&mut self, mut stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = || {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            line.trim_end().to_owned()
        };
        let path = line().split(' ').nth(1).unwrap_or_default().to_owned();
        let (mut token, mut length) = (String::new(), 0);
        loop {
            let field = line();
            match field.split_once(": ") {
                Some((name, value)) if name.eq_ignore_ascii_case("authorization") => token = value.into(),
                Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                    length = value.parse().unwrap();
                }
                Some(_) => {}
                None => break,
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        self.asked.push(path.clone());
        let (status, body) = self.answer(&path, &token, &body);
        respond(&mut stream, status, &body);
    }
}

fn at() -> Repository {
    Repository { owner: "zoe".into(), name: "app".into() }
}

impl World {
    fn new() -> World {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let github = Arc::new(Mutex::new(Answers {
            access: "access".into(),
            refresh: "refresh".into(),
            installations: 0,
            list: Value::Null,
            pull: Value::Null,
            patch: Some(String::new()),
            asked: Vec::new(),
        }));
        let answers = github.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answers.lock().unwrap().serve(stream);
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let mut sidestack = Sidestack::new(Config::default(), dir.path().to_owned(), dir.path().join("data"));
        sidestack.site = Site::at(&address);
        World { dir, sidestack, address, github }
    }

    /// As if the user had connected GitHub before, with a token that ends then.
    fn sign_in(&self, until: Timestamp) {
        let app = json!({"id": 7, "slug": "zoe-agents", "client_id": "Iv1", "client_secret": "secret", "pem": "key"});
        let tokens = json!({"access": "access", "refresh": "refresh", "until": until});
        let login = json!({"app": app, "port": 0, "user": {"name": "zoe", "tokens": tokens}});
        fs::create_dir_all(self.dir.path().join("data")).unwrap();
        fs::write(self.dir.path().join("data/github.json"), login.to_string()).unwrap();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.github.lock().unwrap().asked)
    }

    fn user(&self) -> Option<String> {
        self.sidestack.connection().unwrap().unwrap().user
    }

    /// Connects GitHub while `browser` does what the user would, beginning with the page that opens. Returns what that
    /// tells.
    fn connect<T: Send + 'static>(&self, can_push: bool, browser: fn(&str) -> T) -> (anyhow::Result<()>, T) {
        let (tell, told) = mpsc::channel();
        let browse = |page: &str| {
            let (page, tell) = (page.to_owned(), tell.clone());
            thread::spawn(move || tell.send(browser(&page)));
            Ok(())
        };
        let visit = Visit { owner: "zoe", can_push, browse: &browse, is_awaited: &|| true };
        let result = self.sidestack.connect(&visit);
        (result, told.recv().unwrap())
    }
}

/// What a browser gets: the status, where it leads, and the page.
fn get(address: &str, host: Option<&str>) -> (String, String, String) {
    let (here, path) = address.strip_prefix("http://").unwrap().split_once('/').unwrap();
    let mut stream = TcpStream::connect(here).unwrap();
    let host = host.unwrap_or(here);
    stream.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()).unwrap();
    let mut answer = String::new();
    // Without an answer, the connection is just closed.
    let _ = stream.read_to_string(&mut answer);
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or_default();
    let status = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let to = head.lines().find_map(|line| line.strip_prefix("Location: ")).unwrap_or_default().to_owned();
    (status, to, body.to_owned())
}

/// The part of `text` between two others.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    text.split_once(start).unwrap().1.split_once(end).unwrap().0
}

/// Allows on GitHub what the page `address` asks for. Returns what the browser gets then.
fn allow(address: &str) -> (String, String, String) {
    let back = between(address, "redirect_uri=", "&").replace("%3A", ":").replace("%2F", "/");
    let state = address.split_once("&state=").unwrap().1;
    get(&format!("{back}?code=signed&state={state}"), None)
}

#[test]
fn the_user_creates_an_app_and_signs_in_with_their_browser() {
    let world = World::new();
    assert_eq!(world.sidestack.connection().unwrap(), None);
    assert!(world.sidestack.pulls(&at()).unwrap_err().to_string().contains("isn't connected"));

    let (result, told) = world.connect(false, |page| {
        let form = get(page, None).2;
        let foreign = get(page, Some("evil.example")).0;
        let settings = between(&form, "value=\"", "\"").replace("&quot;", "\"");
        let settings: Value = serde_json::from_str(&settings).unwrap();
        let state = between(&form, "new?state=", "\"").to_owned();
        let back = settings["redirect_url"].as_str().unwrap().to_owned();
        let strangers =
            ["?code=created", "?code=created&state=guessed", ""].map(|q| get(&format!("{back}{q}"), None).0);
        let (status, sign_in, _) = get(&format!("{back}?code=created&state={state}"), None);
        let (_, install, _) = allow(&sign_in);
        (settings, foreign, strangers, status, sign_in, install)
    });
    result.unwrap();
    let (settings, foreign, strangers, status, sign_in, install) = told;
    assert_eq!((&settings["name"], &settings["public"]), (&json!("zoe-agents"), &json!(false)));
    assert_eq!(settings["default_permissions"], json!({"contents": "read", "pull_requests": "write"}));
    assert_eq!(settings["hook_attributes"]["active"], json!(false));
    assert_eq!((&*foreign, strangers), ("", ["404"; 3].map(String::from)), "only GitHub gets further");
    assert_eq!(status, "303");
    assert!(sign_in.starts_with(&format!("{}/login/oauth/authorize?client_id=Iv1&", world.address)));
    // It isn't installed anywhere yet.
    assert_eq!(install, format!("{}/apps/zoe-agents/installations/new", world.address));

    let connection = world.sidestack.connection().unwrap().unwrap();
    assert_eq!((connection.user.as_deref(), &*connection.app), (Some("zoe"), "zoe-agents"));
    let file = world.dir.path().join("data/github.json");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    // To sign in again, the app is there already.
    world.github.lock().unwrap().installations = 1;
    world.asked();
    let (result, (first, last)) = world.connect(false, |page| (page.to_owned(), allow(page)));
    result.unwrap();
    assert!(first.contains("/login/oauth/authorize?") && last.2.contains("GitHub is connected"));
    assert!(!world.asked().iter().any(|path| path.contains("manifests")));

    world.sidestack.disconnect().unwrap();
    assert!(!file.exists() && world.sidestack.connection().unwrap().is_none());
    world.sidestack.disconnect().unwrap();

    // An app for agents, too.
    let (result, rights) = world.connect(true, |page| {
        let form = get(page, None).2;
        let settings = between(&form, "value=\"", "\"").replace("&quot;", "\"");
        let settings: Value = serde_json::from_str(&settings).unwrap();
        let (state, back) = (between(&form, "new?state=", "\""), settings["redirect_url"].as_str().unwrap());
        allow(&get(&format!("{back}?code=created&state={state}"), None).1);
        settings["default_permissions"].clone()
    });
    result.unwrap();
    assert_eq!(rights, json!({"contents": "write", "pull_requests": "write"}));
}

#[test]
fn a_user_who_declines_or_gives_up_is_not_connected() {
    let world = World::new();
    world.sign_in(Timestamp::now());
    let (result, page) = world.connect(false, |page| {
        let back = between(page, "redirect_uri=", "&").replace("%3A", ":").replace("%2F", "/");
        let state = page.split_once("&state=").unwrap().1;
        get(&format!("{back}?error=access_denied&state={state}"), None).2
    });
    assert_eq!(result.unwrap_err().to_string(), "it wasn't allowed on GitHub");
    assert!(page.contains("didn't work"));

    let visit = Visit { owner: "zoe", can_push: false, browse: &|_| Ok(()), is_awaited: &|| false };
    world.sidestack.connect(&visit).unwrap();
    assert!(world.asked().is_empty());
}

fn actor(login: &str, kind: &str) -> Value {
    json!({"login": login, "__typename": kind})
}

fn summary(number: u64, title: &str) -> Value {
    json!({
        "number": number, "title": title, "url": format!("https://github.com/zoe/app/pull/{number}"),
        "state": "OPEN", "is_draft": false, "updated": "2026-01-01T10:00:00Z", "added": 3, "removed": 1,
        "head": "login", "base": "main", "decision": null, "author": actor("zoe", "User"),
        "open_threads": {"nodes": [{"is_resolved": true}, {"is_resolved": false}]},
    })
}

fn said(author: Value, minute: u32, verdict: Option<&str>, body: &str) -> Value {
    let mut said = json!({"author": author, "time": format!("2026-01-01T10:{minute:02}:00Z"), "body": body});
    if let Some(verdict) = verdict {
        said["verdict"] = json!(verdict);
    }
    said
}

fn nodes(count: usize, nodes: &[Value]) -> Value {
    json!({"totalCount": count, "nodes": nodes})
}

#[test]
fn open_pull_requests_are_listed_with_how_they_stand() {
    let world = World::new();
    world.sign_in(Timestamp::now() + SignedDuration::from_hours(8));
    let mut draft = summary(13, "Try\u{1b}[31m it");
    draft["is_draft"] = json!(true);
    draft["decision"] = json!("CHANGES_REQUESTED");
    draft["open_threads"] = json!({"nodes": []});
    draft["author"] = Value::Null;
    let mut quiet = summary(14, "Update");
    quiet["open_threads"] = json!({"nodes": []});
    quiet["author"] = actor("dependabot", "Bot");
    let pulls = nodes(60, &[summary(12, "Add login"), draft, quiet]);
    world.github.lock().unwrap().list = json!({"data": {"repository": {"pulls": pulls}}});

    let Found::Open { pulls, count } = world.sidestack.pulls(&at()).unwrap() else { panic!("it is hidden") };
    assert_eq!(words::open(count, pulls.len()), "60 pull requests are open. These are the latest 3.");
    let now = "2026-01-01T12:00:00Z".parse().unwrap();
    assert_eq!(words::about(&pulls[0], now), "#12 · zoe · login → main · 2 hours ago · +3 −1");
    let standing: Vec<String> = pulls.iter().map(words::standing).collect();
    assert_eq!(standing, ["1 open thread", "draft · changes requested", ""]);
    assert_eq!(
        (&*pulls[1].title, &*pulls[1].author, &*pulls[2].author),
        ("Try[31m it", "ghost", "dependabot[bot]")
    );

    for kind in ["NOT_FOUND", "FORBIDDEN"] {
        let hidden = json!({"data": {"repository": null}, "errors": [{"type": kind, "message": "No"}]});
        world.github.lock().unwrap().list = hidden;
        assert!(matches!(world.sidestack.pulls(&at()).unwrap(), Found::Hidden));
    }
    world.github.lock().unwrap().list = json!({"errors": [{"message": "Something\u{7} broke"}]});
    let why = world.sidestack.pulls(&at()).unwrap_err().to_string();
    assert_eq!(why, "GitHub answered: Something broke");
}

#[test]
fn a_pull_request_has_its_changes_and_all_that_was_said() {
    let world = World::new();
    world.sign_in(Timestamp::now() + SignedDuration::from_hours(8));
    let zoe = || actor("zoe", "User");
    let thread = |id: &str, line: Value, is_resolved: bool, comments: Value| {
        json!({"id": id, "path": "src/a.rs", "line": line, "original_line": 4, "side": "RIGHT",
               "is_resolved": is_resolved, "is_outdated": line.is_null(), "comments": comments})
    };
    let mut pull = summary(12, "Add login");
    pull["body"] = json!("Closes #3.");
    pull["comments"] = nodes(2, &[said(zoe(), 5, None, "Ready")]);
    pull["reviews"] = nodes(
        3,
        &[
            said(zoe(), 1, Some("COMMENTED"), ""),
            said(zoe(), 9, Some("APPROVED"), ""),
            said(zoe(), 2, Some("COMMENTED"), "Nearly"),
        ],
    );
    let two = nodes(4, &[said(zoe(), 1, Some("SUBMITTED"), "Why?"), said(zoe(), 2, Some("PENDING"), "So.")]);
    let one = nodes(1, &[said(zoe(), 1, Some("SUBMITTED"), "Gone")]);
    pull["threads"] = nodes(2, &[thread("a", json!(2), true, two), thread("b", Value::Null, false, one)]);
    {
        let mut github = world.github.lock().unwrap();
        github.pull = json!({"data": {"repository": {"pull": pull}}});
        github.patch = Some("diff --git a/src/a.rs b/src/a.rs\n".into());
    }

    let read = world.sidestack.pull(&at(), 12).unwrap();
    assert_eq!(
        (&*read.body, read.patch.as_deref()),
        ("Closes #3.", Some("diff --git a/src/a.rs b/src/a.rs\n"))
    );
    let now = "2026-01-01T10:30:00Z".parse().unwrap();
    let comments: Vec<String> =
        read.comments.iter().map(|one| format!("{}: {}", words::comment(one, now), one.body)).collect();
    let expected = ["zoe · just now: Nearly", "zoe · just now: Ready", "zoe · just now · approved: "];
    assert_eq!(comments, expected, "a review without words is only in its threads");
    assert_eq!(read.threads[0].comments()[1].verdict, Verdict::Pending);
    let places: Vec<String> = read.threads.iter().map(words::place).collect();
    assert_eq!(places, ["src/a.rs:2, resolved", "src/a.rs:4, changed since"]);
    assert_eq!(words::resolved(&read.threads[0]), "Resolved · 2 comments");
    assert_eq!(read.left_out, 3);

    world.github.lock().unwrap().patch = None;
    assert_eq!(world.sidestack.pull(&at(), 12).unwrap().patch, None);
    world.github.lock().unwrap().pull =
        json!({"data": {"repository": {"pull": null}}, "errors": [{"type": "NOT_FOUND", "message": "No"}]});
    assert_eq!(world.sidestack.pull(&at(), 12).unwrap_err().to_string(), "GitHub doesn't show it anymore");
}

#[test]
fn a_login_is_renewed_until_github_refuses_it() {
    let world = World::new();
    let list = json!({"data": {"repository": {"pulls": nodes(0, &[])}}});
    world.github.lock().unwrap().list = list;
    let read = || world.sidestack.pulls(&at());
    let renewed = ["/login/oauth/access_token", "/api/graphql"];

    // It ends soon.
    world.sign_in(Timestamp::now() + SignedDuration::from_mins(1));
    read().unwrap();
    assert_eq!(world.asked(), renewed);
    read().unwrap();
    assert_eq!(world.asked(), ["/api/graphql"], "the new one is good for a while");

    // Each one that gets a new one works once, so two at the same time must not both use it.
    world.github.lock().unwrap().access = "other".into();
    thread::scope(|scope| {
        for reader in [scope.spawn(read), scope.spawn(read)] {
            reader.join().unwrap().unwrap();
        }
    });
    let asked = world.asked();
    assert_eq!(asked.iter().filter(|path| **path == renewed[0]).count(), 1, "{asked:?}");

    // Without a connection, the login stays.
    let mut offline = world.sidestack.clone();
    offline.site = Site::at("http://127.0.0.1:9");
    assert!(offline.pulls(&at()).is_err() && world.user().is_some());

    // The user has taken it back on GitHub.
    (world.github.lock().unwrap().access, world.github.lock().unwrap().refresh) = ("no".into(), "no".into());
    let why = read().unwrap_err().to_string();
    assert_eq!((&*why, world.user()), ("GitHub wants you to sign in again", None));
    world.asked();
    assert!(read().is_err() && world.asked().is_empty());
}
