//! `sidestack pr`: how agents get their work to GitHub. They appear there as the user's app, not as the user.

use std::io::{self, IsTerminal};
use std::path::Path;

use anyhow::{Result, ensure};
use jiff::Timestamp;
use sidestack_core::describe::{count, pulls as words};
use sidestack_core::sending::Proposal;
use sidestack_core::{Sidestack, text};

#[derive(Debug, Clone, Copy)]
pub enum Request<'a> {
    Create(Proposal<'a>),
    Push,
    /// By number, like the others below.
    Merge(u64),
    Show(u64),
    Review(u64),
    /// With what was checked.
    Approve(u64, &'a str),
    /// A thread by its id, with the answer.
    Resolve(u64, &'a str, &'a str),
}

/// What is asked for, from the words behind `pr`. A description may begin with a dash, as a list does, so nothing in here
/// is an option.
pub fn parse<'a>(words: &[&'a str]) -> Option<Request<'a>> {
    match *words {
        ["create", title, body] => Some(Request::Create(Proposal { title, body })),
        ["push"] => Some(Request::Push),
        ["merge", number] => parse_number(number).map(Request::Merge),
        ["show", number] => parse_number(number).map(Request::Show),
        ["review", number] => parse_number(number).map(Request::Review),
        ["approve", number, why] => parse_number(number).map(|number| Request::Approve(number, why)),
        ["resolve", number, thread, answer] => {
            parse_number(number).map(|number| Request::Resolve(number, thread, answer))
        }
        _ => None,
    }
}

fn parse_number(word: &str) -> Option<u64> {
    word.trim_start_matches('#').parse().ok()
}

/// Does it in the project of the folder `here`.
pub fn run(sidestack: &Sidestack, here: &Path, request: Request) -> Result<String> {
    match request {
        Request::Create(proposal) => send(sidestack, here, Some(proposal)),
        Request::Push => send(sidestack, here, None),
        Request::Merge(number) => merge(sidestack, here, number),
        Request::Show(number) => {
            let pull = sidestack.pull_for_agent(&sidestack.facts_at(here)?, number)?;
            Ok(words::for_agent(&pull, Timestamp::now()))
        }
        Request::Review(number) => review(sidestack, here, number),
        Request::Approve(number, why) => approve(sidestack, here, number, why),
        Request::Resolve(number, thread, answer) => {
            let done = sidestack.resolve_for_agent(&sidestack.facts_at(here)?, number, thread, answer)?;
            let out = format!(
                "Answered at {} on #{number} and resolved that thread as {}: {}\n",
                done.place, done.by, done.url
            );
            Ok(text::clean(&out))
        }
    }
}

fn approve(sidestack: &Sidestack, here: &Path, number: u64, why: &str) -> Result<String> {
    let approved = sidestack.approve_for_agent(&sidestack.facts_at(here)?, number, why)?;
    let then = match approved.counts {
        true => format!("When the user wants it merged, `sidestack pr merge {number}` does that now."),
        false => "To merge it, `sidestack pr merge` still wants the approval of the user.".into(),
    };
    Ok(text::clean(&format!("Approved #{number} as {}: {}\n{then}\n", approved.by, approved.url)))
}

/// Writes the findings that come in as JSON.
fn review(sidestack: &Sidestack, here: &Path, number: u64) -> Result<String> {
    let input = io::stdin();
    ensure!(
        !input.is_terminal(),
        "the findings are missing. They come as JSON, as in `sidestack pr review 12 < FILE`"
    );
    let findings = io::read_to_string(input)?;
    let written = sidestack.write_findings(&sidestack.facts_at(here)?, number, &findings)?;
    let mut out = format!(
        "Wrote {} and the summary on #{number} as {}: {}\n",
        count(written.findings, "finding"),
        written.author,
        written.url
    );
    if written.is_outdated {
        out += "The pull request has got other commits meanwhile, which aren't reviewed. Tell the user.\n";
    }
    Ok(text::clean(&out))
}

fn merge(sidestack: &Sidestack, here: &Path, number: u64) -> Result<String> {
    let merged = sidestack.merge_approved(&sidestack.facts_at(here)?, number)?;
    let base = &merged.base;
    let out = format!(
        "Merged #{number} into {base} on GitHub as {}: {}\nHere, {base} is as it was. The user gets it with `git pull`.\n",
        merged.by, merged.url
    );
    Ok(text::clean(&out))
}

/// Pushes the branch that is checked out.
fn send(sidestack: &Sidestack, here: &Path, proposal: Option<Proposal>) -> Result<String> {
    if let Some(Proposal { title, body }) = proposal {
        ensure!(
            !title.trim().is_empty() && !body.trim().is_empty(),
            "say in the title and description what it is for"
        );
    }
    let facts = sidestack.facts_at(here)?;
    let sent = sidestack.send(&facts, proposal)?;
    let commits = count(sent.commits, "commit");
    let mut out = match sent.is_new {
        true => format!(
            "Opened #{} as {}, with {commits} on {}: {}\n",
            sent.number, sent.author, sent.branch, sent.url
        ),
        false => format!("Pushed {commits} on {} to #{}: {}\n", sent.branch, sent.number, sent.url),
    };
    if !sent.is_new && proposal.is_some() {
        out += "It was open already, so its title and description are as they were.\n";
    }
    let changed = facts.git.map_or(0, |git| git.changed.len());
    if changed > 0 {
        out += &format!("Not in it, because it isn't committed: {}.\n", count(changed, "changed file"));
    }
    Ok(text::clean(&out))
}

#[cfg(test)]
mod tests {
    use super::{Request, parse};

    #[test]
    fn a_description_can_begin_with_a_dash() {
        let new = parse(&["create", "Add login", "- Keeps the session\n- --json works"]);
        let Some(Request::Create(new)) = new else { panic!("{new:?}") };
        assert_eq!((new.title, new.body), ("Add login", "- Keeps the session\n- --json works"));
        assert!(matches!(parse(&["push"]), Some(Request::Push)));
        for number in ["12", "#12"] {
            assert!(matches!(parse(&["merge", number]), Some(Request::Merge(12))));
        }
        assert!(matches!(parse(&["show", "12"]), Some(Request::Show(12))));
        assert!(matches!(parse(&["review", "12"]), Some(Request::Review(12))));
        assert!(matches!(parse(&["approve", "#12", "- Ran it"]), Some(Request::Approve(12, "- Ran it"))));
        let resolve = parse(&["resolve", "12", "PRRT_a", "- Fixed"]);
        assert!(matches!(resolve, Some(Request::Resolve(12, "PRRT_a", "- Fixed"))));
        let wrong: [&[&str]; 10] = [
            &["approve", "12"],
            &["resolve", "12", "PRRT_a"],
            &["create"],
            &["create", "Add login"],
            &["push", "main"],
            &["push", "--force"],
            &["merge"],
            &["merge", "login"],
            &["merge", "12", "--admin"],
            &[],
        ];
        for wrong in wrong {
            assert!(parse(wrong).is_none(), "{wrong:?}");
        }
    }
}
