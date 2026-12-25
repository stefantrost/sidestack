//! A session in the History tab: what the user asked, what the agent said, and what it committed.

use std::collections::HashSet;
use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, Spinner, glyphs};
use sidestack_core::describe::session_days;
use sidestack_core::git::Commit;
use sidestack_core::sessions::{Session, Turn};
use sidestack_core::{Facts, text as plain};

use crate::state::App;
use crate::tabs::{commit, document, resume};
use crate::view::{paragraph, section, small};

pub struct Details {
    /// One of the session's transcripts, which tells it from others.
    pub source: PathBuf,
    /// Key of the headline that was clicked.
    pub headline: String,
    /// When the session had ended as it was read last.
    pub read: Option<Timestamp>,
    /// `None` until it was read, or why it can't be.
    pub turns: Option<Result<Vec<Turn>, String>>,
    /// Turns to show in full, by time.
    whole: HashSet<Timestamp>,
}

impl Details {
    pub fn new(source: PathBuf, headline: String) -> Details {
        Details { source, headline, read: None, turns: None, whole: HashSet::new() }
    }
}

pub fn page(s: &App, facts: &Facts, session: &Session, details: &Details, k: &Kit) -> El {
    let headline = details.headline.clone();
    let back = Link::new("History")
        .variant(LinkVariant::Muted)
        .leading_icon(&glyphs::CHEVRON_LEFT)
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.details = None;
            tx.scroll_into_view(headline.clone());
        })
        .build(k)
        .key("back-to-history");
    let title = session.base_title().unwrap_or("untitled").to_owned();
    let title =
        text(title).font(k.ty.body_medium).color(k.c.text_base).wrap().selectable(true).role("heading");
    let mut about = session.tool.label().to_owned();
    // Most often it is the project's own.
    if let Ok(folder) = session.cwd.strip_prefix(&facts.project.path)
        && !folder.as_os_str().is_empty()
    {
        about += &format!(" · in {}", plain::clean(&folder.to_string_lossy()));
    }
    let title = col().grow(1.0).min_w(0.0).gap(2.0).child(title).child(small(&about, k));
    let title = row().w_full().items_center().gap(10.0).child(title).child(resume(s, session, k));
    let mut body = col().w_full().gap(22.0).child(row().child(back)).child(title);

    let turns = match &details.turns {
        None => {
            let note = paragraph("Reading what was said…", k.c.text_muted, k);
            let spinner = Spinner::new().build(k);
            body = body.child(row().items_center().gap(10.0).child(spinner).child(note));
            &[][..]
        }
        Some(Err(why)) => {
            body = body.child(paragraph(&format!("Can't read what was said: {why}"), k.c.danger.fg, k));
            &[]
        }
        Some(Ok(turns)) => {
            if turns.is_empty() {
                let note = "What was said is gone, because the agent deleted it. Sidestack keeps only the \
                            title and times of a session.";
                body = body.child(paragraph(note, k.c.text_muted, k));
            }
            turns
        }
    };
    let zone = TimeZone::system();
    for day in session_days(facts, session, turns, &s.now.to_zoned_datetime(zone.clone())) {
        let turns = day.turns.iter().map(|(turn, commits)| {
            let time = turn.time.to_zoned_datetime(zone.clone()).strftime("%H:%M").to_string();
            self::turn(turn, commits, &time, details.whole.contains(&turn.time), k)
        });
        let commits = day.commits.iter().map(|c| commit(c, k));
        let rows = col().w_full().gap(22.0).children(turns);
        let rows =
            rows.children((!day.commits.is_empty()).then(|| col().w_full().gap(6.0).children(commits)));
        let title = format!("{}, {}", day.title, day.hours);
        body = body.child(section(&title, vec![rows], k).key(day.title));
    }
    body
}

/// Long ones only begin here, until the user wants to see the rest.
fn turn(turn: &Turn, commits: &[&Commit], time: &str, whole: bool, k: &Kit) -> El {
    let at = turn.time;
    let (question, answer) = match whole {
        true => (&*turn.question, &*turn.answer),
        false => (plain::opening(&turn.question), plain::opening(&turn.answer)),
    };
    let is_long = whole || (question.len(), answer.len()) != (turn.question.len(), turn.answer.len());
    let question = paragraph(question, k.c.text_base, k);
    let question = col().w_full().gap(2.0).child(small(time, k)).child(question);
    let question = question.px(12.0).py(8.0).fill(k.c.hover).radius(k.radius.md);
    let mut body = col().w_full().gap(10.0).child(question);
    if !answer.is_empty() {
        // Links start at the project's folder.
        body = body.child(document(answer, "", k));
    }
    if is_long {
        let more = Button::new(if whole { "Show less" } else { "Show all" })
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut App| {
                if let Some(details) = &mut s.details
                    && !details.whole.remove(&at)
                {
                    details.whole.insert(at);
                }
            })
            .build(k);
        body = body.child(row().child(more.key(format!("whole-{at}"))));
    }
    let made =
        (!commits.is_empty()).then(|| col().w_full().gap(6.0).children(commits.iter().map(|c| commit(c, k))));
    body.children(made).key(format!("turn-{at}"))
}
