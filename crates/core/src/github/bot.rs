//! The user's app in its own name, which is how agents appear on GitHub. It gets a token for one repository that ends after
//! an hour, by signing with the app's private key.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow, bail, ensure};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ureq::RequestBuilder;

use super::graphql::{self, Answer};
use super::http::{self, Reply, agent, refusal};
use super::login::App;
use super::pulls::Side;
use super::{GitHub, Repository, Site};

const JSON: &str = "application/vnd.github+json";

/// It at work in a repository. Can't be printed, because of its token.
pub(crate) struct Bot<'a> {
    pub(super) site: &'a Site,
    pub(super) at: &'a Repository,
    token: String,
    /// How GitHub shows it.
    pub name: String,
}

/// An open pull request.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Opened {
    pub number: u64,
    #[serde(rename = "html_url")]
    pub url: String,
}

/// What is known about a pull request without much asking.
#[derive(Debug)]
pub(crate) struct Known {
    state: String,
    /// Its last commit.
    pub head: String,
    /// The branch that it is for.
    pub base: String,
    is_from_fork: bool,
}

impl Known {
    pub fn is_open(&self) -> bool {
        self.state == "open"
    }

    /// Whether its code is by somebody who can't write in the repository.
    pub fn is_from_fork(&self) -> bool {
        self.is_from_fork
    }
}

/// Something about lines of the changes.
#[derive(Debug)]
pub(crate) struct Remark<'a> {
    pub path: &'a str,
    pub side: Side,
    /// The first line, when there are several.
    pub from: Option<u32>,
    pub line: u32,
    pub body: &'a str,
}

/// What the app is to do somewhere. It gets no more rights than that takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// Write on pull requests, and read code.
    Comment,
    /// Push, too, open and merge pull requests, and resolve threads, for which GitHub wants the same right.
    Push,
}

/// What the user can do in a repository through the app.
pub(super) struct Rights {
    pub can_comment: bool,
    pub can_merge: bool,
}

/// Where the app is installed.
#[derive(Deserialize)]
struct Installation {
    id: u64,
    html_url: String,
    permissions: Permissions,
}

/// What an app may do, by the names that GitHub has for it.
#[derive(Deserialize)]
struct Permissions(HashMap<String, String>);

impl Permissions {
    /// Whether it may push, and open and merge pull requests.
    fn can_push(&self) -> bool {
        self.can_write("contents") && self.can_write("pull_requests")
    }

    fn can_write(&self, what: &str) -> bool {
        self.0.get(what).is_some_and(|may| may == "write")
    }
}

