//! `sidestack security`: what the app's Security tab shows, for agents. It never prints a secret, because what an agent
//! reads stays in its session.

use std::path::Path;

use anyhow::Result;
use sidestack_core::describe::insights::{date, day};
use sidestack_core::describe::{count, security as words};
use sidestack_core::security::packages::{Package, Use};
use sidestack_core::security::secrets::{HARMLESS, Leak, Open, Secrets};
use sidestack_core::security::updates::{Update, Updates};
use sidestack_core::{Facts, Sidestack, text};

use crate::render::{Part, Style, heading, list_most};

/// Lines of each list, and places of a secret.
const MOST: usize = 30;
const PLACES: usize = 5;

/// About the project that the folder `here` is in.
pub fn run(sidestack: &Sidestack, here: &Path, style: &Style) -> Result<String> {
    let facts = sidestack.facts_with_sessions_at(here)?;
    let mut out = style.bold(&text::clean(&facts.project.key())) + "\n";
    for part in secrets(&sidestack.secrets(&facts)?).into_iter().chain([updates(sidestack, &facts)?]) {
        heading(&mut out, part.name, style);
        list_most(&mut out, &part, MOST, "");
    }
    Ok(out)
}

/// Which projects are built from a package.
pub fn uses(sidestack: &Sidestack, package: &str) -> Result<String> {
    let found = sidestack.uses(package)?;
    if found.is_empty() {
        return Ok(format!("No lockfile of your projects names {}.\n", text::clean(package)));
    }
    let line = |(project, package): &Use| {
        let Package { ecosystem, name, version, .. } = package;
        let line = format!("{} has {name} {version} ({})", project.key(), ecosystem.label());
        format!("{} in {}\n", text::clean(&line), words::named_in(package))
    };
    Ok(found.iter().map(line).collect())
}

/// The updates by lists of today, if the user has allowed to download those. Otherwise with the reason why not.
fn latest(sidestack: &Sidestack, facts: &Facts) -> Result<(Updates, String)> {
    let read = sidestack.updates(facts)?;
    if read.ecosystems.is_empty() {
        return Ok((read, String::new()));
    }
    if !sidestack.config.known_holes {
        let lists = words::download(&read.ecosystems);
        let why = format!(
            "Holes in packages aren't known without public lists ({lists}). The user can allow to download them in the \
             Security tab."
        );
        return Ok((read, why));
    }
    match sidestack.refresh_lists(&read.ecosystems) {
        Ok(()) => Ok((sidestack.updates(facts)?, String::new())),
        Err(e) => Ok((read, format!("The latest lists of known holes can't be downloaded: {e:#}."))),
    }
}

fn updates(sidestack: &Sidestack, facts: &Facts) -> Result<Part> {
    let (read, problem) = latest(sidestack, facts)?;
    let part = |conclusion, lines| Part { name: "updates", conclusion, lines };
    let Some(time) = read.time.filter(|_| read.packages > 0) else {
        let why = if read.packages == 0 { words::updates(&read) } else { problem };
        return Ok(part(why, Vec::new()));
    };
    let mut conclusion = format!("{} As of {}. {problem}", words::updates(&read), date(day(time)));
    conclusion.truncate(conclusion.trim_end().len());
    if read.is_foreign {
        conclusion += " None of the commits here is the user's, so this is up to others.";
    }
    conclusion.extend(words::unmaintained(&read.unmaintained).map(|note| format!(" {note}")));
    if !read.all.is_empty() {
        conclusion += " The percentage is how likely attackers use the worst hole in the next 30 days.";
    }
    Ok(part(conclusion, read.all.iter().map(update).collect()))
}

fn update(update: &Update) -> String {
    let worst = update.holes.first().map(words::hole_name).unwrap_or_default();
    let (what, place) = (words::update(update), words::named_in(&update.package));
    format!("{what} in {place}: {}, {worst}", words::holes(update))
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
