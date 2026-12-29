//! `sidestack pr`: how agents get their work to GitHub. They appear there as the user's app, not as the user.

use std::path::Path;

use anyhow::{Result, ensure};
use sidestack_core::describe::count;
use sidestack_core::sending::Proposal;
use sidestack_core::{Sidestack, text};

/// What is asked for, from the words behind `pr`. A description may begin with a dash, as a list does, so nothing in here
/// is an option.
pub fn parse<'a>(words: &[&'a str]) -> Option<Option<Proposal<'a>>> {
    match *words {
        ["create", title, body] => Some(Some(Proposal { title, body })),
        ["push"] => Some(None),
        _ => None,
    }
}

/// Pushes the branch that is checked out in the project of the folder `here`.
pub fn run(sidestack: &Sidestack, here: &Path, proposal: Option<Proposal>) -> Result<String> {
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
    use super::parse;

    #[test]
    fn a_description_can_begin_with_a_dash() {
        let new = parse(&["create", "Add login", "- Keeps the session\n- --json works"]).unwrap().unwrap();
        assert_eq!((new.title, new.body), ("Add login", "- Keeps the session\n- --json works"));
        assert!(parse(&["push"]).unwrap().is_none());
        for wrong in [&["create"][..], &["create", "Add login"], &["push", "main"], &["push", "--force"], &[]]
        {
            assert!(parse(wrong).is_none(), "{wrong:?}");
        }
    }
}
