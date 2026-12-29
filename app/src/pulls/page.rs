//! A pull request: what it changes, with the threads below their lines, and all else that was said about it. It takes the
//! place of the whole page, as a commit does.

use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::diff::{Annotation, DiffView};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, SegmentedControl, glyphs};
use sidestack_core::describe::pulls as words;
use sidestack_core::describe::{count, insights::number};
use sidestack_core::github::pulls::{Comment, Pull, Thread};
use sidestack_core::text::opening;

use crate::state::{App, OpenedPull, pull_key};
use crate::view::{WIDTH, document, paragraph, reading, section, small, viewport};

/// Height that the changes keep in a small window. What is above them scrolls then.
const LEAST: f32 = 160.0;

/// `top` stays in place while the rest is scrolled.
pub fn view(s: &App, top: El, opened: &OpenedPull, k: &Kit) -> El {
    let title = text(opened.about.title.clone()).font(k.ty.body_medium).color(k.c.text_base);
    let title = title.wrap().selectable(true).role("heading");
    let standing = Some(words::standing(&opened.about)).filter(|words| !words.is_empty());
    let about = [Some(words::about(&opened.about, s.now)), standing].into_iter().flatten();
    let title = col().w_full().gap(4.0).child(title).children(about.map(|line| small(&line, k)));
    let pull = opened.read.as_ref().and_then(|read| read.as_ref().ok());
    let body = pull.filter(|pull| !opened.shows_talk && !pull.body.is_empty());
    // All of it is with the comments.
    let body = body.map(|pull| document(opening(&pull.body), "", k).key("message"));
    let top = top.child(row().w_full().child(back(opened, k))).child(title).children(body);
    let top = top.child(switch(s, opened, pull, k)).pb(16.0);
    let about =
        col().key("about-pull").w_full().shrink().scroll(ScrollSpec { stick_bottom: false }).child(top);
    let content = reading(&opened.read, "the pull request", k, |pull| match opened.shows_talk {
        true => talk(s, opened, pull, k),
        false => changes(s, opened, pull, k),
    });
    // Notes keep away from the edge, like the text above them.
    let content = if pull.is_some() { content.h_full() } else { content.px(24.0) };
    let content = col().key("pull").w_full().grow(1.0).min_h(LEAST).child(content);
    col().key("pull-page").w_full().h_full().child(about).child(content)
}

/// Leads to the list of all.
fn back(opened: &OpenedPull, k: &Kit) -> El {
    let from = opened.from.clone();
    Link::new("PRs")
        .variant(LinkVariant::Muted)
        .leading_icon(&glyphs::CHEVRON_LEFT)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.close_commit();
            tx.scroll_into_view(from.clone());
        })
        .build(k)
        .key("back-from-pull")
}

/// Between the changes and what was said, and the way to its page.
fn switch(s: &App, opened: &OpenedPull, pull: Option<&Pull>, k: &Kit) -> El {
    let said = pull.map_or(0, |pull| pull.comments.len() + loose(s, pull).count());
    let said = if said > 0 { format!("Conversation ({})", number(said)) } else { "Conversation".into() };
    let bar = SegmentedControl::new(&["Changes", &said], Some(usize::from(opened.shows_talk)));
    let bar = bar.label("Pull request").key("pull-parts").width(Some(280.0));
    let bar = bar.segment_key(0, "show-changes").segment_key(1, "show-talk");
    let bar = bar.on_pick(|s: &mut App, i, _: &mut Tx| s.show_talk(i == 1)).build(k);
    let page = opened.about.url.clone();
    let open = Button::new("Open on GitHub").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let open = open.on_press(move |s: &mut App| s.browse_to(page.clone())).build(k).key("open-pull");
    row().w_full().items_center().justify_between().gap(12.0).child(bar).child(open)
}

