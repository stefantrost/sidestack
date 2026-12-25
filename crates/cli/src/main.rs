mod render;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Result, bail};
use jiff::Timestamp;
use serde_json::json;
use sidestack_core::{Sidestack, Stored, project};

const USAGE: &str = "\
Sidestack: where your side projects stand.

Usage:
  sidestack list [--json]
  sidestack show <project> [--refresh | --facts] [--json]

  <project> is a name, or group/name when two projects share one.
  --refresh  write a new summary even when nothing changed
  --facts    skip the LLM summary
  --json     print JSON
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let output = match run(&args) {
        Ok(output) => output,
        Err(e) => {
            eprintln!("sidestack: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    match io::stdout().write_all(output.as_bytes()) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            eprintln!("sidestack: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

fn run(args: &[String]) -> Result<String> {
    let (flags, words): (Vec<&str>, Vec<&str>) =
        args.iter().map(String::as_str).partition(|a| a.starts_with('-'));
    if flags.iter().any(|f| matches!(*f, "-h" | "--help")) {
        return Ok(USAGE.into());
    }
    let allowed: &[&str] = match words[..] {
        ["list"] => &["--json"],
        ["show", _] => &["--json", "--refresh", "--facts"],
        [] => return Ok(USAGE.into()),
        _ => bail!("unknown command\n\n{USAGE}"),
    };
    if let Some(flag) = flags.iter().find(|f| !allowed.contains(f)) {
        bail!("unknown option {flag}\n\n{USAGE}");
    }
    let has = |flag| flags.contains(&flag);
    if has("--refresh") && has("--facts") {
        bail!("--refresh and --facts exclude each other");
    }

    let sidestack = Sidestack::load()?;
    if sidestack.config.has_no_places() {
        bail!(
            "there is no folder to look for projects in yet. Choose one in the app, or list some as \
             \"folders\" in {}",
            sidestack.config_file().display()
        );
    }
    let all = sidestack.scan()?;
    let style = render::Style {
        color: io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        now: Timestamp::now(),
    };
    let ["show", name] = words[..] else {
        return if has("--json") { pretty(&json!(all)) } else { Ok(render::list(&all, &style)) };
    };

    let facts = project::find(&all, name, |f| &f.project)?;
    let (stored, problem) = if has("--facts") {
        (None, None)
    } else {
        if io::stderr().is_terminal() {
            eprint!("Reading {}…\r", facts.project.name);
        }
        match sidestack.briefing(facts, has("--refresh")) {
            Ok(briefing) => (briefing.map(|briefing| Stored { briefing, current: true }), None),
            // The facts are still worth showing, and so is the last summary.
            Err(e) => (sidestack.stored_briefing(facts)?, Some(format!("{e:#}"))),
        }
    };
    if has("--json") {
        return pretty(&json!({
            "facts": facts,
            "briefing": stored.as_ref().map(|s| &s.briefing),
            "briefing_current": stored.as_ref().map(|s| s.current),
            "briefing_problem": problem,
        }));
    }
    Ok(render::show(facts, stored.as_ref(), problem.as_deref(), &style))
}

fn pretty(value: &serde_json::Value) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}
