//! Requests to GitHub, and what it says when it refuses one.

use std::time::Duration;

use anyhow::{Error, Result, anyhow};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use ureq::config::RedirectAuthHeaders;
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::text;

pub type Reply = Response<Body>;

pub fn agent() -> Agent {
    let config = Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        // A repository that got a new name leads there.
        .redirect_auth_headers(RedirectAuthHeaders::SameHost)
        // The reason is in the body.
        .http_status_as_error(false)
        .user_agent("sidestack");
    config.build().into()
}

pub fn json<T: DeserializeOwned>(mut reply: Reply) -> Result<T> {
    if !reply.status().is_success() {
        return Err(refusal(reply));
    }
    Ok(reply.body_mut().read_json()?)
}

pub fn refusal(mut reply: Reply) -> Error {
    #[derive(Deserialize)]
    struct Said {
        message: String,
    }
    let why = reply.body_mut().read_json::<Said>().map(|said| format!(": {}", text::clean(&said.message)));
    anyhow!("GitHub answered {}{}", reply.status(), why.unwrap_or_default())
}
