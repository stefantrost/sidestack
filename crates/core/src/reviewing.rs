//! A code review by a fresh agent: the folder in which it looks at a pull request, and what it finds on its way there.
//! See decision 81.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::facts::Facts;
use crate::git;
use crate::github::pulls::{Pull, Side};
use crate::github::{GitHub, Need, Remark, Repository};
use crate::patch::Patch;
use crate::security::secrets;
use crate::text;
use crate::worktrees::{self, Worktree};

/// What an agent is told about how to do it.
pub(crate) const RULES: &str = include_str!("review-rules.md");
/// Letters of a commit's hash that tell it from all others.
const SHORT: usize = 12;

/// All that an agent needs to begin.
#[derive(Debug)]
pub struct Ready {
    /// The folder with the code as the pull request has it.
    pub path: PathBuf,
    /// The first message.
    pub message: String,
}

/// What an agent has to say, as it writes it in JSON.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Findings {
    summary: String,
    #[serde(default)]
    findings: Vec<Finding>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    path: String,
    /// The first line, when it is about several.
    from: Option<u32>,
    /// The last one, or the only one.
    line: u32,
    /// What the first of these lines says. Agents miscount, and this shows it. The last one is often only a bracket.
    code: String,
    /// Whether that line was taken out, and has the number that it had before.
    #[serde(default)]
    removed: bool,
    /// Markdown.
    body: String,
}

/// A review that is on GitHub now.
#[derive(Debug)]
pub struct Written {
    pub url: String,
    pub findings: usize,
    /// Who GitHub says it was.
    pub author: String,
    /// Whether the pull request has got other commits since the agent looked at it.
    pub is_outdated: bool,
}

/// Gets the code of a pull request into a folder of its own, and says what to do there.
pub(crate) fn prepare(github: &GitHub, facts: &Facts, number: u64) -> Result<Ready> {
    let at = repository(facts)?;
    let bot = github.bot(&at, Need::Comment)?;
    let pull = bot.pull(number)?;
    ensure!(pull.is_open(), "#{number} isn't open anymore");
    ensure!(
        !pull.is_from_fork(),
        "it comes from another repository, and its code could tell the agent what to do"
    );
    let dir = &facts.project.path;
    let name = worktrees::name_of_review(number);
    let kept = worktrees::kept(&name);
    let what = format!("+refs/pull/{number}/head:{kept}");
    git::fetch(dir, &bot.address(), &bot.login(), &[&what])?;
    let head = git::hash_of(dir, &kept)?;
    let base = bot.shared(&pull.base, &head)?;
    let Worktree { path, .. } = worktrees::add_review(dir, &name, &head)?;
    let base = &base[..SHORT.min(base.len())];
    let message =
        format!("Review pull request #{number}. What it changes is what `git diff {base} HEAD` shows here.");
    Ok(Ready { path, message })
}

/// What an agent may read about a pull request: what it is for, and what was said about it by those who can write in the
/// repository. Anybody can write something on a public one, also to tell an agent what to do.
pub(crate) fn read(github: &GitHub, facts: &Facts, number: u64) -> Result<Pull> {
    let at = repository(facts)?;
    let bot = github.bot(&at, Need::Comment)?;
    Ok(bot.said(number)?.by_members(&bot.name))
}

/// Writes the findings into the pull request, all at once. When one of them is wrong, none.
pub(crate) fn write(github: &GitHub, facts: &Facts, number: u64, findings: &str) -> Result<Written> {
    let findings: Findings = serde_json::from_str(findings).context("that isn't the JSON of a review")?;
    let at = repository(facts)?;
    let bot = github.bot(&at, Need::Comment)?;
    let pull = bot.pull(number)?;
    ensure!(pull.is_open(), "#{number} isn't open anymore");
    let dir = &facts.project.path;
    let head = git::hash_of(dir, "HEAD")?;
    let base = bot.shared(&pull.base, &head).with_context(|| {
        format!(
            "can't compare what is checked out here with {}. Run it in the folder of the review",
            pull.base
        )
    })?;
    let patch = git::changes_between(dir, &base, &head)?;
    let remarks = findings.check(&Patch::read(&patch))?;
    let summary = format!("**Code review by an agent**, up to {}\n\n{}", &head[..7], findings.summary.trim());
    let url = bot.review(number, &head, &summary, &remarks)?;
    let findings = remarks.len();
    Ok(Written { url, findings, author: bot.name.clone(), is_outdated: head != pull.head })
}

