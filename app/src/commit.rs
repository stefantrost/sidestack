//! A commit with what it changed. It takes the place of the whole page, because code needs the room.

use std::path::Path;

use anyhow::Result;
use jiff::tz::TimeZone;
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::diff::{DiffMode, DiffView, FileDiff, PreparedDiff, parse_folded};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, Spinner, glyphs};
use sidestack_core::describe::{count, when};
use sidestack_core::docs;
use sidestack_core::git::{self, Commit};
use sidestack_core::text::clip;

use crate::state::App;
use crate::view::{paragraph, small};

/// Unchanged lines shown around each change. The others are folded.
const AROUND: u32 = 3;
/// Characters of the message below the subject before it is cut.
const MESSAGE: usize = 600;

pub struct Opened {
    pub commit: Commit,
    /// Key of what was clicked.
    pub from: String,
    /// `None` until it was read, or why it can't be. What it changed is in [`App::diff`].
    pub about: Option<Result<About, String>>,
}

pub struct About {
    author: String,
    /// The message without its first line.
    body: String,
    /// For each file, its path to open it. `None` when it isn't there anymore, or isn't text.
    paths: Vec<Option<String>>,
}

pub struct Shown {
    pub about: About,
    pub diff: PreparedDiff,
}

/// Reads a commit of the repository in `dir`.
pub fn read(dir: &Path, hash: &str) -> Result<Box<Shown>> {
    let shown = git::show(dir, hash)?;
    let body = shown.message.split_once('\n').map_or("", |(_, body)| body).trim().to_owned();
    // Long lines wrap: next to the terminal there is little room.
    let files = parse_folded(&shown.patch, AROUND);
    let path = |file: &FileDiff| docs::file(dir, file.path()).filter(|_| !file.binary);
    let about = About { author: shown.author, body, paths: files.iter().map(path).collect() };
    let diff = PreparedDiff::with_options(files, DiffMode::Unified, true, None);
    Ok(Box::new(Shown { about, diff }))
}

/// Opens a file as it is now.
fn open_button(s: &App, file: usize, k: &Kit) -> Option<El> {
    let about = s.commit.as_ref()?.about.as_ref()?.as_ref().ok()?;
    let path = about.paths.get(file)?.clone()?;
    let button = Button::new("Open in nvim").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    Some(button.on_press(move |s: &mut App| s.edit_file(&path)).build(k).key(format!("open-{file}")))
}

/// Another one for each commit, so that its changes start at the top.
pub fn diff_key(hash: &str) -> String {
    format!("diff-{hash}")
}

/// Height that the changes keep in a small window. What is above them scrolls then.
const LEAST: f32 = 160.0;

/// `top` stays in place while the changes are scrolled.
pub fn page(s: &App, top: El, opened: &Opened, k: &Kit) -> El {
    let commit = &opened.commit;
    let from = opened.from.clone();
    let session = s.detailed().map(|session| session.base_title().unwrap_or("untitled"));
    let back = Link::new(session.unwrap_or("History"))
        .variant(LinkVariant::Muted)
        .leading_icon(&glyphs::CHEVRON_LEFT)
        .truncate()
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.close_commit();
            tx.scroll_into_view(from.clone());
        })
        .build(k)
        .key("back-from-commit");
    let subject = text(commit.subject.clone()).font(k.ty.body_medium).color(k.c.text_base);
    let subject = subject.wrap().selectable(true).role("heading");

    let read = opened.about.as_ref().and_then(|about| about.as_ref().ok());
    let mut about: Vec<String> = Vec::new();
    about.extend(read.map(|read| read.author.clone()));
    about.push(when(commit.authored, &s.now.to_zoned_datetime(TimeZone::system())));
    about.push(commit.hash.clone());
    about.extend(commit.branch.as_ref().map(|branch| format!("not merged, on {branch}")));
    let files = s.diff.files();
    if !files.is_empty() {
        let (added, removed) =
            files.iter().fold((0, 0), |(a, r), file| (a + file.additions(), r + file.deletions()));
        about.push(format!("{}, +{added} −{removed}", count(files.len(), "file")));
    }
    let title = col().w_full().gap(4.0).child(subject).child(small(&about.join(" · "), k).selectable(true));
    let body = read.filter(|read| !read.body.is_empty());
    let body = body.map(|read| paragraph(&clip(&read.body, MESSAGE), k.c.text_muted, k).key("message"));
    let top = top.child(row().w_full().child(back)).child(title).children(body).pb(16.0);

    let content = match &opened.about {
        None => {
            let note = paragraph("Reading the commit…", k.c.text_muted, k);
            row().items_center().gap(10.0).px(24.0).child(Spinner::new().build(k)).child(note)
        }
        Some(Err(why)) => {
            col().px(24.0).child(paragraph(&format!("Can't show this commit: {why}"), k.c.danger.fg, k))
        }
        Some(Ok(_)) if files.is_empty() => {
            col().px(24.0).child(paragraph("This commit changes no files.", k.c.text_muted, k))
        }
        Some(Ok(_)) => {
            let kit = k.clone();
            DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff)
                .key(diff_key(&commit.hash))
                .header_actions(move |s, file| row().children(open_button(s, file, &kit)))
                .focusable(true)
                .scroll_bar(true)
                .build(s, k)
        }
    };
    let about =
        col().key("about-commit").w_full().shrink().scroll(ScrollSpec { stick_bottom: false }).child(top);
    let content = col().key("changes").w_full().grow(1.0).min_h(LEAST).child(content);
    col().key("commit-page").w_full().h_full().child(about).child(content)
}