/// The files with their changes and the threads below their lines, or a note when there are none to show.
fn changes(s: &App, opened: &OpenedPull, pull: &Pull, k: &Kit) -> El {
    let note = match &pull.patch {
        None => "GitHub doesn't send changes that are this large. Its page has them.",
        Some(_) if s.diff.files().is_empty() => "This pull request changes no files.",
        Some(_) => {
            let kit = k.clone();
            return DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff)
                .key(pull_key(opened.about.number))
                .annotation(move |s: &App, at: &Annotation| below_line(s, &at.id, &kit))
                .focusable(true)
                .scroll_bar(true)
                .build(s, k);
        }
    };
    col().px(24.0).child(paragraph(note, k.c.text_muted, k))
}

/// The thread with this id, as it stands in the code.
fn below_line(s: &App, id: &str, k: &Kit) -> El {
    let opened = s.shown_pull();
    let pull = opened.and_then(|opened| opened.read.as_ref()?.as_ref().ok());
    let thread = pull.and_then(|pull| pull.threads.iter().find(|thread| thread.id == id));
    let (Some(opened), Some(thread)) = (opened, thread) else { return col() };
    col().w_full().max_w(WIDTH).px(12.0).py(8.0).child(self::thread(s, opened, thread, k))
}

/// Its comments. When it is resolved, only that, until a click.
fn thread(s: &App, opened: &OpenedPull, thread: &Thread, k: &Kit) -> El {
    let toggle = thread.is_resolved.then(|| {
        let id = thread.id.clone();
        let toggle = Link::new(words::resolved(thread)).variant(LinkVariant::Muted).font(k.ty.small);
        let toggle = toggle.on_press(move |s: &mut App| s.toggle_thread(&id)).build(k);
        row().child(toggle.key(format!("resolved-{}", thread.id)))
    });
    let is_whole = !thread.is_resolved || opened.whole.contains(&thread.id);
    let comments = thread.comments().iter().filter(|_| is_whole).enumerate();
    let comments = comments.map(|(i, one)| comment(s, one, k).key(format!("said-{}-{i}", thread.id)));
    card(k).key(format!("thread-{}", thread.id)).children(toggle).children(comments)
}

fn card(k: &Kit) -> El {
    col().w_full().padding(12.0).gap(12.0).radius(8.0).fill(k.c.layer_01).border(1.0, k.c.border_weak)
}

fn comment(s: &App, comment: &Comment, k: &Kit) -> El {
    let about = small(&words::comment(comment, s.now), k);
    let body = (!comment.body.is_empty()).then(|| document(&comment.body, "", k));
    col().w_full().gap(4.0).child(about).children(body)
}

/// Threads that aren't below a line of the changes: about a whole file, or about code that is gone.
fn loose<'a>(s: &'a App, pull: &'a Pull) -> impl Iterator<Item = &'a Thread> {
    let is_placed = |thread: &&Thread| s.diff.annotations().iter().any(|at| at.id == thread.id);
    pull.threads.iter().filter(move |thread| !is_placed(thread))
}

/// What the author wrote, and all that was said elsewhere than at a line.
fn talk(s: &App, opened: &OpenedPull, pull: &Pull, k: &Kit) -> El {
    let body = (!pull.body.is_empty()).then(|| document(&pull.body, "", k).key("description"));
    let comments = pull.comments.iter().enumerate();
    let comments = comments.map(|(i, one)| card(k).key(format!("comment-{i}")).child(comment(s, one, k)));
    let threads: Vec<El> = loose(s, pull)
        .map(|one| {
            let place = small(&words::place(one), k);
            col().w_full().gap(4.0).child(place).child(thread(s, opened, one, k))
        })
        .collect();
    let threads = (!threads.is_empty()).then(|| {
        let title = "About files, or code that has changed since";
        section(title, vec![col().w_full().gap(14.0).children(threads)], k)
    });
    let is_silent = pull.body.is_empty() && pull.comments.is_empty() && threads.is_none();
    let nothing = is_silent.then(|| paragraph("Nothing was written here yet.", k.c.text_muted, k));
    let more = (pull.left_out > 0)
        .then(|| small(&format!("GitHub has {}.", count(pull.left_out, "more comment")), k));
    let content = col().w_full().max_w(WIDTH).px(24.0).pb(24.0).gap(18.0).children(body).children(comments);
    let content = content.children(threads).children(nothing).children(more);
    k.scroll_bar(viewport(format!("talk-{}", opened.about.number)).child(content))
}