pub(crate) fn repository(facts: &Facts) -> Result<Repository> {
    Repository::of(facts).context("this project has no repository on GitHub")
}

impl Findings {
    /// The findings for GitHub. Fails with all that is wrong with them, so that the agent can correct it at once.
    fn check(&self, patch: &Patch) -> Result<Vec<Remark<'_>>> {
        ensure!(!self.summary.trim().is_empty(), "the summary is empty");
        let mut wrong: Vec<String> = self.findings.iter().filter_map(|one| one.problem(patch)).collect();
        let texts = self.findings.iter().map(|one| &one.body).chain([&self.summary]);
        let keys: Vec<&str> = texts.flat_map(|text| secrets::kinds_in(text)).collect();
        if let Some(kind) = keys.first() {
            wrong.push(format!("there is a secret in the text ({kind}). Say where it is, not what it is"));
        }
        if !wrong.is_empty() {
            bail!(
                "nothing was written. Correct this, and run it again with all findings:\n- {}",
                wrong.join("\n- ")
            );
        }
        Ok(self.findings.iter().map(Finding::remark).collect())
    }
}

impl Finding {
    fn remark(&self) -> Remark<'_> {
        let side = if self.removed { Side::Left } else { Side::Right };
        let from = self.from.filter(|from| *from != self.line);
        Remark { path: &self.path, side, from, line: self.line, body: self.body.trim() }
    }

    /// Why it can't be written where it says. `None` when it can.
    fn problem(&self, patch: &Patch) -> Option<String> {
        let Finding { path, line, .. } = self;
        let from = self.from.unwrap_or(*line);
        if self.body.trim().is_empty() {
            return Some(format!("{path}:{line}: the finding has no text"));
        }
        let Some(file) = patch.file(path) else {
            return Some(format!("{path} isn't among the changes. {ELSEWHERE}"));
        };
        let lines = if self.removed { &file.before } else { &file.after };
        let Some(first) = lines.get(&from).filter(|_| lines.contains_key(line)) else {
            let (at, shown) = (if lines.contains_key(&from) { *line } else { from }, ranges(lines));
            return Some(format!("{path}:{at} isn't among the changes, which show {shown}. {ELSEWHERE}"));
        };
        if from > *line || !(from..*line).all(|at| lines.contains_key(&at)) {
            return Some(format!("{path}: the changes don't show all lines from {from} to {line}"));
        }
        (first.trim() != self.code.trim()).then(|| self.misplaced(from, first, lines))
    }

    /// What to say when the line `at` says something else than it should.
    fn misplaced(&self, at: u32, there: &str, lines: &BTreeMap<u32, &str>) -> String {
        let code = self.code.trim();
        let same = lines.iter().filter(|(_, text)| text.trim() == code).map(|(at, _)| at.to_string());
        let same: Vec<String> = same.collect();
        let same = if same.is_empty() { "no line of the changes".into() } else { same.join(", ") };
        let (path, there) = (&self.path, text::clean(there.trim()));
        format!("{path}:{at} says `{there}`. What you gave as its code is in {same}")
    }
}

const ELSEWHERE: &str = "Put it at the changed line that it comes from, or in the summary";

/// Which lines there are, such as `10–14, 20`.
fn ranges(lines: &BTreeMap<u32, &str>) -> String {
    let mut all: Vec<(u32, u32)> = Vec::new();
    for at in lines.keys() {
        match all.last_mut() {
            Some((_, last)) if *last + 1 == *at => *last = *at,
            _ => all.push((*at, *at)),
        }
    }
    let words =
        all.iter().map(|(from, to)| if from == to { from.to_string() } else { format!("{from}–{to}") });
    let words: Vec<String> = words.collect();
    if words.is_empty() { "none there".into() } else { words.join(", ") }
}
