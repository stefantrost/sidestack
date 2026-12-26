//! The History tab: what isn't committed, then the sessions of each day with the commits they made.

use std::path::PathBuf;

use jiff::tz::TimeZone;
use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant};
use sidestack_core::describe::{Stint, timeline};
use sidestack_core::git::{COMMITS, Commit};
use sidestack_core::sessions::Session;
use sidestack_core::{Facts, text as plain};

use crate::state::App;
use crate::view::{paragraph, section, small};

/// Uncommitted files listed before the rest is only counted.
const FILES: usize = 20;

pub fn page(s: &App, facts: &Facts, k: &Kit) -> El {
    let mut body = col().gap(22.0).children(uncommitted(facts, k));
    for day in timeline(facts, &s.now.to_zoned_datetime(TimeZone::system())) {
        let stints = day.stints.iter().map(|stint| {
            let source = stint.session.sources.first().cloned().unwrap_or_default();
            let name = source.file_stem().unwrap_or_default().to_string_lossy();
            self::stint(s, stint, format!("session-{}-{name}", day.date), source.clone(), k)
        });
        let others = (!day.others.is_empty()).then(|| {
            // Without any session, there was none to look for.
            let title = (!facts.sessions.is_empty()).then(|| small("No session found", k));
            col().w_full().gap(6.0).children(title).children(day.others.iter().map(|c| commit(c, LISTED, k)))
        });
        let rows = col().w_full().gap(14.0).children(stints).children(others);
        body = body.child(section(&day.title, vec![rows], k).key(day.title));
    }
    if facts.git.as_ref().is_some_and(|g| g.commits.len() + g.elsewhere.len() >= COMMITS) {
        body = body.child(small(&format!("Older commits than the latest {COMMITS} are not listed."), k));
    }
    body
}

/// The files with changes that aren't committed, if there are any.
fn uncommitted(facts: &Facts, k: &Kit) -> Option<El> {
    let changed = facts.git.iter().flat_map(|g| &g.changed);
    let mut files: Vec<El> = changed
        .clone()
        .take(FILES)
        .map(|path| paragraph(&plain::clean(&path.to_string_lossy()), k.c.text_base, k))
        .collect();
    let more = changed.count() - files.len();
    if more > 0 {
        files.push(small(&format!("and {more} more"), k));
    }
    (!files.is_empty()).then(|| section("Uncommitted", files, k).key("uncommitted"))
}

/// A session with the commits it made that day. `key` is for its headline.
fn stint(s: &App, stint: &Stint, key: String, source: PathBuf, k: &Kit) -> El {
    let session = stint.session;
    let headline = key.clone();
    let title = Link::new(session.base_title().unwrap_or("untitled"))
        .variant(LinkVariant::Neutral)
        .font(k.ty.body)
        .wrap()
        .on_press(move |s: &mut App| s.show_details(source.clone(), headline.clone()))
        .build(k);
    let title = col().items_start().gap(2.0).child(title.key(key)).child(small(&stint.about(), k));
    let resume = stint.is_latest.then(|| resume(s, session, k));
    let line = line(title, k.c.text_base, k).children(resume);
    col().w_full().gap(6.0).child(line).children(stint.commits.iter().map(|c| commit(c, LISTED, k)))
}

/// The way to go on with a session, or why there is none.
pub fn resume(s: &App, session: &Session, k: &Kit) -> El {
    match (&session.id, session.resume()) {
        _ if s.agent_in(session).is_some() => small("open now", k),
        (Some(id), Some(command)) => {
            let (dir, tool) = (session.cwd.clone(), session.tool);
            let button = Button::new("Continue")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut App| s.continue_session(dir.clone(), tool, command.clone()))
                .build(k);
            button.key(format!("continue-{id}"))
        }
        _ => small("deleted", k),
    }
}

/// Where a page lists its commits. Elsewhere on it, one of them may be there again.
pub const LISTED: &str = "commit";

/// A commit to click. `place` tells it from the same one elsewhere on the page.
pub fn commit(commit: &Commit, place: &str, k: &Kit) -> El {
    let branch = commit.branch.as_ref().map(|branch| small(&format!("not merged, on {branch}"), k));
    let key = format!("{place}-{}", commit.hash);
    let (opened, from) = (commit.clone(), key.clone());
    let subject = Link::new(&commit.subject)
        .variant(LinkVariant::Muted)
        .font(k.ty.body)
        .wrap()
        .on_press(move |s: &mut App| s.show_commit(opened.clone(), from.clone()))
        .build(k);
    let subject = col().grow(1.0).min_w(0.0).items_start().gap(2.0).child(subject.key(key)).children(branch);
    // All as wide, so that the subjects line up.
    let hash = small(&commit.hash, k).w(56.0);
    row().w_full().items_center().gap(10.0).pl(20.0).child(hash).child(subject)
}

/// A dot, `content` and room for more at the end.
fn line(content: El, dot: rune::Color, k: &Kit) -> El {
    let dot = rune::text("●").font(k.ty.small).color(dot);
    row().w_full().items_center().gap(10.0).child(dot).child(content.grow(1.0).min_w(0.0))
}
