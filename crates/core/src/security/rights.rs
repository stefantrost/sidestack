//! What workflows on GitHub and agents may do without asking, where that is more than most need. Only in the project: the
//! user's own settings for all projects aren't looked at.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::facts::Facts;

const WORKFLOWS: &str = ".github/workflows";
const CLAUDE: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];
const CODEX: &str = ".codex/config.toml";

/// Something that may do a lot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Right {
    pub path: String,
    /// From 1.
    pub line: usize,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// A workflow doesn't say what its token may do, so the settings of the repository decide.
    Unsaid,
    /// A workflow says that its token may do everything.
    All,
    /// An agent never asks.
    Unasked,
    /// What an agent may do without asking, as its settings say it.
    Rule(String, Reach),
}

/// What the wide end of a rule comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Command,
    Code,
    Administrator,
    Network,
    Files,
    Computer,
    Remote,
}

pub(crate) fn read(facts: &Facts) -> Result<Vec<Right>> {
    let dir = &facts.project.path;
    let mut rights = Vec::new();
    let mut add = |path: &str, look: fn(&str) -> Vec<(usize, What)>| {
        // A link may lead out of the project.
        let file = dir.join(path);
        let is_file = fs::symlink_metadata(&file).is_ok_and(|file| file.is_file());
        let text = if is_file { fs::read_to_string(&file).unwrap_or_default() } else { String::new() };
        let found = look(&text).into_iter();
        rights.extend(found.map(|(line, what)| Right { path: path.into(), line: line + 1, what }));
    };
    workflows(dir)?.iter().for_each(|path| add(path, workflow));
    CLAUDE.iter().for_each(|path| add(path, claude));
    add(CODEX, codex);
    Ok(rights)
}

/// GitHub only runs those in the top folder.
fn workflows(dir: &Path) -> Result<Vec<String>> {
    let folder = match fs::read_dir(dir.join(WORKFLOWS)) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        folder => folder.with_context(|| format!("can't read {WORKFLOWS}"))?,
    };
    let names = folder.flatten().map(|file| file.file_name().to_string_lossy().into_owned());
    let names = names.filter(|name| name.ends_with(".yml") || name.ends_with(".yaml"));
    let mut paths: Vec<String> = names.map(|name| format!("{WORKFLOWS}/{name}")).collect();
    paths.sort_unstable();
    Ok(paths)
}

/// Whether a workflow leaves open what its token may do, and in which line, from 0.
fn workflow(text: &str) -> Vec<(usize, What)> {
    let is_said = |line: &str| !line.trim_start().is_empty() && !line.trim_start().starts_with('#');
    let lines: Vec<(usize, &str)> = text.lines().enumerate().filter(|(_, line)| is_said(line)).collect();
    let permissions = |line: &str| Some(line.trim_start().strip_prefix("permissions:")?.trim().to_owned());
    if let Some((at, _)) =
        lines.iter().find(|(_, line)| permissions(line).is_some_and(|all| all == "write-all"))
    {
        return vec![(*at, What::All)];
    }
    if lines.iter().any(|(_, line)| line.starts_with("permissions:")) {
        return Vec::new();
    }
    let depth = |line: &str| line.len() - line.trim_start().len();
    let jobs = lines.iter().skip_while(|(_, line)| !line.starts_with("jobs:")).skip(1);
    let jobs: Vec<&(usize, &str)> = jobs.take_while(|(_, line)| depth(line) > 0).collect();
    let Some(top) = jobs.first().map(|(_, line)| depth(line)) else { return Vec::new() };
    let says = |job: &&[&(usize, &str)]| {
        let inner = job.get(1).map(|(_, line)| depth(line));
        job.iter().any(|(_, line)| Some(depth(line)) == inner && permissions(line).is_some())
    };
    let open = jobs.chunk_by(|_, (_, next)| depth(next) > top).find(|job| !says(job));
    open.map(|job| (job[0].0, What::Unsaid)).into_iter().collect()
}

