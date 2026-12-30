//! The changes of a commit or pull request. When there is room, a list of their files is beside them.

use rune::{Cursor, El, GrowthSpec, KeyEvent, ScrollSpec, Tx, WheelEvent, col, el, row, text};
use rune_kit::diff::{DiffView, FileDiff, FileStatus};
use rune_kit::{Badge, BadgeVariant, Kit};
use sidestack_core::describe::count as counted;
use sidestack_core::describe::insights::split;

use crate::state::App;

/// Key of all their lines, as Rune names it.
pub const ROWS: &str = "rows";
/// Key of what tells how much room there is.
const ROOM: &str = "changes-room";
/// Key of the list of files.
const FILES: &str = "files";
/// How wide the list is.
const LIST: f32 = 250.0;
/// Below that, the changes need all of the room.
const ENOUGH: f32 = 700.0;
/// Height of a line in the list.
const LINE: f32 = 26.0;

/// `key` is that of the changes, and `adjust` adds what only this page has.
pub fn view(s: &App, key: String, adjust: impl FnOnce(DiffView<App>) -> DiffView<App>, k: &Kit) -> El {
    let diff = DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff);
    let diff = diff.key(&key).focusable(true).scroll_bar(true);
    let diff = adjust(diff.on_visible_file(|s: &mut App, _| s.follow_changes(file_key))).build(s, k);
    let list = has_list(s).then(|| list(s, key, k));
    let line = list.is_some().then(|| el().w(1.0).h_full().fill(k.c.border_muted));
    let diff = col().grow(1.0).min_w(0.0).h_full().child(diff);
    let diff = diff.on_key_preview(|s: &mut App, key: &KeyEvent, tx: &mut Tx| {
        s.make_room(key, tx);
        false
    });
    row().key(ROOM).w_full().h_full().children(list).children(line).child(diff)
}

/// Not beside the terminal, which needs the room. How wide the page is, is only known once it was laid out.
fn has_list(s: &App) -> bool {
    let is_wide = rune::memo::layout_size(ROOM).is_some_and(|[width, _]| width >= ENOUGH);
    is_wide && !s.split_is_open() && s.diff.files().len() > 1
}

fn file_key(at: usize) -> String {
    format!("file-{at}")
}

/// In the order of the changes. Only the lines in view are built, as there can be thousands.
fn list(s: &App, changes: String, k: &Kit) -> El {
    let kit = k.clone();
    let rows = col().key("file-rows").w_full().growth(GrowthSpec::default()).virtual_rows(
        s.diff.files().len(),
        k.text_size(LINE),
        |_: &App, at| file_key(at).into(),
        move |s: &App, at| match s.diff.files().get(at) {
            Some(file) => line(s, file, at, &changes, &kit),
            None => row(),
        },
    );
    let list = col().key(FILES).w_full().h_full().px(8.0).pb(8.0);
    let list = list.scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let list = list.on_wheel(|s: &mut App, wheel: WheelEvent, tx: &mut Tx| {
        s.scroll_pull(wheel, FILES, tx);
        false
    });
    col().w(LIST).shrink_by(0.0).h_full().child(k.scroll_bar(list))
}

/// `changes` is the key of what a click scrolls.
fn line(s: &App, file: &FileDiff, at: usize, changes: &str, k: &Kit) -> El {
    let threads = s.open_threads_in(file.path());
    let badge = (threads > 0).then(|| {
        let label = counted(threads, "open thread");
        let badge = Badge::new(threads.to_string()).variant(BadgeVariant::Accent).a11y_label(label);
        badge.build(k).shrink_by(0.0)
    });
    let (folder, name) = split(file.path());
    let name = text(name.to_owned()).font(k.ty.small).color(k.c.text_base).truncate();
    // The end of a path says more than its beginning.
    let folder = text(folder.to_owned()).font(k.ty.small).color(k.c.text_faint).truncate_head();
    let words = row().grow(1.0).min_w(0.0).items_center().gap(6.0);
    let words = words.child(name.max_w_full().shrink_by(0.0)).child(folder.min_w(0.0).shrink());
    let (added, removed) = (file.additions(), file.deletions());
    let count = |sign: &str, count: usize, color| {
        (count > 0).then(|| text(format!("{sign}{count}")).font(k.ty.small).color(color).shrink_by(0.0))
    };
    let changes = changes.to_owned();
    let line = row().w_full().h(k.text_size(LINE)).px(8.0).items_center().gap(6.0).radius(k.radius.sm);
    let is_marked = s.marked_file() == at;
    let line = if is_marked { line.fill(k.c.pressed) } else { line.hover_fill(k.c.hover) };
    line.cursor(Cursor::Pointer)
        .role("link")
        .label(file.path().to_owned())
        .help(about(file, added, removed))
        .on_press(move |s: &mut App, tx: &mut Tx| s.choose_file(at, &changes, tx))
        .child(words)
        .children(badge)
        .children(count("+", added, k.c.success.fg))
        .children(count("−", removed, k.c.danger.fg))
}

fn about(file: &FileDiff, added: usize, removed: usize) -> String {
    let what = match (file.status, &file.old_path) {
        (FileStatus::Added, _) => "New".to_owned(),
        (FileStatus::Deleted, _) => "Deleted".to_owned(),
        (FileStatus::Renamed, Some(old)) => format!("Was {old}"),
        (FileStatus::Copied, Some(old)) => format!("Copy of {old}"),
        _ => "Changed".to_owned(),
    };
    format!("{}\n{what}, +{added} −{removed}", file.path())
}
