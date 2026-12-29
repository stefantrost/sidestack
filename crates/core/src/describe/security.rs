//! What the parts of the Security tab come to, in a sentence, and their places in words.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use super::insights::{date, day, files, number};
use super::{Sign, Topic, count, list};
use crate::security::lockfiles::GO_ITSELF;
use crate::security::packages::{Ecosystem, Package, Packages};
use crate::security::requests::{Before, Group, Requests};
use crate::security::rights::{Reach, Right, What};
use crate::security::secrets::{Leak, Open, Place, Searched, Secrets, Why};
use crate::security::updates::{Hole, Update, Updates, Urgency};
use crate::text::clean;

/// What to do about leaks.
pub const ADVICE: &str = "Make a new one where it comes from and revoke the old one there. Taking it out isn't enough, \
                          because there can be copies.";

pub fn leaks(read: &Secrets) -> String {
    let unread = match read.searched.unread {
        0 => String::new(),
        1 => " 1 session can't be read.".into(),
        n => format!(" {} sessions can't be read.", number(n)),
    };
    let pushed = read.leaks.iter().filter(|leak| leak.is_pushed()).count();
    let conclusion = match (read.leaks.len(), pushed) {
        (0, _) => format!("Nothing that looks like a key or token is in {}.", searched(&read.searched)),
        (1, 0) => "1 secret is where it doesn't belong.".into(),
        (1, _) => "1 secret was pushed, so others may have it.".into(),
        (n, 0) => format!("{} secrets are where they don't belong.", number(n)),
        (n, pushed) => {
            let pushed = match pushed {
                1 => "1 was pushed, so others may have it.".into(),
                pushed => format!("{} were pushed, so others may have them.", number(pushed)),
            };
            format!("{} secrets are where they don't belong. {pushed}", number(n))
        }
    };
    conclusion + &unread
}

fn searched(searched: &Searched) -> String {
    let counted = |n: usize, what: &str| (n > 0).then(|| count(n, what));
    let mut all = vec![files(searched.files)];
    all.extend(counted(searched.commits, "commit"));
    all.extend(counted(searched.sessions, "session"));
    list(&all)
}

/// Where a secret is: a name, what kind of place that is, and since when.
pub struct Where {
    pub name: String,
    pub place: String,
    pub since: String,
}

pub fn place(place: &Place) -> Where {
    let since = place.time().map(|time| date(day(time))).unwrap_or_default();
    let (name, place) = match place {
        Place::File { path, line } => (clean(path), format!("line {line}")),
        Place::Commit { commit, path, is_pushed } => {
            let pushed = if *is_pushed { "pushed" } else { "not pushed" };
            let name = if path.is_empty() { "The message" } else { path };
            (clean(name), format!("commit {}, {pushed}", commit.hash))
        }
        Place::Session { tool, title, .. } => {
            let title = title.as_deref().unwrap_or("untitled");
            (clean(title), format!("session with {}", tool.label()))
        }
    };
    Where { name, place, since }
}

/// A leak in one line, with up to `most` of its places.
pub fn leak(leak: &Leak, most: usize) -> String {
    let places = leak.places.iter().take(most).map(|at| match at {
        // As most tools can open it.
        Place::File { path, line } => format!("{path}:{line}"),
        _ => {
            let Where { name, place, since } = place(at);
            format!("{name} ({place}, {since})")
        }
    });
    let places: Vec<String> = places.collect();
    let more = leak.places.len() - places.len();
    let more = if more > 0 { format!(" and {}", count(more, "more place")) } else { String::new() };
    format!("{}: {}{more}", leak.kind, places.join(", "))
}

/// What runs before the requests of a project.
pub fn requests(read: &Requests) -> String {
    let all: usize = read.groups.iter().map(|group| group.requests.len()).sum();
    let names = |all: &[Before]| list(&all.iter().map(|before| before.name.clone()).collect::<Vec<_>>());
    if !read.common.is_empty() {
        let (names, run) = (names(&read.common), if read.common.len() == 1 { "runs" } else { "run" });
        let more = if read.groups.len() > 1 { " What comes after that differs." } else { "" };
        return match all {
            1 => format!("{names} {run} before the only request.{more}"),
            n => format!("{names} {run} before all of the {} requests.{more}", number(n)),
        };
    }
    let open = read.groups.iter().find(|group| group.before.is_empty());
    match open.map_or(0, |group| group.requests.len()) {
        0 => format!("Something runs before each of the {} requests, but not the same.", number(all)),
        1 if all == 1 => "Nothing was found that runs before the only request.".into(),
        n if n == all => format!("Nothing was found that runs before the {} requests.", number(all)),
        n => format!("Nothing was found that runs before {} of the {} requests.", number(n), number(all)),
    }
}

