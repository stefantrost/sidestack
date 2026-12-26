//! A commit with what it changed. It takes the place of the whole page, because code needs the room.

use jiff::tz::TimeZone;
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::diff::DiffView;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, Spinner, glyphs};
use sidestack_core::describe::{count, when};
use sidestack_core::text::clip;

use crate::state::{App, Opened, diff_key};
use crate::view::{paragraph, small};

/// Characters of the message below the subject before it is cut.
const MESSAGE: usize = 600;

/// Opens a file as it is now.
fn open_button(s: &App, file: usize, k: &Kit) -> Option<El> {
    let about = s.commit.as_ref()?.about.as_ref()?.as_ref().ok()?;
    let path = about.paths.get(file)?.clone()?;
    let button = Button::new("Open in nvim").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    Some(button.on_press(move |s: &mut App| s.edit_file(&path)).build(k).key(format!("open-{file}")))
}

/// Height that the changes keep in a small window. What is above them scrolls then.
const LEAST: f32 = 160.0;

/// `top` stays in place while the changes are scrolled.
pub fn page(s: &App, top: El, opened: &Opened, k: &Kit) -> El {
    let subject = text(opened.commit.subject.clone()).font(k.ty.body_medium).color(k.c.text_base);
    let subject = subject.wrap().selectable(true).role("heading");
    let origin = small(&origin(s, opened), k).selectable(true);
    let title = col().w_full().gap(4.0).child(subject).child(origin);
    let body = match &opened.about {
        Some(Ok(about)) if !about.body.is_empty() => {
            Some(paragraph(&clip(&about.body, MESSAGE), k.c.text_muted, k).key("message"))
        }
        _ => None,
    };
    let top = top.child(row().w_full().child(back(s, opened, k))).child(title).children(body).pb(16.0);
    let about =
        col().key("about-commit").w_full().shrink().scroll(ScrollSpec { stick_bottom: false }).child(top);
    let content = col().key("changes").w_full().grow(1.0).min_h(LEAST).child(changes(s, opened, k));
    col().key("commit-page").w_full().h_full().child(about).child(content)
}

/// Leads to where the commit was clicked: a session, or the list of all.
fn back(s: &App, opened: &Opened, k: &Kit) -> El {
    let from = opened.from.clone();
    let session = s.detailed().map(|session| session.base_title().unwrap_or("untitled"));
    Link::new(session.unwrap_or("History"))
        .variant(LinkVariant::Muted)
        .leading_icon(&glyphs::CHEVRON_LEFT)
        .truncate()
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.close_commit();
            tx.scroll_into_view(from.clone());
        })
        .build(k)
        .key("back-from-commit")
}

/// Who made the commit, when and where, and how much it changed.
fn origin(s: &App, opened: &Opened) -> String {
    let commit = &opened.commit;
    let mut about: Vec<String> = Vec::new();
    if let Some(Ok(read)) = &opened.about {
        about.push(read.author.clone());
    }
    about.push(when(commit.authored, &s.now.to_zoned_datetime(TimeZone::system())));
    about.push(commit.hash.clone());
    about.extend(commit.branch.as_ref().map(|branch| format!("not merged, on {branch}")));
    let files = s.diff.files();
    if !files.is_empty() {
        let (added, removed) =
            files.iter().fold((0, 0), |(a, r), file| (a + file.additions(), r + file.deletions()));
        about.push(format!("{}, +{added} −{removed}", count(files.len(), "file")));
    }
    about.join(" · ")
}

/// The files with their changes, or a note when there are none to show.
fn changes(s: &App, opened: &Opened, k: &Kit) -> El {
    match &opened.about {
        None => {
            let note = paragraph("Reading the commit…", k.c.text_muted, k);
            row().items_center().gap(10.0).px(24.0).child(Spinner::new().build(k)).child(note)
        }
        Some(Err(why)) => {
            col().px(24.0).child(paragraph(&format!("Can't show this commit: {why}"), k.c.danger.fg, k))
        }
        Some(Ok(_)) if s.diff.files().is_empty() => {
            col().px(24.0).child(paragraph("This commit changes no files.", k.c.text_muted, k))
        }
        Some(Ok(_)) => {
            let kit = k.clone();
            DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff)
                .key(diff_key(&opened.commit.hash))
                .header_actions(move |s, file| row().children(open_button(s, file, &kit)))
                .focusable(true)
                .scroll_bar(true)
                .build(s, k)
        }
    }
}
