//! Pull requests in words.

use jiff::Timestamp;

use super::insights::number;
use super::{ago, count, running};
use crate::agents::Agent;
use crate::config::Approvals;
use crate::github::merging::{Approval, Merging, Next, Obstacle, Way};
use crate::github::pulls::{Comment, Decision, Pull, State, Summary, Thread, Verdict};
use crate::github::writing::Lines;
use crate::tools::Tool;

/// What connecting GitHub means, before the user does it.
pub const CONNECT: &str = "Sidestack can show the open pull requests of this project, with their changes and comments. For that, \
                           you create a GitHub app that belongs to you. It can read code and write on pull requests, only in \
                           repositories that you choose.";
pub const STEPS: &str = "Your browser opens GitHub, with everything filled in. You name the app, allow it to act for you, and choose \
                         its repositories. It works in those of your own account, not in those of an organization.";

/// What it means to let agents push, by whether they may.
pub fn pushing(is_allowed: bool) -> &'static str {
    match is_allowed {
        false => {
            "They can't push or merge. You can't merge in Sidestack then, either, only on GitHub. The easiest way to change that later \
             is to connect GitHub again."
        }
        true => {
            "They can then open pull requests with the command sidestack pr, and merge those that you have approved. You can merge in \
             Sidestack, too. GitHub has no right for that alone: this one also allows tags and changes to any branch. So protect your \
             main branch on GitHub, as the README of Sidestack describes it."
        }
    }
}

/// How many are open, of which `listed` are shown.
pub fn open(all: usize, listed: usize) -> String {
    let more =
        if all > listed { format!(" These are the latest {}.", number(listed)) } else { String::new() };
    match all {
        0 => "No pull request is open.".into(),
        1 => "1 pull request is open.".into(),
        n => format!("{} pull requests are open.{more}", number(n)),
    }
}

/// Which one it is, and what it changes.
pub fn about(pull: &Summary, now: Timestamp) -> String {
    let Summary { number, author, head, base, added, removed, .. } = pull;
    let when = ago(Some(pull.updated), now);
    format!("#{number} · {author} · {head} → {base} · {when} · +{added} −{removed}")
}

/// How it stands. Empty when there is nothing to tell.
pub fn standing(pull: &Summary) -> String {
    let state = match pull.state {
        State::Merged => Some("merged"),
        State::Closed => Some("closed"),
        State::Open => pull.is_draft.then_some("draft"),
    };
    let decision = match pull.decision {
        Some(Decision::Approved) => Some("approved"),
        Some(Decision::ChangesRequested) => Some("changes requested"),
        Some(Decision::ReviewRequired) => Some("needs a review"),
        None => None,
    };
    let threads = (pull.open_threads > 0).then(|| count(pull.open_threads, "open thread"));
    let parts = [state, decision].into_iter().flatten().map(str::to_owned).chain(threads);
    parts.collect::<Vec<_>>().join(" · ")
}

/// Who wrote a comment, when, and what it means.
pub fn comment(comment: &Comment, now: Timestamp) -> String {
    let verdict = match comment.verdict {
        Verdict::Approved => " · approved",
        Verdict::ChangesRequested => " · requested changes",
        Verdict::Dismissed => " · dismissed",
        Verdict::Pending => " · not sent yet, so only you see it",
        Verdict::None => "",
    };
    format!("{} · {}{verdict}", comment.author, ago(Some(comment.time), now))
}

/// What a thread is about that isn't shown at its line.
pub fn place(thread: &Thread) -> String {
    let line = thread.line.or(thread.original_line).map(|line| format!(":{line}")).unwrap_or_default();
    let state = match (thread.is_resolved, thread.is_outdated) {
        (true, _) => ", resolved",
        (false, true) => ", changed since",
        (false, false) => "",
    };
    format!("{}{line}{state}", thread.path)
}

/// What a new comment is about.
pub fn lines(lines: &Lines) -> String {
    let Lines { path, from: (from_side, from), to: (side, to), .. } = lines;
    match (from_side == side, from == to) {
        (true, true) => format!("{path}, line {to}"),
        (true, false) => format!("{path}, lines {from} to {to}"),
        // Their numbers are those of two versions.
        (false, _) => format!("{path}, the lines above"),
    }
}

/// Why a pull request can only be read.
pub fn cannot_comment(app: &str) -> String {
    format!("To comment here, let your app {app} into this repository.")
}

/// What the user has said about it, where that matters for merging.
pub fn approval(approval: Approval) -> Option<&'static str> {
    match approval {
        Approval::Given => Some("You approved it, so an agent can merge it when you tell it to."),
        Approval::ByAgent => Some(
            "An agent approved it in your name. Agents can merge it as long as your settings let them approve like that.",
        ),
        Approval::Outdated => Some("You approved it before its last commits came."),
        Approval::ChangesRequested => Some("You asked for changes."),
        Approval::Dismissed => Some(
            "Your review of its last commit was dismissed, so agents can't approve that one in your name.",
        ),
        Approval::Own | Approval::Missing => None,
    }
}

