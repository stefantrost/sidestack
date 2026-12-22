use std::net::IpAddr;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::Agent;
use ureq::http::Uri;

use crate::config::Llm;
use crate::text;

const CONNECT: Duration = Duration::from_secs(3);
const ANSWER: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct Reply {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: Option<String>,
}

/// Asks for JSON matching `schema` and returns the answer's text.
pub fn ask(llm: &Llm, system: &str, user: &str, schema: Value) -> Result<String> {
    let base = llm.base_url.trim_end_matches('/');
    let uri: Uri = base.parse().with_context(|| format!("{base:?} is not a URL"))?;
    let local = is_local(&uri);
    if !local && !llm.allow_remote {
        bail!("{base} is not on this computer; set llm.allow_remote to send project data there");
    }
    let mut body = json!({
        "model": llm.model,
        "temperature": 0,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "response_format": {
            "type": "json_schema",
            "json_schema": {"name": "briefing", "strict": true, "schema": schema},
        },
    });
    if let Some(effort) = &llm.reasoning_effort {
        body["reasoning_effort"] = json!(effort);
    }

    let mut config = Agent::config_builder()
        .timeout_connect(Some(CONNECT))
        .timeout_global(Some(ANSWER))
        .http_status_as_error(false)
        // A redirect could carry project data to another host.
        .max_redirects(0);
    if local {
        config = config.proxy(None);
    }
    let agent: Agent = config.build().into();
    let mut request = agent.post(format!("{base}/chat/completions"));
    if let Some(name) = &llm.api_key_env {
        let key = std::env::var(name).with_context(|| format!("llm.api_key_env: {name}"))?;
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response =
        request.send_json(body).with_context(|| format!("no answer from the LLM at {base}"))?;
    if !response.status().is_success() {
        let detail = response.body_mut().read_to_string().unwrap_or_default();
        bail!("the LLM at {base} answered {}: {}", response.status(), text::clip(&detail, 300));
    }
    let reply: Reply = response.body_mut().read_json().context("the LLM's answer has an unknown format")?;
    let content = reply.choices.into_iter().next().and_then(|c| c.message.content);
    content.filter(|c| !c.trim().is_empty()).ok_or_else(|| anyhow!("the LLM's answer is empty"))
}

fn is_local(uri: &Uri) -> bool {
    let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
