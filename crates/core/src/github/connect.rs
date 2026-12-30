//! Connecting GitHub. In their browser, the user creates an app, allows it to act for them and chooses its repositories.
//! After the first two, GitHub leads the browser back to this computer, where Sidestack waits for it.

use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;

use super::GitHub;
use super::http::{self, agent};
use super::login::{Login, User};

const HOMEPAGE: &str = env!("CARGO_PKG_REPOSITORY");
/// GitHub allows as much for creating an app.
const LIMIT: Duration = Duration::from_secs(3600);
/// Between two looks whether the browser is there.
const PAUSE: Duration = Duration::from_millis(100);
/// Characters that GitHub allows for the name of an app.
const NAME: usize = 34;
/// Bytes of a request that are read.
const REQUEST: u64 = 16 << 10;

/// What connecting needs from the user.
pub struct Visit<'a> {
    /// Whose repositories it is for. The app is named after them, unless the user changes that.
    pub owner: &'a str,
    /// Whether a new app gets the right to push, for agents.
    pub can_push: bool,
    /// Opens a page in the browser.
    pub browse: &'a dyn Fn(&str) -> Result<()>,
    /// Whether they still want to.
    pub is_awaited: &'a dyn Fn() -> bool,
}

/// What the browser gets.
enum Answer {
    Page(String),
    /// Leads to another page.
    Lead(String),
    Nothing,
}

/// Leads the user through all of it.
struct Guide<'a> {
    github: &'a GitHub<'a>,
    owner: &'a str,
    can_push: bool,
    login: Option<Login>,
    port: u16,
    /// This computer, as the browser finds it.
    here: String,
    /// Comes back with all that GitHub sends, and nobody else knows it.
    state: String,
    has_signed_in: bool,
}

impl GitHub<'_> {
    /// Connects GitHub, or signs in again when there is an app already. Returns once the user has signed in, or doesn't
    /// want to anymore.
    pub fn connect(&self, visit: &Visit) -> Result<()> {
        let login = self.login()?;
        let port = login.as_ref().map_or(0, |login| login.port);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).with_context(|| {
            format!("GitHub leads back to port {port} on this computer, which can't be opened")
        })?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let here = format!("http://127.0.0.1:{port}");
        let Visit { owner, can_push, .. } = *visit;
        let state = random()?;
        let mut guide =
            Guide { github: self, owner, can_push, login, port, here, state, has_signed_in: false };
        (visit.browse)(&guide.first_page())?;
        let start = Instant::now();
        while (visit.is_awaited)() && !guide.has_signed_in {
            match listener.accept() {
                Ok((stream, _)) => guide.serve(&stream)?,
                Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(PAUSE),
                Err(e) => return Err(e.into()),
            }
            if start.elapsed() > LIMIT {
                bail!("GitHub didn't lead back within an hour");
            }
        }
        Ok(())
    }
}

