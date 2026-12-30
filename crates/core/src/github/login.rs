//! The user's app on GitHub and their login with it, in a file that only they can read. None of the types with something
//! secret can be printed.

use std::fs::{self, File};
use std::io;
use std::path::PathBuf;

use anyhow::{Context, Result};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use super::GitHub;
use super::http::{self, Reply, agent};
use crate::store;

/// A token that ends sooner than this is replaced.
const SPARE: SignedDuration = SignedDuration::from_mins(5);

/// The user's connection to GitHub, without anything secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Their name there. `None` when they have to sign in again.
    pub user: Option<String>,
    /// The name of their app.
    pub app: String,
    /// The page to choose the repositories it may use.
    pub repositories: String,
    /// The page to change or delete it.
    pub settings: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Login {
    pub app: App,
    /// The one on this computer that GitHub leads back to. The app has it in its settings there.
    pub port: u16,
    /// `None` until the user has signed in, and when GitHub doesn't accept that anymore.
    pub user: Option<User>,
}

/// As GitHub describes it, once.
#[derive(Serialize, Deserialize)]
pub(super) struct App {
    pub id: u64,
    pub slug: String,
    pub client_id: String,
    client_secret: String,
    /// Its private key, to act in its own name.
    pub pem: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct User {
    pub name: String,
    pub tokens: Tokens,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Tokens {
    pub access: String,
    /// Gets the next ones, and works once. `None` for a token without an end.
    refresh: Option<String>,
    until: Option<Timestamp>,
}

impl GitHub<'_> {
    fn file(&self) -> PathBuf {
        self.data.join("github.json")
    }

    pub(super) fn login(&self) -> Result<Option<Login>> {
        store::read(&self.file())
    }

    pub(super) fn keep(&self, login: &Login) -> Result<()> {
        store::write(&self.file(), login)
    }

    /// `None` until the user has created an app.
    pub fn connection(&self) -> Result<Option<Connection>> {
        Ok(self.login()?.map(|login| Connection {
            user: login.user.map(|user| user.name),
            repositories: self.installation_page(&login.app),
            settings: format!("{}/settings/apps/{}", self.site.web, login.app.slug),
            app: login.app.slug,
        }))
    }

    /// Where the user chooses the repositories.
    pub(super) fn installation_page(&self, app: &App) -> String {
        format!("{}/apps/{}/installations/new", self.site.web, app.slug)
    }

    /// Forgets the app and the login. Only the user can delete the app on GitHub.
    pub fn disconnect(&self) -> Result<()> {
        let _lock = self.lock()?;
        match fs::remove_file(self.file()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e).context("can't delete the login"),
            _ => Ok(()),
        }
    }

    /// Waits for others that change the login, also in another process.
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(self.data)?;
        let file = File::options().create(true).append(true).open(self.data.join("github.lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// What GitHub answers to `send`, which gets a token of the user.
    pub fn ask(&self, send: impl Fn(&str) -> Result<Reply>) -> Result<Reply> {
        let token = self.token(None)?;
        let reply = send(&token)?;
        // The user may have taken it back.
        if reply.status() == 401 { send(&self.token(Some(&token))?) } else { Ok(reply) }
    }

    /// A token that works for a while. `refused` is one that GitHub didn't accept.
    fn token(&self, refused: Option<&str>) -> Result<String> {
        const SIGNED_OUT: &str = "GitHub wants you to sign in again";
        // Whoever comes second finds the new one.
        let _lock = self.lock()?;
        let mut login = self.login()?.context("GitHub isn't connected")?;
        let mut user = login.user.take().context(SIGNED_OUT)?;
        let is_over = user.tokens.until.is_some_and(|until| until < Timestamp::now() + SPARE);
        if !is_over && refused != Some(&user.tokens.access) {
            return Ok(user.tokens.access);
        }
        let new = match &user.tokens.refresh {
            Some(refresh) => {
                self.tokens(&login.app, &[("grant_type", "refresh_token"), ("refresh_token", refresh)])?
            }
            None => None,
        };
        login.user = new.map(|new| {
            user.tokens = new;
            user
        });
        self.keep(&login)?;
        Ok(login.user.context(SIGNED_OUT)?.tokens.access)
    }

    /// Tokens for something that GitHub gave out before. `None` when it doesn't accept that.
    pub(super) fn tokens(&self, app: &App, given: &[(&str, &str)]) -> Result<Option<Tokens>> {
        #[derive(Deserialize)]
        struct Answer {
            access_token: Option<String>,
            refresh_token: Option<String>,
            expires_in: Option<i64>,
        }
        let names = [("client_id", &*app.client_id), ("client_secret", &*app.client_secret)];
        let request = agent().post(format!("{}/login/oauth/access_token", self.site.web));
        let request = request.header("Accept", "application/json");
        let answer: Answer = http::json(request.send_form(names.iter().chain(given).copied())?)?;
        let until = answer.expires_in.map(|seconds| Timestamp::now() + SignedDuration::from_secs(seconds));
        Ok(answer.access_token.map(|access| Tokens { access, refresh: answer.refresh_token, until }))
    }
}
