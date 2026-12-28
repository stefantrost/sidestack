//! What the Security tab shows of packages: updates that close known holes, and which projects have a package.

use rune::{Color, El, Tx, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner, TextInput};
use sidestack_core::describe::insights::{date, day, number};
use sidestack_core::describe::{count, security as words};
use sidestack_core::security::packages::Use;
use sidestack_core::security::updates::{Hole, Update, Updates, Urgency};

use super::entry;
use crate::insights::{Entry, FIRST, Open, part};
use crate::state::{App, SecurityPage};
use crate::view::{button, paragraph, small};

const TITLE: &str = "Updates that close known holes";

pub fn updates(s: &App, page: &SecurityPage, k: &Kit) -> El {
    let read = match &page.updates {
        Some(Ok(read)) => read,
        Some(Err(why)) => {
            let why = paragraph(&format!("Can't read the lockfiles: {why}"), k.c.danger.fg, k);
            return part(TITLE, "", "", [why], k);
        }
        None => return part(TITLE, "", "", [busy("Reading the lockfiles…", k)], k),
    };
    let lists = lists(s, page, read, k);
    let Some(time) = read.time.filter(|_| read.packages > 0) else {
        let conclusion = if read.packages == 0 { words::updates(read) } else { String::new() };
        return part(TITLE, &conclusion, "", lists, k);
    };
    let about = match read.all.is_empty() {
        true => format!("As of {}.", date(day(time))),
        false => format!(
            "The percentage is how likely attackers use the worst hole in the next 30 days, and “in use” means that they \
             are known to. A click shows the holes. As of {}.",
            date(day(time))
        ),
    };
    let unmaintained =
        words::unmaintained(&read.unmaintained).map(|note| small(&note, k).key("unmaintained"));
    let content = lists.into_iter().chain(list(page, read, k)).chain(unmaintained);
    part(TITLE, &words::updates(read), &about, content, k)
}

fn busy(what: &str, k: &Kit) -> El {
    let note = paragraph(what, k.c.text_muted, k);
    row().items_center().gap(10.0).child(Spinner::new().build(k)).child(note)
}

/// What there is to say about the lists of known holes: that they are being downloaded, why they can't be, or that the
/// user has to allow it.
fn lists(s: &App, page: &SecurityPage, read: &Updates, k: &Kit) -> Vec<El> {
    if read.ecosystems.is_empty() {
        return Vec::new();
    }
    let which = words::download(&read.ecosystems);
    if s.is_downloading {
        let what = if read.time.is_some() {
            "Looking for new ones…".into()
        } else {
            format!("Downloading lists {which}…")
        };
        return vec![busy(&what, k).key("downloading")];
    }
    let allow = |label: &str| {
        row().child(button(label, ButtonVariant::Outline, App::allow_lists, k).key("allow-lists"))
    };
    if let Some(why) = &page.problem {
        let why = paragraph(&format!("Can't download the latest lists: {why}"), k.c.danger.fg, k);
        return vec![why.key("lists-problem"), allow("Try again")];
    }
    if read.time.is_some() || s.config().is_some_and(|config| config.known_holes) {
        return Vec::new();
    }
    let why = format!(
        "Public lists tell which versions of a package have known holes, and which of them attackers use. Sidestack would \
         download those {which}, and once a day what is new. That tells which languages your projects are in, and nothing \
         about your packages."
    );
    vec![paragraph(&why, k.c.text_muted, k), allow("Download the lists")]
}

