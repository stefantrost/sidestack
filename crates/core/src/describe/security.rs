//! What the parts of the Security tab come to, in a sentence, and their places in words.

use super::insights::{date, day, files, number};
use super::{count, list};
use crate::security::secrets::{Leak, Open, Place, Searched, Secrets, Why};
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