impl GitHub<'_> {
    /// The app in this repository, with the rights for what it is to do.
    pub fn bot<'a>(&'a self, at: &'a Repository, need: Need) -> Result<Bot<'a>> {
        let login = self
            .login()?
            .context("GitHub isn't connected. The user can do that in the PRs tab of the app")?;
        let app = login.app;
        let pass = app.pass(Timestamp::now())?;
        let place = self.installation(at, &pass)?.with_context(|| {
            format!(
                "the app {} isn't installed on {}/{}. The user can add the repository at {}",
                app.slug,
                at.owner,
                at.name,
                self.installation_page(&app)
            )
        })?;
        if need == Need::Push && !place.permissions.can_push() {
            bail!(
                "the app {} may not push to {}/{}. {}",
                app.slug,
                at.owner,
                at.name,
                self.way(&app, &place, &pass)?
            );
        }
        let token = self.bot_token(at, &place, &pass, need)?;
        Ok(Bot { site: self.site, at, token, name: format!("{}[bot]", app.slug) })
    }

    /// Works for an hour, in this repository only, and for no more than what is needed.
    fn bot_token(&self, at: &Repository, place: &Installation, pass: &str, need: Need) -> Result<String> {
        #[derive(Deserialize)]
        struct Answer {
            token: String,
        }
        let page = format!("{}/app/installations/{}/access_tokens", self.site.api, place.id);
        let contents = if need == Need::Push { "write" } else { "read" };
        let rights = json!({"contents": contents, "pull_requests": "write"});
        let request = agent().post(page).header("Accept", JSON).header("Authorization", bearer(pass));
        let reply = request.send_json(json!({"repositories": [at.name], "permissions": rights}))?;
        let Answer { token } = http::json(reply)?;
        Ok(token)
    }

    /// What the user can do so that the app may push. The right has to be in the app, and then accepted for the repositories
    /// that it is installed on. Those are two pages on GitHub that look alike.
    fn way(&self, app: &App, place: &Installation, pass: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct About {
            permissions: Permissions,
        }
        let request = agent().get(format!("{}/app", self.site.api)).header("Accept", JSON);
        let about: About = http::json(request.header("Authorization", bearer(pass)).call()?)?;
        if about.permissions.can_push() {
            return Ok(format!(
                "It has the right to, but the user has yet to accept that for their repositories, at {}",
                place.html_url
            ));
        }
        Ok(format!(
            "It doesn't have the right to. The user can disconnect GitHub in the settings of Sidestack, then connect it again in \
             the PRs tab with “Let agents push” turned on. Or they change the app at {}/settings/apps/{}/permissions: \
             Contents, under Repository permissions, has to be “Read and write”. After Save changes, they accept that at {}",
            self.site.web, app.slug, place.html_url
        ))
    }

    /// `None` when it isn't installed there.
    fn installation(&self, at: &Repository, pass: &str) -> Result<Option<Installation>> {
        let page = format!("{}/repos/{}/{}/installation", self.site.api, at.owner, at.name);
        let reply = agent().get(page).header("Accept", JSON).header("Authorization", bearer(pass)).call()?;
        if reply.status() == 404 { Ok(None) } else { http::json(reply).map(Some) }
    }

    /// What the user can do in a repository: something only where the app is installed. That their login can read it
    /// doesn't tell, as it can read all that is public.
    pub(super) fn rights(&self, at: &Repository) -> Result<Rights> {
        let app = self.login()?.context("GitHub isn't connected")?.app;
        let place = self.installation(at, &app.pass(Timestamp::now())?)?;
        let may =
            |what: fn(&Permissions) -> bool| place.as_ref().is_some_and(|place| what(&place.permissions));
        Ok(Rights {
            can_comment: may(|all| all.can_write("pull_requests")),
            can_merge: may(Permissions::can_push),
        })
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

impl App {
    /// Shows GitHub for a few minutes that this is the app. A JSON Web Token, signed with its private key.
    fn pass(&self, now: Timestamp) -> Result<String> {
        let now = now.as_second();
        // The clocks may differ. GitHub allows ten minutes at most.
        let claims = json!({"iat": now - 60, "exp": now + 480, "iss": self.client_id});
        let parts = [json!({"alg": "RS256", "typ": "JWT"}), claims];
        let text = parts.map(|part| BASE64_URL_SAFE_NO_PAD.encode(part.to_string())).join(".");
        let key = self
            .key()
            .context("the private key of the app is damaged. Disconnect GitHub and connect it anew")?;
        let mut signature = vec![0; key.public_modulus_len()];
        key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), text.as_bytes(), &mut signature)
            .map_err(|_| anyhow!("can't sign with the private key of the app"))?;
        Ok(format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(signature)))
    }

    fn key(&self) -> Option<RsaKeyPair> {
        let lines = self.pem.lines().map(str::trim).filter(|line| !line.starts_with("-----"));
        RsaKeyPair::from_der(&BASE64_STANDARD.decode(lines.collect::<String>()).ok()?).ok()
    }
}