/// What a group of requests has before it, besides what all have. With the file where another group has the same names.
pub fn before(group: &Group, read: &Requests) -> String {
    let names =
        |group: &Group| -> Vec<String> { group.before.iter().map(|before| before.name.clone()).collect() };
    let own = names(group);
    if own.is_empty() {
        let nothing = if read.common.is_empty() { "Nothing before" } else { "Nothing else before" };
        return nothing.into();
    }
    let is_clear = read.groups.iter().filter(|other| names(other) == own).count() == 1;
    let place = group.before.iter().rev().find_map(|before| before.place.as_ref());
    match place.filter(|_| !is_clear) {
        Some((path, _)) => format!("{} in {path}", own.join(" → ")),
        None => own.join(" → "),
    }
}

/// How many requests a group has, and how many of those change a table.
pub fn group(group: &Group) -> String {
    let requests = count(group.requests.len(), "request");
    match group.requests.iter().filter(|request| request.changes_data()).count() {
        0 => requests,
        1 => format!("{requests} · 1 changes data"),
        n => format!("{requests} · {} change data", number(n)),
    }
}

/// What the names don't tell.
pub const REQUESTS: &str = "A name doesn't tell whether the login is checked there, and a check can also be in the \
                            function of the request itself.";

/// Middleware that can run before some of the requests, too. `None` without any.
pub fn shared(names: &[String]) -> Option<String> {
    let has = if names.len() == 1 { "is" } else { "are" };
    (!names.is_empty())
        .then(|| format!("{} {has} set for many at once. For which ones isn't known here.", list(names)))
}

