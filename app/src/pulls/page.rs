//! A pull request: what it changes, with the threads below their lines, all else that was said about it, and what it does to
//! the insights. It takes the place of the whole page, as a commit does.

use rune::{El, ScrollSpec, Tx, WheelEvent, col, row, text};
use rune_kit::diff::{Annotation, LineRange};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, SegmentedControl, glyphs};
use sidestack_core::describe::pulls as words;
use sidestack_core::describe::{count, insights::number};
use sidestack_core::github::pulls::{Comment, Pull, Thread};
use sidestack_core::github::writing::Place;
use sidestack_core::text::opening;

use super::{effect, merging, reviewing, writing};
use crate::changes;
use crate::state::{App, Draft, OpenedPull, PULL_PAGE, PullPart, pull_key};
use crate::view::{WIDTH, document, paragraph, problem, reading, section, small, viewport};

/// What the pull request is about is scrolled out of sight before the rest moves. The bar with the switch stays.
pub fn view(s: &App, opened: &OpenedPull, k: &Kit) -> El {
    let pull = opened.read.as_ref().and_then(|read| read.as_ref().ok());
    let content = reading(&opened.read, "the pull request", k, |pull| match opened.part {
        PullPart::Changes => code(s, opened, pull, k),
        PullPart::Talk => talk(s, opened, pull, k),
        PullPart::Insights => insights(s, opened, k),
    });
    // Notes keep away from the edge, like the text above them.
    let content = if pull.is_some() { content.h_full() } else { content.px(24.0) };
    let content = col().key("pull").w_full().grow(1.0).min_h(0.0).child(content);
    // As high as the window, so that the page ends when the bar is at its top.
    let below = col().w_full().h_full().shrink_by(0.0).child(bar(s, opened, pull, k)).child(content);
    let inside = inside(opened);
    let below = below.on_wheel(move |s: &mut App, wheel: WheelEvent, tx: &mut Tx| {
        s.scroll_pull(wheel, &inside, tx);
        false
    });
    let left = opened.left.clone();
    let page = col().key(PULL_PAGE).w_full().h_full().scroll(ScrollSpec { stick_bottom: false });
    let page = page.on_scroll_offset(move |at| left.set(at.max[1] - at.offset[1]));
    page.child(about(s, opened, pull, k)).child(below)
}

/// Its title, how it stands, and what the author wrote.
fn about(s: &App, opened: &OpenedPull, pull: Option<&Pull>, k: &Kit) -> El {
    let title = text(opened.about.title.clone()).font(k.ty.body_medium).color(k.c.text_base);
    let title = title.wrap().selectable(true).role("heading");
    let standing = Some(words::standing(&opened.about)).filter(|words| !words.is_empty());
    let about = [Some(words::about(&opened.about, s.now)), standing].into_iter().flatten();
    let title = col().w_full().gap(4.0).child(title).children(about.map(|line| small(&line, k)));
    let title = title.children(reviewing::note(s, k)).children(merging::notes(opened, k));
    let body = pull.filter(|pull| opened.part != PullPart::Talk && !pull.body.is_empty());
    // All of it is with the comments.
    let body = body.map(|pull| document(opening(&pull.body), "", k).key("message"));
    let why_not = pull.filter(|pull| !pull.can_comment).and_then(|_| writing::why_not(s, k));
    let about =
        col().key("about-pull").w_full().max_w(WIDTH).shrink_by(0.0).px(24.0).pt(24.0).pb(6.0).gap(18.0);
    about.child(row().w_full().child(back(opened, k))).child(title).children(body).children(why_not)
}