/// The updates, each with its holes once it is open. At first only some of them, and of a project of others only those
/// that can't wait.
fn list(page: &SecurityPage, read: &Updates, k: &Kit) -> Vec<El> {
    let first = if read.is_foreign { read.urgent() } else { FIRST.max(read.urgent()) };
    let shown = if page.shows_all_updates { read.all.len() } else { first.min(read.all.len()) };
    let more = read.all.len() - first.min(read.all.len());
    let rows = read.all[..shown].iter().flat_map(|update| {
        let key = format!("update-{}-{}", update.package.name, update.package.version);
        let holes = page.open.contains(&key).then(|| holes(update, &key, k));
        [Some(self::update(update, &key, k).build(key, k)), holes].into_iter().flatten()
    });
    let list = col().w_full().gap(2.0).children(rows);
    let foreign = "None of the commits here is yours, so other updates are up to others.";
    let foreign = (read.is_foreign && more > 0).then(|| small(foreign, k).key("foreign"));
    let button = (more > 0).then(|| {
        let label =
            if page.shows_all_updates { "Show less".into() } else { format!("Show {} more", number(more)) };
        let toggle = |s: &mut App| {
            if let Some(page) = &mut s.security {
                page.shows_all_updates = !page.shows_all_updates;
            }
        };
        let button = Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
        row().child(button.on_press(toggle).build(k).key("more-updates"))
    });
    [Some(list), foreign, button].into_iter().flatten().collect()
}

fn update(update: &Update, key: &str, k: &Kit) -> Entry {
    let words = [words::update(update), words::named_in(&update.package), words::holes(update)];
    let (share, color) = weight(update.urgency(), k);
    let entry = entry(words, Open::List(key.into()), color);
    let left = match (&update.to, update.left) {
        (Some(_), left) if left > 0 => format!("\nThat version has {}.", count(left, "known hole")),
        _ => String::new(),
    };
    Entry { share, about: entry.about.clone() + &left, ..entry }
}

/// How long the bar behind something is, and its color.
pub fn weight(urgency: Urgency, k: &Kit) -> (f32, Color) {
    match urgency {
        Urgency::Malicious | Urgency::Exploited => (1.0, k.c.danger.icon),
        Urgency::Rated(likelihood) => {
            let share = f32::from(likelihood.unwrap_or(0)) / 1000.0;
            (share, if share >= 0.1 { k.c.warning.icon } else { k.c.icon_muted })
        }
    }
}

fn holes(update: &Update, key: &str, k: &Kit) -> El {
    let row = |(i, hole): (usize, &Hole)| {
        let (share, color) = weight(hole.urgency, k);
        let words = [words::hole_name(hole).to_owned(), hole.summary.clone(), words::urgency(hole.urgency)];
        let entry = entry(words, Open::Page(words::hole_page(hole)), color);
        // The beginning of a summary says more than its end.
        let entry = Entry { share, code: Some(hole.summary.clone()), ..entry };
        entry.build(format!("{key}-hole-{i}"), k)
    };
    col()
        .w_full()
        .pl(20.0)
        .pb(8.0)
        .gap(2.0)
        .children(update.holes.iter().enumerate().map(row))
        .key(format!("{key}-holes"))
}

/// A field for the name of a package, and the projects that are built from it.
pub fn uses(page: &SecurityPage, k: &Kit) -> El {
    let field = TextInput::new(&page.search)
        .label("Package")
        .placeholder("The name of a package, then ↩")
        .width(None)
        .leading_icon(k.glyph.search)
        .on_edit(|s: &mut App| &mut s.security.get_or_insert_default().search)
        .on_submit(|s: &mut App, _: &mut Tx| s.look_for_package())
        .on_focus_change(|s: &mut App, focused: bool, _: &mut Tx| {
            s.security.get_or_insert_default().is_typing = focused;
        })
        .build(k)
        .key("package-search");
    let found = page.uses.as_ref().map(|(package, found)| match found {
        Ok(found) if found.is_empty() => {
            small(&format!("None of your projects names {package} in a lockfile."), k).key("no-uses")
        }
        Ok(found) => {
            col().w_full().gap(2.0).children(found.iter().enumerate().map(|(i, one)| used(i, one, k)))
        }
        Err(why) => paragraph(&format!("Can't look for it: {why}"), k.c.danger.fg, k),
    });
    let about = "Which of your projects are built from a package, also by way of another one. Useful when one turns out to \
                 be an attack.";
    part("Find a package", about, "", [Some(field), found].into_iter().flatten(), k)
}

fn used(at: usize, (project, package): &Use, k: &Kit) -> El {
    let what = format!("{} {}", package.name, package.version);
    let words = [project.name.clone(), words::named_in(package), what];
    entry(words, Open::Project(project.key()), k.c.icon_muted).build(format!("uses-{at}"), k)
}