impl Guide<'_> {
    fn first_page(&self) -> String {
        self.login.as_ref().map_or_else(|| format!("{}/", self.here), |login| self.sign_in_page(login))
    }

    fn sign_in_page(&self, login: &Login) -> String {
        let back = self.sign_in_address().replace(':', "%3A").replace('/', "%2F");
        let (web, app) = (&self.github.site.web, &login.app.client_id);
        format!("{web}/login/oauth/authorize?client_id={app}&redirect_uri={back}&state={}", self.state)
    }

    fn sign_in_address(&self) -> String {
        format!("{}/signed-in", self.here)
    }

    /// Answers a request of the browser.
    fn serve(&mut self, mut stream: &TcpStream) -> Result<()> {
        // Browsers also open connections that they don't use.
        let Some(path) = asked(stream, &self.here) else { return Ok(()) };
        let answer = self.answer(&path);
        let shown = match &answer {
            Ok(answer) => answer.http(),
            Err(_) => Answer::Page(page("That didn't work. Sidestack tells you why.")).http(),
        };
        // The browser can be gone by now, which changes nothing about what came of it.
        let _ = stream.write_all(shown.as_bytes());
        answer.map(drop)
    }

    fn answer(&mut self, path: &str) -> Result<Answer> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let value = |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='));
        match path {
            "/" if self.login.is_none() => return Ok(Answer::Page(self.form())),
            _ if value("state") != Some(&self.state) => return Ok(Answer::Nothing),
            _ => {}
        }
        // It becomes a part of an address.
        let is_plain = |code: &&str| code.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
        match (path, value("code").filter(is_plain)) {
            ("/created", Some(code)) => self.create(code),
            ("/signed-in", Some(code)) => self.sign_in(code),
            ("/signed-in", None) => bail!("it wasn't allowed on GitHub"),
            _ => Ok(Answer::Nothing),
        }
    }

    /// Hands the settings of the new app to GitHub, which only takes them from a form.
    fn form(&self) -> String {
        let name: String = self.owner.chars().take(NAME - "-agents".len()).collect();
        let settings = json!({
            "name": format!("{name}-agents"),
            "url": HOMEPAGE,
            "description": "Shows pull requests in Sidestack.",
            // Nothing is sent there.
            "hook_attributes": {"url": HOMEPAGE, "active": false},
            "redirect_url": format!("{}/created", self.here),
            "callback_urls": [self.sign_in_address()],
            "public": false,
            "default_permissions": {
                "contents": if self.can_push { "write" } else { "read" },
                "pull_requests": "write",
            },
        });
        let settings = settings.to_string().replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
        page(&format!(
            "<form method=\"post\" action=\"{}/settings/apps/new?state={}\">\
             <input type=\"hidden\" name=\"manifest\" value=\"{settings}\"><button>Go on to GitHub</button></form>\
             <script>document.forms[0].submit()</script>",
            self.github.site.web, self.state
        ))
    }

    /// Gets the new app. GitHub hands out its keys only once, so they are kept before anything else can go wrong.
    fn create(&mut self, code: &str) -> Result<Answer> {
        let request = agent().post(format!("{}/app-manifests/{code}/conversions", self.github.site.api));
        let login = Login { app: http::json(request.send_empty()?)?, port: self.port, user: None };
        self.github.keep(&login)?;
        let next = self.sign_in_page(&login);
        self.login = Some(login);
        Ok(Answer::Lead(next))
    }

    fn sign_in(&mut self, code: &str) -> Result<Answer> {
        let back = self.sign_in_address();
        let login = self.login.as_mut().context("there is no app yet")?;
        let tokens = self.github.tokens(&login.app, &[("code", code), ("redirect_uri", &back)])?;
        let tokens = tokens.context("GitHub didn't accept the sign-in")?;
        let who: Who = self.github.get("/user", &tokens.access)?;
        let places: Places = self.github.get("/user/installations", &tokens.access)?;
        login.user = Some(User { name: who.login, tokens });
        self.github.keep(login)?;
        self.has_signed_in = true;
        Ok(match places.total_count {
            0 => Answer::Lead(self.github.installation_page(&login.app)),
            _ => Answer::Page(page("GitHub is connected. Go back to Sidestack.")),
        })
    }
}

#[derive(Deserialize)]
struct Who {
    login: String,
}

/// Where the app is installed.
#[derive(Deserialize)]
struct Places {
    total_count: u32,
}

impl GitHub<'_> {
    fn get<T: serde::de::DeserializeOwned>(&self, path: &str, token: &str) -> Result<T> {
        let request = agent().get(format!("{}{path}", self.site.api));
        http::json(request.header("Authorization", format!("Bearer {token}")).call()?)
    }
}

impl Answer {
    fn http(&self) -> String {
        let (status, head, body) = match self {
            Answer::Page(page) => ("200 OK", "Content-Type: text/html; charset=utf-8".into(), page.as_str()),
            Answer::Lead(to) => ("303 See Other", format!("Location: {to}"), ""),
            Answer::Nothing => ("404 Not Found", "Content-Type: text/plain".into(), ""),
        };
        let length = body.len();
        format!("HTTP/1.1 {status}\r\n{head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
    }
}

fn page(content: &str) -> String {
    format!(
        "<!doctype html><title>Sidestack</title><style>body{{font:16px system-ui;margin:20vh auto;width:26em}}\
         :root{{color-scheme:light dark}}</style>{content}"
    )
}

/// What the browser asks for. `None` when that can't be read, or is meant for another host.
fn asked(stream: &TcpStream, here: &str) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut lines = BufReader::new(stream.take(REQUEST)).lines().map_while(Result::ok);
    let path = lines.next()?.strip_prefix("GET ")?.split(' ').next()?.to_owned();
    let mut fields = lines.take_while(|line| !line.is_empty());
    // A page elsewhere could have its own name lead to this computer.
    let host = fields.by_ref().find_map(|field| {
        let (name, value) = field.split_once(':')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim().to_owned())
    })?;
    // What isn't read would cut off the answer.
    fields.for_each(drop);
    (here.strip_prefix("http://") == Some(&host)).then_some(path)
}

fn random() -> Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