/// What stays at the top: the switch, what went wrong, which must not be missed, and whether to merge.
fn bar(s: &App, opened: &OpenedPull, pull: Option<&Pull>, k: &Kit) -> El {
    let bar = col().key("pull-bar").w_full().max_w(WIDTH).shrink_by(0.0).px(24.0).py(12.0).gap(12.0);
    bar.children(problem(s, k)).child(switch(s, opened, pull, k)).children(merging::question(opened, k))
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

/// Between its parts, the way to its page, and the buttons that decide on it.
fn switch(s: &App, opened: &OpenedPull, pull: Option<&Pull>, k: &Kit) -> El {
    let said = pull.map_or(0, |pull| pull.comments.len() + loose(s, pull).count());
    let said = if said > 0 { format!("Conversation ({})", number(said)) } else { "Conversation".into() };
    const PARTS: [PullPart; 3] = [PullPart::Changes, PullPart::Talk, PullPart::Insights];
    let shown = PARTS.iter().position(|part| *part == opened.part);
    let bar = SegmentedControl::new(&["Changes", &said, "Insights"], shown);
    let bar = bar.label("Pull request").key("pull-parts").width(Some(380.0));
    let bar = bar.segment_key(0, "show-changes").segment_key(1, "show-talk").segment_key(2, "show-effect");
    let bar = bar.on_pick(|s: &mut App, i, tx: &mut Tx| s.show_part(PARTS[i], tx)).build(k);
    let page = opened.about.url.clone();
    let open = Button::new("Open on GitHub").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let open = open.on_press(move |s: &mut App| s.browse_to(page.clone())).build(k).key("open-pull");
    let buttons = row().items_center().gap(8.0).child(open).children(reviewing::button(s, opened, k));
    let buttons = buttons.children(merging::buttons(opened, k));
    row().w_full().flex_wrap().items_center().justify_between().gap(12.0).child(bar).child(buttons)
}

/// The files with their changes and the threads below their lines, or a note when there are none to show.
fn code(s: &App, opened: &OpenedPull, pull: &Pull, k: &Kit) -> El {
    let note = match &pull.patch {
        None => "GitHub doesn't send changes that are this large. Its page has them.",
        Some(_) if s.diff.files().is_empty() => "This pull request changes no files.",
        Some(_) => {
            let (key, kit) = (pull_key(opened.about.number), k.clone());
            let thread = move |s: &App, at: &Annotation| below_line(s, &at.id, &kit);
            let write = |s: &mut App, lines: LineRange, tx: &mut Tx| s.write_on_lines(lines, tx);
            let can_comment = pull.can_comment;
            return changes::view(
                s,
                key,
                |diff| {
                    let diff = diff.annotation(thread);
                    if can_comment { diff.on_comment(write) } else { diff }
                },
                k,
            );
        }
    };
    col().px(24.0).child(paragraph(note, k.c.text_muted, k))
}

/// The thread with this id, or the field for a new one, as it stands in the code.
fn below_line(s: &App, id: &str, k: &Kit) -> El {
    let place = col().w_full().max_w(WIDTH).px(12.0).py(8.0);
    if let Some(draft) = s.drafts().iter().find(|draft| draft.key() == id) {
        return place.child(card(k).child(writing::field(draft, k)));
    }
    let opened = s.shown_pull();
    let pull = opened.and_then(|opened| opened.read.as_ref()?.as_ref().ok());
    let thread = pull.and_then(|pull| pull.threads.iter().find(|thread| thread.id == id));
    let (Some(opened), Some(thread)) = (opened, thread) else { return col() };
    place.child(self::thread(s, opened, thread, k))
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
    let below = is_whole.then(|| writing::below_thread(s, opened, thread, k)).flatten();
    card(k).key(format!("thread-{}", thread.id)).children(toggle).children(comments).children(below)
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

/// Fields for comments whose lines are gone since they were begun.
fn loose_drafts(s: &App, k: &Kit) -> Vec<El> {
    let is_placed = |draft: &Draft| s.diff.annotations().iter().any(|at| at.id == draft.key());
    let loose = s.drafts().iter().filter(|draft| matches!(draft.place, Place::Lines(_)) && !is_placed(draft));
    loose.map(|draft| card(k).child(writing::field(draft, k))).collect()
}

/// What the author wrote, and all that was said elsewhere than at a line.
fn talk(s: &App, opened: &OpenedPull, pull: &Pull, k: &Kit) -> El {
    let body = (!pull.body.is_empty()).then(|| document(&pull.body, "", k).key("description"));
    let comments = pull.comments.iter().enumerate();
    let comments = comments.map(|(i, one)| card(k).key(format!("comment-{i}")).child(comment(s, one, k)));
    let threads = loose(s, pull).map(|one| {
        let place = small(&words::place(one), k);
        col().w_full().gap(4.0).child(place).child(thread(s, opened, one, k))
    });
    let threads: Vec<El> = threads.chain(loose_drafts(s, k)).collect();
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
    let content = content.children(writing::whole(s, pull.can_comment, k));
    k.scroll_bar(viewport(inside(opened)).child(content))
}

fn insights(s: &App, opened: &OpenedPull, k: &Kit) -> El {
    let Some(page) = &s.insights else { return col() };
    let content = col().w_full().max_w(WIDTH).px(24.0).pb(24.0).child(effect::view(opened, page, k));
    k.scroll_bar(viewport(inside(opened)).child(content))
}

/// Key of what scrolls in the part that is shown.
fn inside(opened: &OpenedPull) -> String {
    match opened.part {
        PullPart::Changes => changes::ROWS.into(),
        PullPart::Talk => format!("talk-{}", opened.about.number),
        PullPart::Insights => format!("effect-{}", opened.about.number),
    }
}