/// What workflows and agents may do. `None` when that isn't more than most need.
pub fn rights(all: &[Right]) -> Option<String> {
    let many = |wanted: fn(&What) -> bool| all.iter().filter(|right| wanted(&right.what)).count();
    let unsaid = match many(|what| *what == What::Unsaid) {
        0 => None,
        1 => Some("1 workflow doesn't say what it may do.".into()),
        n => Some(format!("{n} workflows don't say what they may do.")),
    };
    let whole = match many(|what| *what == What::All) {
        0 => None,
        1 => Some("1 workflow may change everything in the repository.".into()),
        n => Some(format!("{n} workflows may change everything in the repository.")),
    };
    let unasked = (many(|what| *what == What::Unasked) > 0).then(|| "An agent never asks here.".into());
    let rules = match many(|what| matches!(what, What::Rule(..))) {
        0 => None,
        1 => Some("1 rule lets agents do a lot without asking.".into()),
        n => Some(format!("{n} rules let agents do a lot without asking.")),
    };
    let words: Vec<String> = [unsaid, whole, unasked, rules].into_iter().flatten().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Why these matter, and what to do about them.
pub fn about_rights(all: &[Right]) -> String {
    let is_workflow = |right: &Right| matches!(right.what, What::Unsaid | What::All);
    let workflows = "Without “permissions” in a workflow, the repository's settings decide, and those can allow it to \
                     change the code. For most, “permissions: contents: read” is enough.";
    let agents = "What an agent reads, such as a web page, can try to lead it astray. What it may do without asking is \
                  how far that gets.";
    let has = [(all.iter().any(is_workflow), workflows), (!all.iter().all(is_workflow), agents)];
    has.into_iter().filter(|(has, _)| *has).map(|(_, words)| words).collect::<Vec<_>>().join(" ")
}

pub fn right(right: &Right) -> String {
    let (rule, reach) = match &right.what {
        What::Unsaid => return "doesn't say what it may do".into(),
        What::All => return "may change everything in the repository".into(),
        What::Unasked => return "never asks".into(),
        What::Rule(rule, reach) => (rule, reach),
    };
    let reach = match reach {
        Reach::Command => "any command",
        Reach::Code => "any code",
        Reach::Administrator => "commands as administrator",
        Reach::Network => "any address on the network",
        Reach::Files => "any file, to delete it",
        Reach::Computer => "the whole computer, by a container",
        Reach::Remote => "changes on the remote",
    };
    format!("{rule}: {reach}")
}

/// What of all this can't wait: a secret that leaked, a package that is an attack, and a hole that attackers use.
pub fn urgent(secrets: &Secrets, updates: Option<&Updates>) -> Option<Sign> {
    let all = updates.map_or(&[][..], |updates| &updates.all);
    let many = |urgency: Urgency| all.iter().filter(|update| update.urgency() == urgency).count();
    let (attacks, exploited) = (many(Urgency::Malicious), many(Urgency::Exploited));
    let words = [
        (secrets.leaks.len(), "1 secret is where it doesn't belong.", "secrets are where they don't belong."),
        (attacks, "1 package is an attack.", "packages are attacks."),
        (exploited, "Attackers use a hole in 1 package.", "packages have holes that attackers use."),
    ];
    let words = words.into_iter().filter(|(n, ..)| *n > 0);
    let words = words.map(|(n, one, more)| if n == 1 { one.into() } else { format!("{} {more}", number(n)) });
    let words: Vec<String> = words.collect();
    let count = secrets.leaks.len() + attacks + exploited;
    (count > 0).then(|| Sign { about: Topic::Security, count, words: words.join("\n") })
}

/// How many packages there are, and how many of them the project asks for.
pub fn packages(read: &Packages) -> String {
    let of = |ecosystem: Ecosystem| read.all.iter().filter(|package| package.ecosystem == ecosystem).count();
    let kinds = Ecosystem::ALL.map(|ecosystem| (of(ecosystem), ecosystem.label()));
    let kinds: Vec<(usize, &str)> = kinds.into_iter().filter(|(n, _)| *n > 0).collect();
    let all = match kinds[..] {
        [] => return "No lockfile here names the packages that the project is built from.".into(),
        [(1, kind)] => return format!("1 {kind} package."),
        [(n, kind)] => format!("{} {kind} packages.", number(n)),
        _ => {
            let kinds: Vec<String> = kinds.iter().map(|(n, kind)| format!("{} {kind}", number(*n))).collect();
            format!("{} packages: {}.", number(read.all.len()), list(&kinds))
        }
    };
    let asked = match read.all.iter().filter(|package| package.is_asked).count() {
        0 => "",
        n if n == read.all.len() => " The project itself asks for all of them.",
        1 => " The project itself asks for 1 of them, and that one brings the others.",
        n => &format!(" The project itself asks for {} of them, and those bring the others.", number(n)),
    };
    let dev = match read.all.iter().filter(|package| package.is_dev).count() {
        0 => String::new(),
        n => format!(" {} only there for development.", are(n)),
    };
    format!("{all}{asked}{dev}")
}

fn are(n: usize) -> String {
    if n == 1 { "1 is".into() } else { format!("{} are", number(n)) }
}

/// What to tell before the user allows to look for licenses there. Always names both folders, because the answer counts
/// for all projects.
pub const PACKAGE_FOLDERS: &str = "Rust and Go keep the packages they download in ~/.cargo and ~/go, with their licenses. \
                                   These are outside of your project folders, so Sidestack only reads them there if you \
                                   allow it. It opens nothing else in them.";

/// How many packages have which license, the most common first. Says why when none is known.
pub fn licenses(read: &Packages) -> String {
    /// More aren't named one by one.
    const MOST: usize = 6;
    let mut licenses: BTreeMap<&str, usize> = BTreeMap::new();
    for license in read.all.iter().filter_map(|package| package.license.as_deref()) {
        *licenses.entry(license).or_default() += 1;
    }
    if licenses.is_empty() {
        return "Their licenses aren't in the files that Sidestack may read.".into();
    }
    let known: usize = licenses.values().sum();
    let mut licenses: Vec<(&str, usize)> = licenses.into_iter().collect();
    licenses.sort_by_key(|(_, n)| Reverse(*n));
    let others: usize = licenses.iter().skip(MOST).map(|(_, n)| n).sum();
    let mut words: Vec<String> =
        licenses.iter().take(MOST).map(|(name, n)| format!("{} {name}", number(*n))).collect();
    words.extend((others > 0).then(|| count(others, "other")));
    words.extend((known < read.all.len()).then(|| format!("{} not known", number(read.all.len() - known))));
    format!("Licenses: {}.", words.join(", "))
}

/// What the lockfiles don't tell. Begins with a space.
pub fn unknown(read: &Packages) -> &'static str {
    let is_module = |package: &Package| package.ecosystem == Ecosystem::Go && package.name != GO_ITSELF;
    match read.all.iter().any(is_module) {
        true => " For Go, that isn't known: go.mod doesn't tell which module needs which.",
        false => "",
    }
}

