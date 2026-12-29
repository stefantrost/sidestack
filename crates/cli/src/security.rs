//! `sidestack security`: what the app's Security tab shows, for agents. It never prints a secret, because what an agent
//! reads stays in its session.

use std::path::Path;

use anyhow::Result;
use sidestack_core::describe::insights::{date, day};
use sidestack_core::describe::{count, flows, security as words};
use sidestack_core::security::packages::{Package, Use};
use sidestack_core::security::requests::{Before, Request, Requests};
use sidestack_core::security::rights::Right;
use sidestack_core::security::secrets::{HARMLESS, Leak, Open, Secrets};
use sidestack_core::security::updates::{Update, Updates};
use sidestack_core::{Facts, Sidestack, text};

use crate::render::{Part, Style, heading, list_most};

/// Lines of each list, and places of a secret.
const MOST: usize = 30;
const PLACES: usize = 5;
/// Requests of a group.
const REQUESTS: usize = 10;

/// About the project that the folder `here` is in.
pub fn run(sidestack: &Sidestack, here: &Path, style: &Style) -> Result<String> {
    let facts = sidestack.facts_with_sessions_at(here)?;
    let mut out = style.bold(&text::clean(&facts.project.key())) + "\n";
    let requests = requests(&sidestack.requests(&facts)?);
    let parts = secrets(&sidestack.secrets(&facts)?).into_iter().chain([updates(sidestack, &facts)?]);
    for part in parts.chain(requests).chain(rights(&sidestack.rights(&facts)?)) {
        heading(&mut out, part.name, style);
        list_most(&mut out, &part, MOST, "");
    }
    Ok(out)
}

/// All packages of the project that the folder `here` is in, those that it asks for first.
pub fn packages(sidestack: &Sidestack, here: &Path) -> Result<String> {
    let read = sidestack.packages(&sidestack.facts_with_sessions_at(here)?)?;
    let mut order: Vec<usize> = (0..read.all.len()).collect();
    order.sort_by_key(|at| !read.all[*at].is_asked);
    let mut out = words::packages(&read) + "\n";
    if !read.all.is_empty() {
        let is_allowed = sidestack.config.package_folders;
        let ask = match read.lacks_downloaded_licenses() && !is_allowed {
            true => {
                " Those of Rust and Go are in ~/.cargo and ~/go. The user can allow to read them there in the Security tab."
            }
            false => words::not_downloaded(&read, is_allowed),
        };
        out += &format!("{}{ask}{}\n\n", words::licenses(&read), words::unknown(&read));
    }
    for at in order {
        let package = &read.all[at];
        let asked = if package.is_asked { "asked for in" } else { "in" };
        let about = [
            format!("{} ({})", words::package(package), package.ecosystem.label()),
            words::about_package(&read, at),
            format!("{asked} {}", words::named_in(package)),
        ];
        let about: Vec<String> = about.into_iter().filter(|words| !words.is_empty()).collect();
        out += &(about.join(", ") + "\n");
    }
    Ok(out)
}

/// The same for other programs.
pub fn sbom(sidestack: &Sidestack, here: &Path) -> Result<String> {
    sidestack.sbom(&sidestack.facts_with_sessions_at(here)?)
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

/// What runs before the requests, if the project takes any.
fn requests(read: &Requests) -> Option<Part> {
    let mut conclusion = format!("{} {}", words::requests(read), words::REQUESTS);
    conclusion.extend(words::shared(&read.shared).map(|note| format!(" {note}")));
    let before = read.common.iter().chain(read.groups.iter().flat_map(|group| &group.before));
    let mut lines: Vec<String> = Vec::new();
    for line in before.filter_map(function) {
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.extend(read.groups.iter().map(|group| {
        let names = |request: &Request| match flows::changes(&request.outcome) {
            changes if changes.is_empty() => request.name.clone(),
            changes => format!("{} ({changes})", request.name),
        };
        let mut all: Vec<String> = group.requests.iter().take(REQUESTS).map(names).collect();
        let more = group.requests.len().saturating_sub(REQUESTS);
        all.extend((more > 0).then(|| format!("and {more} more")));
        format!("{}: {}: {}", words::before(group, read), words::group(group), all.join(", "))
    }));
    (!read.groups.is_empty()).then_some(Part { name: "requests", conclusion, lines })
}

fn rights(all: &[Right]) -> Option<Part> {
    let conclusion = format!("{} {}", words::rights(all)?, words::about_rights(all));
    let line = |right: &Right| format!("{}:{}: {}", right.path, right.line, words::right(right));
    Some(Part { name: "rights", conclusion, lines: all.iter().map(line).collect() })
}

/// Where the code of something is that runs before a request, and what it says about itself.
fn function(Before { name, about, place }: &Before) -> Option<String> {
    let (path, line) = place.as_ref()?;
    let about = if about.is_empty() { String::new() } else { format!(": {about}") };
    Some(format!("{name} is in {path}:{line}{about}"))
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