/// The rules of Claude Code that are wide open.
fn claude(text: &str) -> Vec<(usize, What)> {
    let settings: Value = serde_json::from_str(text).unwrap_or_default();
    let permissions = &settings["permissions"];
    let line =
        |of: &str| text.lines().position(|line| line.contains(&Value::from(of).to_string())).unwrap_or(0);
    let mode = "bypassPermissions";
    let unasked = (permissions["defaultMode"] == mode).then(|| (line(mode), What::Unasked));
    let rules = permissions["allow"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let rules = rules.filter_map(|rule| Some((line(rule), What::Rule(rule.into(), reach(rule)?))));
    unasked.into_iter().chain(rules).collect()
}

/// Codex without its sandbox and without questions. One of both is fine.
fn codex(text: &str) -> Vec<(usize, What)> {
    let set = |name: &str, to: &str| {
        text.lines().position(|line| {
            let (key, value) = line.split_once('=').unwrap_or_default();
            key.trim() == name && value.trim().trim_matches(['"', '\'']) == to
        })
    };
    let asks = set("approval_policy", "never").is_none();
    set("sandbox_mode", "danger-full-access")
        .filter(|_| !asks)
        .map(|line| (line, What::Unasked))
        .into_iter()
        .collect()
}

/// How far a rule such as `Bash(python3:*)` reaches. `None` for one that leaves little open.
fn reach(rule: &str) -> Option<Reach> {
    if rule == "Bash" {
        return Some(Reach::Command);
    }
    let command = rule.strip_prefix("Bash(")?.strip_suffix(')')?;
    let command = command.strip_suffix('*')?.trim_end_matches([':', ' ']);
    let words: Vec<&str> = command.split_whitespace().collect();
    match words[..] {
        [] => Some(Reach::Command),
        ["sudo", ..] => Some(Reach::Administrator),
        ["git", "push", ..] => Some(Reach::Remote),
        ["docker" | "podman", "run" | "exec"] => Some(Reach::Computer),
        ["uv" | "poetry" | "go", "run"]
        | ["npm", "exec"]
        | ["pnpm" | "yarn", "dlx"]
        | [_, "-c" | "-e" | "-lc"] => Some(Reach::Code),
        [program] => reach_of(program),
        _ => None,
    }
}

/// What a program can do when nothing says what it gets.
fn reach_of(program: &str) -> Option<Reach> {
    match program {
        "python" | "python3" | "node" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh" | "zsh"
        | "fish" | "eval" | "env" | "xargs" | "osascript" | "npx" | "bunx" | "uvx" => Some(Reach::Code),
        "curl" | "wget" | "ssh" | "scp" | "rsync" | "nc" => Some(Reach::Network),
        "rm" => Some(Reach::Files),
        "docker" | "podman" => Some(Reach::Computer),
        "git" | "gh" => Some(Reach::Remote),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workflow_says_what_it_may_do_at_the_top_or_in_each_job() {
        let jobs = "on: push\njobs:\n  test:\n    runs-on: x\n    steps:\n      - run: a\n\n  # Ships it.\n  release:\n";
        let read = "    permissions:\n      contents: read\n    steps: []\n";
        for (text, found) in [
            (format!("{jobs}    steps: []\n"), vec![(2, What::Unsaid)]),
            (format!("{jobs}{read}"), vec![(2, What::Unsaid)]),
            (format!("{jobs}{read}").replace("    runs-on: x\n", read), vec![]),
            (format!("permissions: {{}}\n{jobs}"), vec![]),
            (format!("# permissions: none\n{jobs}"), vec![(3, What::Unsaid)]),
            (format!("permissions: write-all\n{jobs}"), vec![(0, What::All)]),
            // Not a permission, but something a step is told.
            (
                jobs.replace("      - run: a\n", "      - with:\n          permissions: read\n"),
                vec![(2, What::Unsaid)],
            ),
            (String::new(), vec![]),
        ] {
            assert_eq!(workflow(&text), found, "{text}");
        }
    }

    #[test]
    fn rules_count_when_their_end_is_open() {
        for (rule, expected) in [
            ("Bash", Some(Reach::Command)),
            ("Bash(*)", Some(Reach::Command)),
            ("Bash(python3:*)", Some(Reach::Code)),
            ("Bash(bash -c:*)", Some(Reach::Code)),
            ("Bash(uv run *)", Some(Reach::Code)),
            ("Bash(sudo launchctl:*)", Some(Reach::Administrator)),
            ("Bash(curl *)", Some(Reach::Network)),
            ("Bash(git push:*)", Some(Reach::Remote)),
            ("Bash(rm:*)", Some(Reach::Files)),
            ("Bash(docker run:*)", Some(Reach::Computer)),
            ("Bash(python3 scripts/check.py:*)", None),
            ("Bash(git status:*)", None),
            ("Bash(python3 --version)", None),
            ("Bash(cargo test:*)", None),
            ("WebFetch(domain:docs.rs)", None),
        ] {
            assert_eq!(reach(rule), expected, "{rule}");
        }
        let settings = "{\"permissions\": {\n\"defaultMode\": \"bypassPermissions\",\n\"allow\": [\"Read\",\n\"Bash(rm:*)\"]}}";
        let expected = [(1, What::Unasked), (3, What::Rule("Bash(rm:*)".into(), Reach::Files))];
        assert_eq!(claude(settings), expected);
        assert!(claude("no JSON").is_empty() && claude("{}").is_empty());
    }

    #[test]
    fn codex_counts_without_sandbox_and_questions() {
        let both = "model = \"x\"\napproval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n";
        assert_eq!(codex(both), [(2, What::Unasked)]);
        assert!(codex(&both.replace("never", "on-request")).is_empty());
        assert!(codex(&both.replace("danger-full-access", "workspace-write")).is_empty());
    }
}