/// Why licenses are still missing after the user has allowed to look for them. Begins with a space.
pub fn not_downloaded(read: &Packages, is_allowed: bool) -> &'static str {
    match is_allowed && read.lacks_downloaded_licenses() {
        true => {
            " Rust and Go packages without one were never downloaded here, or have a text that isn't a common one."
        }
        false => "",
    }
}

/// A package as people call it.
pub fn package(package: &Package) -> String {
    let name = if package.name == GO_ITSELF { "Go" } else { &package.name };
    clean(&format!("{name} {}", package.version))
}

/// What is worth knowing about a package: its license, where it is from if that is unusual, and what brings it.
pub fn about_package(read: &Packages, at: usize) -> String {
    /// More aren't named.
    const MOST: usize = 3;
    let (package, brought_by) = (&read.all[at], &read.brought_by[at]);
    let license = package.license.clone();
    let from = package.from.as_ref().map(|from| format!("from {}", place_of(from)));
    let mut names: Vec<String> = brought_by.iter().take(MOST).map(|at| read.all[*at].name.clone()).collect();
    names.extend((brought_by.len() > MOST).then(|| format!("{} more", brought_by.len() - MOST)));
    let by = (!package.is_asked && !names.is_empty()).then(|| format!("comes with {}", list(&names)));
    clean(&[license, from, by].into_iter().flatten().collect::<Vec<_>>().join(", "))
}

/// The address of a repository without what only programs need.
fn place_of(from: &str) -> &str {
    let from = from.split(['?', '#']).next().unwrap_or(from);
    from.split_once("://").map_or(from, |(_, place)| place)
}

/// Where one can read about a package.
pub fn package_page(package: &Package) -> String {
    let Package { ecosystem, name, version, from, .. } = package;
    if let Some(from) = from {
        return format!("https://{}", place_of(from).trim_start_matches("git@"));
    }
    match ecosystem {
        Ecosystem::Rust => format!("https://crates.io/crates/{name}/{version}"),
        Ecosystem::Npm => format!("https://www.npmjs.com/package/{name}/v/{version}"),
        Ecosystem::Python => format!("https://pypi.org/project/{name}/{version}/"),
        Ecosystem::Go if name == GO_ITSELF => "https://go.dev/doc/devel/release".into(),
        Ecosystem::Go => format!("https://pkg.go.dev/{name}@v{version}"),
    }
}

/// What the updates come to, what can't wait first. Says nothing about lists that aren't there.
pub fn updates(read: &Updates) -> String {
    let attacks = read.all.iter().filter(|update| update.urgency() == Urgency::Malicious).count();
    let updates: Vec<&Update> =
        read.all.iter().filter(|update| update.urgency() != Urgency::Malicious).collect();
    let words = match attacks {
        0 => return known_holes(read, &updates),
        1 => "1 package is an attack: remove it, and make new keys for all that was on this computer.".into(),
        n => format!(
            "{n} packages are attacks: remove them, and make new keys for all that was on this computer."
        ),
    };
    if updates.is_empty() { words } else { format!("{words} {}", known_holes(read, &updates)) }
}

fn known_holes(read: &Updates, updates: &[&Update]) -> String {
    let holes: usize = updates.iter().map(|update| update.holes.len()).sum();
    let (closed, open): (Vec<&Update>, Vec<&Update>) = updates.iter().partition(|update| update.to.is_some());
    if holes == 0 {
        return no_holes(read.packages);
    }
    let mut words = match (holes, closed.len()) {
        (holes, 0) => format!("There {} without an update so far.", are_holes(holes)),
        (1, _) => "There is 1 known hole. 1 update closes it.".into(),
        (holes, 1) => format!("There {}. 1 update {} them.", are_holes(holes), closes(updates, "closes")),
        (holes, n) => {
            format!("There {}. {} updates {} them.", are_holes(holes), number(n), closes(updates, "close"))
        }
    };
    if !closed.is_empty() && !open.is_empty() {
        words += &format!(" For {}, there is none so far.", count(open.len(), "package"));
    }
    match updates.iter().filter(|update| update.urgency() == Urgency::Exploited).count() {
        0 => words,
        1 => words + " Attackers are known to use a hole in 1 package: begin with that one.",
        n => words + &format!(" Attackers are known to use holes in {n} packages: begin with those."),
    }
}

