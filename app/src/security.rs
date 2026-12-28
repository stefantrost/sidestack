//! The Security tab: secrets where they don't belong, packages with known holes, all packages, and requests. See
//! decisions 67 and 69 to 72.

mod overview;
mod packages;
mod requests;

use rune::{Color, El, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::security::{self as words, Where};
use sidestack_core::describe::{count, insights::number};
use sidestack_core::security::rights::Right;
use sidestack_core::security::secrets::{HARMLESS, Leak, Open as OpenFile, Place, Secrets, Why};

use crate::insights::{Entry, Open, part};
use crate::state::{App, SecurityPage};
use crate::view::{reading, small};

/// Places of a secret to list. The others are only counted.
const PLACES: usize = 5;

pub fn page(s: &App, k: &Kit) -> El {
    let Some(page) = &s.security else { return col() };
    reading(&page.secrets, "the project", k, |read| {
        let parts = [
            Some(leaks(page, read, k)),
            open_files(&read.open, k),
            Some(packages::updates(s, page, k)),
            overview::overview(page, s.project().map_or("", |facts| &facts.project.name), k),
            requests::requests(page, k),
            rights(&page.rights, k),
            Some(packages::uses(page, k)),
        ];
        col().w_full().gap(36.0).children(parts.into_iter().flatten())
    })
}

fn leaks(page: &SecurityPage, read: &Secrets, k: &Kit) -> El {
    let about = if read.leaks.is_empty() {
        String::new()
    } else {
        format!(
            "{} Then click Revoked. A comment with “{HARMLESS}” on the same line, or the one above, takes a made-up one \
             off the list.",
            words::ADVICE
        )
    };
    let list = read.leaks.iter().map(|leak| self::leak(leak, false, k));
    let list = (!read.leaks.is_empty()).then(|| col().w_full().gap(14.0).pt(6.0).children(list));
    part("Leaked secrets", &words::leaks(read), &about, list.into_iter().chain(revoked(page, read, k)), k)
}

/// The way to those that the user is done with, if there are any, and the list of them once it is open.
fn revoked(page: &SecurityPage, read: &Secrets, k: &Kit) -> Vec<El> {
    if read.revoked.is_empty() {
        return Vec::new();
    }
    let label = if page.shows_revoked { "Hide" } else { "Show" };
    let label = format!("{label} {} revoked", number(read.revoked.len()));
    let toggle = |s: &mut App| {
        if let Some(page) = &mut s.security {
            page.shows_revoked = !page.shows_revoked;
        }
    };
    let button = Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
    let button = row().child(button.on_press(toggle).build(k).key("show-revoked"));
    let list = page.shows_revoked.then(|| {
        col().w_full().gap(14.0).children(read.revoked.iter().map(|leak| self::leak(leak, true, k)))
    });
    [Some(button), list].into_iter().flatten().collect()
}

/// What kind of secret it is, with the button to be done with it, and below that its places.
fn leak(leak: &Leak, is_revoked: bool, k: &Kit) -> El {
    let color = match is_revoked {
        true => k.c.icon_muted,
        false if leak.is_pushed() => k.c.danger.icon,
        false => k.c.warning.icon,
    };
    let dot = text("●").font(k.ty.small).color(color);
    let kind = text(leak.kind).font(k.ty.body).color(k.c.text_base).grow(1.0).min_w(0.0).truncate();
    // One that is only in files is gone once it is taken out there.
    let button = (is_revoked || leak.is_kept()).then(|| revoke(&leak.mark, is_revoked, k));
    let title = row().w_full().min_h(k.text_size(26.0)).items_center().gap(10.0);
    let title = title.child(dot).child(kind).children(button);
    let places = leak.places.iter().take(PLACES).enumerate();
    let places = places.map(|(i, at)| place(at, k).build(format!("place-{}-{i}", leak.mark), k));
    let more = leak.places.len().saturating_sub(PLACES);
    let more = (more > 0).then(|| small(&format!("and {}", count(more, "more place")), k).px(8.0));
    let places = col().w_full().pl(12.0).children(places).children(more);
    col().w_full().gap(2.0).child(title).child(places).key(format!("leak-{}", leak.mark))
}

fn revoke(mark: &str, is_revoked: bool, k: &Kit) -> El {
    let (label, help) = match is_revoked {
        true => ("Not revoked", "Puts it back on the list"),
        false => ("Revoked", "Takes it off the list: it doesn't work anymore, or never did"),
    };
    let owned = mark.to_owned();
    let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let button = button.on_press(move |s: &mut App| s.revoke(&owned, !is_revoked)).build(k);
    button.help(help).key(format!("revoke-{mark}"))
}

fn place(at: &Place, k: &Kit) -> Entry {
    let Where { name, place, since } = words::place(at);
    let open = match at {
        Place::File { path, line } => Open::Function(path.clone(), *line),
        Place::Commit { commit, .. } => Open::Commit(commit.clone()),
        Place::Session { source, .. } => Open::Session(source.clone()),
    };
    entry([name, place, since], open, k.c.icon_muted)
}

fn entry([name, place, value]: [String; 3], open: Open, color: Color) -> Entry {
    let about = [&name, &place, &value].map(String::as_str);
    let about: Vec<&str> = about.into_iter().filter(|words| !words.is_empty()).collect();
    let about = about.join("\n");
    Entry { name, place, code: None, value, share: 0.0, color, about, chart: None, open }
}

/// What workflows and agents may do without asking, if that is a lot.
fn rights(all: &[Right], k: &Kit) -> Option<El> {
    let conclusion = words::rights(all)?;
    let row = |(i, right): (usize, &Right)| {
        let words = [right.path.clone(), words::right(right), String::new()];
        let open = Open::Function(right.path.clone(), right.line);
        entry(words, open, k.c.icon_muted).build(format!("right-{i}"), k)
    };
    let list = col().w_full().gap(2.0).children(all.iter().enumerate().map(row));
    Some(part("What runs without asking", &conclusion, &words::about_rights(all), [list], k))
}

/// Files made for secrets that could get into a commit, if there are any.
fn open_files(open: &[OpenFile], k: &Kit) -> Option<El> {
    let files = open.iter().enumerate().map(|(i, file)| {
        let color = if file.why == Why::Committed { k.c.danger.icon } else { k.c.icon_muted };
        let words = [file.path.clone(), words::why(file.why).into(), count(file.values, "secret value")];
        entry(words, Open::File(file.path.clone()), color).build(format!("open-file-{i}"), k)
    });
    let about = "Name them in .gitignore. What is committed already stays in the history, so those values need new ones.";
    let list = col().w_full().gap(2.0).children(files);
    (!open.is_empty()).then(|| part("Files for secrets", &words::open_files(open), about, [list], k))
}