impl Bot<'_> {
    fn page(&self, path: &str) -> String {
        format!("{}/repos/{}/{}{path}", self.site.api, self.at.owner, self.at.name)
    }

    fn signed<T>(&self, request: RequestBuilder<T>) -> RequestBuilder<T> {
        request.header("Accept", JSON).header("Authorization", bearer(&self.token))
    }

    /// What GitHub answers to `send`, which gets the token of the app.
    pub fn ask(&self, send: impl Fn(&str) -> Result<Reply>) -> Result<Reply> {
        send(&self.token)
    }

    pub fn graphql(&self, query: &str, variables: &Value) -> Result<Answer> {
        http::json(self.ask(|token| graphql::send(self.site, token, query, variables))?)
    }

    /// `None` when there is no such thing.
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>> {
        let reply = self.signed(agent().get(self.page(path))).call()?;
        if reply.status() == 404 { Ok(None) } else { http::json(reply).map(Some) }
    }

    /// The branch that pull requests are for.
    pub fn main_branch(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct About {
            default_branch: String,
        }
        let about: Option<About> = self.get("")?;
        Ok(about.context("GitHub doesn't show the repository")?.default_branch)
    }

    /// The commit that a branch is at on GitHub. `None` when it isn't there.
    pub fn head_of(&self, branch: &str) -> Result<Option<String>> {
        let found: Option<Value> = self.get(&format!("/git/ref/heads/{}", encoded(branch)))?;
        Ok(found.and_then(|found| Some(found["object"]["sha"].as_str()?.to_owned())))
    }

    /// The open pull request of a branch in this repository.
    pub fn pull_of(&self, branch: &str) -> Result<Option<Opened>> {
        let head = format!("{}:{}", encoded(&self.at.owner), encoded(branch));
        let found: Option<Vec<Opened>> = self.get(&format!("/pulls?state=open&head={head}"))?;
        Ok(found.and_then(|all| all.into_iter().next()))
    }

    pub fn open(&self, branch: &str, main: &str, title: &str, body: &str) -> Result<Opened> {
        let pull = json!({"title": title, "body": body, "head": branch, "base": main});
        let reply = self.signed(agent().post(self.page("/pulls"))).send_json(pull)?;
        ensure!(reply.status().is_success(), refusal(reply));
        http::json(reply)
    }

    pub fn pull(&self, number: u64) -> Result<Known> {
        let found: Option<Value> = self.get(&format!("/pulls/{number}"))?;
        let found = found.with_context(|| format!("there is no pull request #{number}"))?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let (head, base) = (&found["head"], &found["base"]);
        Ok(Known {
            state: text(&found["state"]),
            head: text(&head["sha"]),
            base: text(&base["ref"]),
            // There is none when the other one was deleted.
            is_from_fork: head["repo"]["full_name"] != base["repo"]["full_name"],
        })
    }

    /// The last commit that a branch and `commit` have in common. GitHub counts the changes of a pull request from there.
    pub fn shared(&self, branch: &str, commit: &str) -> Result<String> {
        // The first page has all files that differ.
        let page = format!("/compare/{}...{commit}?per_page=1&page=2", encoded(branch));
        let found: Option<Value> = self.get(&page)?;
        let shared = found.as_ref().and_then(|found| found["merge_base_commit"]["sha"].as_str());
        Ok(shared.with_context(|| format!("GitHub doesn't know the commit {commit}"))?.to_owned())
    }

    /// Writes remarks and a summary on a pull request, in one review that neither approves nor asks for changes. Returns its
    /// address.
    pub fn review(&self, number: u64, commit: &str, summary: &str, remarks: &[Remark]) -> Result<String> {
        let review = json!({
            "commit_id": commit, "event": "COMMENT", "body": summary,
            "comments": remarks.iter().map(Remark::request).collect::<Vec<_>>(),
        });
        let reply =
            self.signed(agent().post(self.page(&format!("/pulls/{number}/reviews")))).send_json(review)?;
        let made: Value = http::json(reply)?;
        Ok(made["html_url"].as_str().unwrap_or_default().to_owned())
    }

    /// Where git finds the repository.
    pub fn address(&self) -> String {
        format!("{}/{}/{}.git", self.site.web, self.at.owner, self.at.name)
    }

    /// The header that lets git in there.
    pub fn login(&self) -> String {
        format!("Authorization: Basic {}", BASE64_STANDARD.encode(format!("x-access-token:{}", self.token)))
    }
}

impl Remark<'_> {
    fn request(&self) -> Value {
        let mut request = json!({
            "path": self.path, "side": self.side.name(), "line": self.line, "body": self.body,
        });
        // Refused for a single line.
        if let Some(from) = self.from {
            (request["start_side"], request["start_line"]) = (self.side.name().into(), from.into());
        }
        request
    }
}

/// A name as a part of an address.
fn encoded(name: &str) -> String {
    let mut all = String::new();
    for byte in name.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'/' => all.push(byte.into()),
            _ => all += &format!("%{byte:02X}"),
        }
    }
    all
}
