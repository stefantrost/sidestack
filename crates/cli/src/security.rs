//! `sidestack security`: what the app's Security tab shows, for agents. It never prints a secret, because what an agent
//! reads stays in its session.

use std::path::Path;

use anyhow::Result;
use sidestack_core::describe::count;
use sidestack_core::describe::security as words;
use sidestack_core::security::secrets::{HARMLESS, Leak, Open, Secrets};
use sidestack_core::{Sidestack, text};

use crate::render::{Part, Style, heading, list_most};

/// Lines of each list, and places of a secret.
const MOST: usize = 30;
const PLACES: usize = 5;

/// About the project that the folder `here` is in.
pub fn run(sidestack: &Sidestack, here: &Path, style: &Style) -> Result<String> {
    let facts = sidestack.facts_with_sessions_at(here)?;
    let mut out = style.bold(&text::clean(&facts.project.key())) + "\n";
    for part in secrets(&sidestack.secrets(&facts)?) {
        heading(&mut out, part.name, style);
        list_most(&mut out, &part, MOST, "");
    }
    Ok(out)
}

/// What the gate says about keys and tokens, with their places.
pub fn refused(leaks: &[Leak]) -> (String, Vec<String>) {
    let conclusion = format!(
        "Keys or tokens in files. Read them from somewhere outside of the repository. For a made-up one, say “{HARMLESS}” \
         in a comment on its line:"
    );
    (conclusion, leaks.iter().map(|leak| words::leak(leak, PLACES)).collect())
}

fn secrets(read: &Secrets) -> Vec<Part> {
    let mut conclusion = words::leaks(read);
    if !read.leaks.is_empty() {
        conclusion += &format!(
            " {} Only the user can do that, and notes it in the Security tab. Don't print a secret: that would put it \
             in one more session. A comment “{HARMLESS}” on its line takes a made-up one off this list.",
            words::ADVICE
        );
    }
    if !read.revoked.is_empty() {
        conclusion += &format!(" The user has revoked {}.", count(read.revoked.len(), "other"));
    }
    let leaks = read.leaks.iter().map(|leak| words::leak(leak, PLACES)).collect();
    let mut parts = vec![Part { name: "secrets", conclusion, lines: leaks }];
    if !read.open.is_empty() {
        let conclusion = words::open_files(&read.open);
        let line = |open: &Open| {
            format!("{}, {}, {}", open.path, count(open.values, "secret value"), words::why(open.why))
        };
        parts.push(Part {
            name: "files for secrets",
            conclusion,
            lines: read.open.iter().map(line).collect(),
        });
    }
    parts
}