fn no_holes(packages: usize) -> String {
    match packages {
        0 => "No lockfile here names the packages that the project is built from.".into(),
        1 => "The only package has no known holes.".into(),
        n => format!("None of the {} packages has a known hole.", number(n)),
    }
}

/// `all` when no hole is left after all updates.
fn closes<'a>(updates: &[&Update], all: &'a str) -> &'a str {
    if updates.iter().all(|update| update.left == 0) { all } else { "would close most of" }
}

fn are_holes(holes: usize) -> String {
    if holes == 1 { "is 1 known hole".into() } else { format!("are {} known holes", number(holes)) }
}

/// A package with the version to go to.
pub fn update(update: &Update) -> String {
    let Package { name, version, .. } = &update.package;
    let name = if name == GO_ITSELF { "Go" } else { name };
    let to = match &update.to {
        _ if update.urgency() == Urgency::Malicious => ", remove it".into(),
        Some(to) => format!(" → {to}"),
        None => ", no update yet".into(),
    };
    clean(&format!("{name} {version}{to}"))
}

/// Where a package is named.
pub fn named_in(package: &Package) -> String {
    let dev = if package.is_dev { ", only for development" } else { "" };
    clean(&format!("{}{dev}", package.files.join(", ")))
}

/// How many holes a package has, and how much the worst one matters.
pub fn holes(update: &Update) -> String {
    let worst = urgency(update.urgency());
    if update.urgency() == Urgency::Malicious {
        return worst;
    }
    format!("{} · {worst}", count(update.holes.len(), "hole"))
}

pub fn urgency(urgency: Urgency) -> String {
    match urgency {
        Urgency::Malicious => "an attack".into(),
        Urgency::Exploited => "in use".into(),
        Urgency::Rated(None) => "not rated".into(),
        Urgency::Rated(Some(0)) => "< 0.1 %".into(),
        Urgency::Rated(Some(likelihood)) if likelihood < 10 => {
            format!("{:.1} %", f32::from(likelihood) / 10.0)
        }
        Urgency::Rated(Some(likelihood)) => format!("{:.0} %", f32::from(likelihood) / 10.0),
    }
}

/// The name that others know a hole by.
pub fn hole_name(hole: &Hole) -> &str {
    hole.cve.as_ref().unwrap_or(&hole.id)
}

/// Where there is more about a hole.
pub fn hole_page(hole: &Hole) -> String {
    format!("https://osv.dev/vulnerability/{}", hole.id)
}

/// Says that nobody works on some packages anymore. `None` when there are none.
pub fn unmaintained(packages: &[Package]) -> Option<String> {
    let names: Vec<String> =
        packages.iter().map(|package| format!("{} {}", package.name, package.version)).collect();
    match &names[..] {
        [] => None,
        [one] => Some(format!("Nobody maintains {one} anymore. New holes in it stay open.")),
        _ => Some(format!("Nobody maintains {} anymore. New holes in them stay open.", list(&names))),
    }
}

/// What is needed for the lists about these, to ask the user for it.
pub fn download(ecosystems: &[Ecosystem]) -> String {
    let names: Vec<&str> = ecosystems.iter().map(|ecosystem| ecosystem.label()).collect();
    // The two lists about all of them have 5 MB together.
    let size: usize = ecosystems.iter().map(|ecosystem| ecosystem.megabytes()).sum::<usize>() + 5;
    format!("about {} packages, {size} MB", list(&names))
}

/// Says how many files for secrets could get into a commit.
pub fn open_files(open: &[Open]) -> String {
    let committed = open.iter().filter(|open| open.why == Why::Committed).count();
    match (open.len(), committed) {
        (1, 1) => "1 file with secrets is in the repository.".into(),
        (1, _) => "1 file with secrets could get into a commit.".into(),
        (n, 0) => format!("{} files with secrets could get into a commit.", number(n)),
        (n, committed) => {
            let are = if committed == 1 { "is" } else { "are" };
            format!("{} of {} files with secrets {are} in the repository.", number(committed), number(n))
        }
    }
}

pub fn why(why: Why) -> &'static str {
    match why {
        Why::Committed => "committed",
        Why::NotIgnored => "not ignored by git",
        Why::NoGit => "no git here yet",
    }
}
