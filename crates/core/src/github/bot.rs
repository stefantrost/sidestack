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

use super::http::{self, Reply, agent, refusal};
use super::login::App;
use super::{GitHub, Repository, Site};

const JSON: &str = "application/vnd.github+json";

/// It at work in a repository. Can't be printed, because of its token.
pub(crate) struct Bot<'a> {
    site: &'a Site,
    at: &'a Repository,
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
    /// The app in this repository, with the rights to push, and to open and merge pull requests.
    pub fn bot<'a>(&'a self, at: &'a Repository) -> Result<Bot<'a>> {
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
        if !place.permissions.can_push() {
            bail!(
                "the app {} may not push to {}/{}. {}",
                app.slug,
                at.owner,
                at.name,
                self.way(&app, &place, &pass)?
            );
        }
        let token = self.bot_token(at, &place, &pass)?;
        Ok(Bot { site: self.site, at, token, name: format!("{}[bot]", app.slug) })
    }

    /// Works for an hour, in this repository only, and for no more than what is needed.
    fn bot_token(&self, at: &Repository, place: &Installation, pass: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Answer {
            token: String,
        }
        let page = format!("{}/app/installations/{}/access_tokens", self.site.api, place.id);
        let rights = json!({"contents": "write", "pull_requests": "write"});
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

    /// Where git finds the repository.
    pub fn address(&self) -> String {
        format!("{}/{}/{}.git", self.site.web, self.at.owner, self.at.name)
    }

    /// The header that lets git in there.
    pub fn login(&self) -> String {
        format!("Authorization: Basic {}", BASE64_STANDARD.encode(format!("x-access-token:{}", self.token)))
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