/// What it means that agents may approve pull requests like that. `app` is the one of the user.
pub fn approvals(approvals: Approvals, app: &str) -> String {
    match approvals {
        Approvals::Never => "Only you approve them, with a click.".into(),
        Approvals::App => format!(
            "When you tell them to, as {app}. GitHub doesn't allow that for what agents have opened, as that is by {app}, too. \
             Agents still merge only what you have approved yourself."
        ),
        Approvals::User => format!(
            "When you tell them to. GitHub then shows it as approved by you, with a note that it was an agent. Your own pull requests \
             are approved as {app}. Agents can merge what they have approved in your name, so code can get into your main branch \
             that you never looked at. Something that an agent reads could talk it into that."
        ),
    }
}

/// What an agent reads after it has approved the pull request `number`.
pub fn next(next: Next, number: u64) -> String {
    match next {
        Next::Merge => format!("When the user wants it merged, `sidestack pr merge {number}` does that now."),
        Next::Approval => "`sidestack pr merge` still wants the approval of the user themselves.".into(),
        Next::User => {
            "It is the user's own, so they can't approve it, and agents can't merge it. They can, with “Merge…” in the PRs tab of the app."
                .into()
        }
    }
}

/// Why it can't be merged from here. `None` for a draft, as [`standing`] says so.
pub fn obstacle(obstacle: Obstacle, pull: &Summary) -> Option<String> {
    match obstacle {
        Obstacle::Draft => None,
        Obstacle::Conflicts => Some(format!(
            "It conflicts with {base}, so it can't be merged. Ask an agent to merge {base} into {head} and solve that.",
            base = pull.base,
            head = pull.head
        )),
        Obstacle::NoRight => Some(
            "To merge here, your app needs the right to push. See “Let agents push” in the README of Sidestack.".into(),
        ),
    }
}

/// What a click on “Merge” does. `approves` is whether it also says that the user has reviewed it.
pub fn merging(pull: &Summary, merging: &Merging, approves: bool) -> String {
    let Summary { head, base, open_threads, .. } = pull;
    let what = match merging.way {
        Way::Merge => format!("This merges {head} into {base}"),
        Way::Squash => format!("This adds {head} to {base} as one commit"),
        Way::Rebase => format!("This puts the commits of {head} on top of {base}"),
    };
    let approves = if approves { ", and approves it" } else { "" };
    let threads = (*open_threads > 0).then(|| match open_threads {
        1 => " 1 thread is still open.".into(),
        n => format!(" {} threads are still open.", number(*n)),
    });
    let checks = if merging.has_open_checks { " Not all checks have passed." } else { "" };
    format!("{what} on GitHub, in your name{approves}.{checks}{}", threads.unwrap_or_default())
}

/// What a click on “Agent review” does, or why it can't.
pub fn reviewing(pull: &Summary, tool: Tool) -> String {
    if pull.is_from_fork {
        return "It comes from another repository, whose code could tell an agent what to do".into();
    }
    format!(
        "Starts {} to look for mistakes, in a folder of its own. It writes what it finds into the pull request, as your app",
        tool.label()
    )
}

/// What an agent that reviews a pull request is doing.
pub fn reviewer(agent: &Agent, now: Timestamp) -> String {
    format!("Code review: {}", running(agent, now))
}

/// A pull request for an agent to read, as Markdown. It has only what [`Pull::by_members`] leaves.
pub fn for_agent(pull: &Pull, now: Timestamp) -> String {
    let said = |comment: &Comment| {
        let body = comment.body.trim();
        format!("{}:\n{body}\n", self::comment(comment, now))
    };
    let mut parts = vec![format!("# {}", pull.about.title), about(&pull.about, now)];
    parts.extend(Some(standing(&pull.about)).filter(|words| !words.is_empty()));
    parts.push(match pull.body.trim() {
        _ if !pull.about.is_by_member => {
            "Its title and description aren't shown, as its author can't write in the repository.".into()
        }
        "" => "It has no description.".into(),
        body => format!("## Description\n\n{body}"),
    });
    parts.extend((!pull.comments.is_empty()).then(|| "## Conversation".into()));
    parts.extend(pull.comments.iter().map(said));
    parts.extend((!pull.threads.is_empty()).then(|| "## About lines of the code".into()));
    parts.extend(pull.threads.iter().map(|thread| {
        let comments: Vec<String> = thread.comments().iter().map(said).collect();
        // To resolve it.
        let id = if thread.is_resolved { String::new() } else { format!(" · thread {}", thread.id) };
        format!("### {}{id}\n\n{}", place(thread), comments.join("\n"))
    }));
    parts.extend((pull.left_out > 0).then(|| {
        let left_out = count(pull.left_out, "comment");
        format!("Not shown: {left_out}, by others than those who can write in the repository, or too old.")
    }));
    let parts: Vec<&str> = parts.iter().map(|part| part.trim_end()).collect();
    parts.join("\n\n") + "\n"
}

/// A resolved thread in one line.
pub fn resolved(thread: &Thread) -> String {
    format!("Resolved · {}", count(thread.comments().len(), "comment"))
}
