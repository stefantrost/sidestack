use std::io::{Read, Write};
use std::net::IpAddr;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::Agent;
use ureq::http::Uri;

use crate::config::{Llm, Provider};
use crate::text;

const CONNECT: Duration = Duration::from_secs(3);
const ANSWER: Duration = Duration::from_secs(300);
const API_KEY: &str = "ANTHROPIC_API_KEY";
const DEFAULT_SHELL: &str = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };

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
    match llm.provider {
        Provider::Nobody => bail!("no LLM is chosen; do that in the app's settings"),
        Provider::Openai => ask_endpoint(llm, system, user, schema),
        Provider::ClaudeCode => ask_claude(llm, system, user, schema),
    }
}

#[derive(Deserialize)]
struct ClaudeReply {
    #[serde(default)]
    is_error: bool,
    result: Option<String>,
    structured_output: Option<Value>,
}

fn ask_claude(llm: &Llm, system: &str, user: &str, schema: Value) -> Result<String> {
    if !llm.allow_remote {
        bail!("Claude is not on this computer; set llm.allow_remote to send project data there");
    }
    let child = claude_command(llm, system, &schema)
        .spawn()
        .with_context(|| format!("can't run {:?}", llm.command))?;
    let (status, out, err) = converse(child, user)?;
    // The answer is one line. A shell profile may have printed others before it.
    let reply: Option<ClaudeReply> = out.lines().rev().find_map(|line| serde_json::from_str(line).ok());
    match reply {
        Some(ClaudeReply { is_error: false, structured_output: Some(answer), .. }) if status.success() => {
            Ok(answer.to_string())
        }
        reply => {
            let detail = reply.and_then(|r| r.result).filter(|r| !r.is_empty()).unwrap_or(err);
            bail!("claude gave no answer ({status}): {}", text::clip(text::clean(&detail).trim(), 300))
        }
    }
}

/// How Claude Code is started to answer one question, which it reads from its input.
fn claude_command(llm: &Llm, system: &str, schema: &Value) -> Command {
    let mut command =
        if llm.login_shell { through_login_shell(&llm.command) } else { Command::new(&llm.command) };
    command
        // With a key, usage may be billed separately instead of using the user's login.
        .env_remove(API_KEY)
        .args(["--print", "--output-format", "json", "--no-session-persistence"])
        // A plain question: no tools, and none of the user's instructions, hooks or servers.
        .args(["--safe-mode", "--strict-mcp-config", "--tools", ""])
        .args(["--model", &llm.model, "--system-prompt", system, "--json-schema", &schema.to_string()])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Gives `child` its input and waits for it to end. Returns what it wrote to its output and as errors.
fn converse(mut child: Child, input: &str) -> Result<(ExitStatus, String, String)> {
    let mut stdin = child.stdin.take().context("no input to claude")?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (status, out, err) = thread::scope(|scope| {
        // All three pipes at once, so that none can fill up and block the others. A command that
        // quits early closes its input; its exit status then says why.
        scope.spawn(move || stdin.write_all(input.as_bytes()));
        let out = scope.spawn(|| drain(stdout));
        let err = scope.spawn(|| drain(stderr));
        let status = wait(&mut child, ANSWER);
        (status, out.join().unwrap_or_default(), err.join().unwrap_or_default())
    });
    Ok((status?, out, err))
}

fn through_login_shell(program: &str) -> Command {
    let shell = std::env::var("SHELL").unwrap_or_default();
    // Other shells, such as fish, don't understand the line below.
    let known = ["zsh", "bash", "ksh", "sh"].iter().any(|name| shell.ends_with(&format!("/{name}")));
    let mut command = Command::new(if known { &shell } else { DEFAULT_SHELL });
    // The profile may set the key again.
    command.args(["-lc", &format!(r#"unset {API_KEY}; exec "$0" "$@""#), program]);
    command
}

fn drain(pipe: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        // What arrived before an error is still worth reporting.
        let _ = pipe.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn wait(child: &mut Child, limit: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() > limit {
            child.kill()?;
            child.wait()?;
            bail!("claude took longer than {} s", limit.as_secs());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn ask_endpoint(llm: &Llm, system: &str, user: &str, schema: Value) -> Result<String> {
    let base = llm.base_url.trim_end_matches('/');
    let uri: Uri = base.parse().with_context(|| format!("{base:?} is not a URL"))?;
    let local = is_local(&uri);
    if !local && !llm.allow_remote {
        bail!("{base} is not on this computer; set llm.allow_remote to send project data there");
    }
    let body = request_body(llm, system, user, schema);
    let mut request = http_agent(local).post(format!("{base}/chat/completions"));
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

/// The question in the format of OpenAI's chat completions.
fn request_body(llm: &Llm, system: &str, user: &str, schema: Value) -> Value {
    let mut body = json!({
        "model": llm.model,
        "temperature": 0,
        "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        "response_format": {
            "type": "json_schema",
            "json_schema": {"name": "answer", "strict": true, "schema": schema},
        },
    });
    if let Some(effort) = &llm.reasoning_effort {
        body["reasoning_effort"] = json!(effort);
    }
    body
}

/// What sends the question. No proxy gets to see it when the endpoint is `local`.
fn http_agent(local: bool) -> Agent {
    let mut config = Agent::config_builder()
        .timeout_connect(Some(CONNECT))
        .timeout_global(Some(ANSWER))
        .http_status_as_error(false)
        // A redirect could carry project data to another host.
        .max_redirects(0);
    if local {
        config = config.proxy(None);
    }
    config.build().into()
}

fn is_local(uri: &Uri) -> bool {
    let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
