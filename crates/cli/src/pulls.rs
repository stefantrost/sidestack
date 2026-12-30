//! `sidestack pr`: how agents get their work to GitHub. They appear there as the user's app, not as the user.

use std::path::Path;

use anyhow::{Result, ensure};
use sidestack_core::describe::count;
use sidestack_core::sending::Proposal;
use sidestack_core::{Sidestack, text};

#[derive(Debug, Clone, Copy)]
pub enum Request<'a> {
    Create(Proposal<'a>),
    Push,
    /// By number.
    Merge(u64),
}

/// What is asked for, from the words behind `pr`. A description may begin with a dash, as a list does, so nothing in here
/// is an option.
pub fn parse<'a>(words: &[&'a str]) -> Option<Request<'a>> {
    match *words {
        ["create", title, body] => Some(Request::Create(Proposal { title, body })),
        ["push"] => Some(Request::Push),
        ["merge", number] => number.trim_start_matches('#').parse().ok().map(Request::Merge),
        _ => None,
    }
}

/// Does it in the project of the folder `here`.
pub fn run(sidestack: &Sidestack, here: &Path, request: Request) -> Result<String> {
    match request {
        Request::Create(proposal) => send(sidestack, here, Some(proposal)),
        Request::Push => send(sidestack, here, None),
        Request::Merge(number) => merge(sidestack, here, number),
    }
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
        let wrong: [&[&str]; 8] = [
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
