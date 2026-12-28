//! The requests of a project, by what runs before their functions. See decision 70.

use rune::{El, col};
use rune_kit::Kit;
use sidestack_core::describe::{flows, security as words};
use sidestack_core::security::requests::{Before, Group, Request, Requests};

use super::entry;
use crate::insights::{Entry, Open, part};
use crate::state::SecurityPage;

/// So many requests without anything before them are listed without a click.
const FEW: usize = 10;

/// `None` until they were read, and when the project takes none.
pub fn requests(page: &SecurityPage, k: &Kit) -> Option<El> {
    let title = "Requests by what runs before them";
    let read = match page.requests.as_ref()? {
        Ok(read) => read,
        Err(e) => return Some(part(title, &format!("Can't read the code: {e}"), "", [], k)),
    };
    let about =
        [Some(format!("A click shows the requests. {}", words::REQUESTS)), words::shared(&read.shared)];
    let about = about.into_iter().flatten().collect::<Vec<_>>().join(" ");
    let common = functions(&read.common, "before all", "before", k);
    let groups = read.groups.iter().enumerate().flat_map(|(i, group)| {
        let key = format!("requests-{i}");
        let is_first_open = group.before.is_empty() && read.common.is_empty() && group.requests.len() <= FEW;
        let list = (page.open.contains(&key) != is_first_open).then(|| requests_of(group, &key, k));
        [Some(self::group(group, read, &key, k).build(key, k)), list].into_iter().flatten()
    });
    let common = (!common.is_empty()).then(|| col().w_full().pb(8.0).gap(2.0).children(common));
    let list = col().w_full().gap(2.0).children(common.into_iter().chain(groups));
    (!read.groups.is_empty()).then(|| part(title, &words::requests(read), &about, [list], k))
}

/// The functions that run before something, to look at what they do. Of those in libraries, there is only the name.
fn functions(all: &[Before], value: &str, key: &str, k: &Kit) -> Vec<El> {
    let row = |(i, before): (usize, &Before)| {
        let (path, line) = before.place.clone()?;
        let about = if before.about.is_empty() { path.clone() } else { before.about.clone() };
        let entry =
            entry([before.name.clone(), about, value.into()], Open::Function(path, line), k.c.icon_muted);
        // The beginning of a sentence says more than its end.
        let code = (!before.about.is_empty()).then(|| before.about.clone());
        Some(Entry { code, ..entry }.build(format!("{key}-{i}"), k))
    };
    all.iter().enumerate().filter_map(row).collect()
}

fn group(group: &Group, read: &Requests, key: &str, k: &Kit) -> Entry {
    let words = [words::before(group, read), String::new(), words::group(group)];
    entry(words, Open::List(key.into()), k.c.icon_muted)
}

fn requests_of(group: &Group, key: &str, k: &Kit) -> El {
    let row = |(i, request): (usize, &Request)| {
        let (path, line) = request.place.clone();
        let words = [request.name.clone(), path.clone(), flows::changes(&request.outcome)];
        entry(words, Open::Function(path, line), k.c.icon_muted).build(format!("{key}-{i}"), k)
    };
    let rows = group.requests.iter().enumerate().map(row);
    let rows = functions(&group.before, "before these", &format!("{key}-before"), k).into_iter().chain(rows);
    col().w_full().pl(20.0).pb(8.0).gap(2.0).children(rows).key(format!("{key}-list"))
}
