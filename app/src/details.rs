//! A session in the History tab: what came of it and what is left for the user, with the conversation
//! folded below.

use std::collections::HashSet;
use std::path::PathBuf;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use rune::{El, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, Collapsible, ControlSize, Kit, Link, LinkVariant, Spinner, glyphs};
use sidestack_core::agents::State;
use sidestack_core::describe::{came_out, count, left, session_days, standing, times};
use sidestack_core::git::Commit;
use sidestack_core::review::{Left, Review};
use sidestack_core::sessions::{Session, Turn};
use sidestack_core::{Facts, text as plain, todo};

use crate::sidebar::mark;
use crate::state::App;
use crate::tabs::{LISTED, commit, document, resume};
use crate::view::{paragraph, section, small};

/// Characters of the first message shown before it is cut.
const REQUEST: usize = 300;
/// The commits in the conversation, which are also listed above it.
const SAID: &str = "said";

pub struct Details {
    /// One of the session's transcripts, which tells it from others.
    pub source: PathBuf,
    /// Key of the headline that was clicked.
    pub headline: String,
    /// `None` until it was read, or why it can't be.
    pub review: Option<Result<Review, String>>,
    shows_messages: bool,
    shows_conversation: bool,
    /// Turns to show in full, by time.
    whole: HashSet<Timestamp>,
}

impl Details {
    pub fn new(source: PathBuf, headline: String) -> Details {
        Details {
            source,
            headline,
            review: None,
            shows_messages: false,
            shows_conversation: false,
            whole: HashSet::new(),
        }
    }
}

pub fn page(s: &App, facts: &Facts, session: &Session, details: &Details, k: &Kit) -> El {
    let now = s.now.to_zoned_datetime(TimeZone::system());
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
    let review = details.review.as_ref().and_then(|review| review.as_ref().ok());
    let body = col().w_full().gap(24.0).child(row().child(back));
    let body = body.child(top(s, facts, session, review, &now, k));
    let review = match &details.review {
        None => {
            let note = paragraph("Reading the session…", k.c.text_muted, k);
            let spinner = Spinner::new().build(k);
            return body.child(row().items_center().gap(10.0).child(spinner).child(note));
        }
        Some(Err(why)) => {
            return body.child(paragraph(&format!("Can't read the session: {why}"), k.c.danger.fg, k));
        }
        Some(Ok(review)) => review,
    };
    let rows = review.left.iter().map(|item| self::item(item, k)).collect();
    let body = body.children((!review.left.is_empty()).then(|| part("Left for you", rows, k).key("left")));
    if review.turns.is_empty() {
        let note = "What was said is gone, because the agent deleted it. So it isn't known whether a question \
                    is open.";
        return body.children(outcome(session, review, k)).child(small(note, k));
    }
    body.child(asked(review, details, &now, k))
        .children(outcome(session, review, k))
        .child(conversation(session, review, details, &now, k))
}

/// The title, and how the session stands.
fn top(
    s: &App,
    facts: &Facts,
    session: &Session,
    review: Option<&Review>,
    now: &ZonedDateTime,
    k: &Kit,
) -> El {
    let title = session.base_title().unwrap_or("untitled").to_owned();
    let title =
        text(title).font(k.ty.body_medium).color(k.c.text_base).wrap().selectable(true).role("heading");
    let agent = s.agent_in(session);
    let state = state(agent.map(|agent| agent.state), review);
    let mut about: Vec<String> = Vec::new();
    about.extend(state.and_then(|state| standing(state, agent.is_some())).map(str::to_owned));
    about.push(session.tool.label().into());
    // Most often it is the project's own.
    if let Ok(folder) = session.cwd.strip_prefix(&facts.project.path)
        && !folder.as_os_str().is_empty()
    {
        about.push(format!("in {}", plain::clean(&folder.to_string_lossy())));
    }
    about.extend(Some(times(session, now)).filter(|times| !times.is_empty()));
    about.extend(review.and_then(|review| review.cost).map(|cost| format!("${cost:.2}")));
    let mark = state.and_then(|state| mark(state, k));
    let about = row().items_center().gap(6.0).children(mark).child(small(&about.join(" · "), k).shrink());
    let title = col().grow(1.0).min_w(0.0).gap(4.0).child(title).child(about);
    row().w_full().items_center().gap(10.0).child(title).child(resume(s, session, k)).key("session")
}

/// What the agent is doing, or how its last turn went. A question stays one here until it is answered,
/// also when the user went on in another session.
fn state(running: Option<State>, review: Option<&Review>) -> Option<State> {
    if let Some(state) = running.filter(|state| !matches!(state, State::Idle | State::Unknown)) {
        return Some(state);
    }
    let asks = review.is_some_and(|review| review.left.iter().any(|left| matches!(left, Left::Question(_))));
    let last = if asks { Some(State::Asked) } else { review.and_then(|review| review.state) };
    match last {
        // The agent was closed or stopped in the middle of it.
        Some(State::Working) => Some(State::Idle),
        None => running,
        last => last,
    }
}

fn part(title: &str, content: Vec<El>, k: &Kit) -> El {
    let title = title.to_uppercase();
    let title = text(title).font(k.ty.small_medium).color(k.c.text_faint).role("heading");
    col().w_full().gap(8.0).child(title).children(content)
}

/// Something the user has to do, and what it is about.
fn item(item: &Left, k: &Kit) -> El {
    let (what, about, place) = left(item);
    let about = col().grow(1.0).min_w(0.0).gap(2.0).child(document(&about, "", k));
    let about = about.children(place.map(|place| small(&place, k)));
    row().w_full().items_start().gap(10.0).child(small(what, k).w(96.0).pt(3.0)).child(about)
}

/// The ticket or message the session began with, and the other messages in a line each.
fn asked(review: &Review, details: &Details, now: &ZonedDateTime, k: &Kit) -> El {
    let (first, others) = (&review.turns[0], &review.turns[1..]);
    let request = todo::asked_for(&first.question).unwrap_or(&first.question);
    let mut content = vec![paragraph(&plain::clip(request, REQUEST), k.c.text_base, k)];
    if let Some(last) = others.last() {
        let at = |turn: &Turn| turn.time.to_zoned_datetime(now.time_zone().clone());
        let is_one_day = at(first).date() == at(last).date();
        let (format, width) = if is_one_day { ("%H:%M", 40.0) } else { ("%-d %b %H:%M", 88.0) };
        let lines = others.iter().map(|turn| {
            let line = text(plain::one_line(&turn.question)).font(k.ty.body).color(k.c.text_muted).truncate();
            let time = small(&at(turn).strftime(format).to_string(), k).w(width);
            row().w_full().items_center().gap(10.0).child(time).child(line.grow(1.0).min_w(0.0))
        });
        let title = count(others.len(), "more message");
        let list = col().w_full().gap(4.0).children(lines);
        content.push(fold("messages", &title, details.shows_messages, |d| &mut d.shows_messages, list, k));
    }
    part("Asked", content, k).key("asked")
}

/// Tickets and commits. Without any, the session was probably about finding something out, so what the
/// agent said last is what came of it.
fn outcome(session: &Session, review: &Review, k: &Kit) -> Option<El> {
    let mut content = Vec::new();
    if let Some(all) = came_out(review) {
        content.push(paragraph(&all, k.c.text_base, k));
        let list = |rows: Vec<El>| (!rows.is_empty()).then(|| col().w_full().gap(6.0).children(rows));
        content.extend(list(review.tickets.iter().map(|title| ticket(title, k)).collect()));
        content.extend(list(review.commits.iter().map(|c| commit(c, LISTED, k)).collect()));
    } else {
        if let Some(turn) = review.turns.last().filter(|turn| !turn.answer.is_empty()) {
            content.push(document(plain::opening(&turn.answer), "", k));
        }
        if !review.tells_commits {
            let tool = session.tool.label();
            let note = format!("There may be commits: Sidestack can't tell which ones {tool} made.");
            content.push(small(&note, k));
        }
    }
    (!content.is_empty()).then(|| part("Came out", content, k).key("came-out"))
}

/// A finished ticket, in line with the commits below.
fn ticket(title: &str, k: &Kit) -> El {
    let tick = icon(&glyphs::CIRCLE_CHECK, k.text_size(14.0)).color(k.c.success.icon);
    let title = document(title, "", k).opacity(0.7);
    let title = col().grow(1.0).min_w(0.0).child(title);
    row().w_full().items_center().gap(10.0).pl(20.0).child(row().w(56.0).child(tick)).child(title)
}

/// Everything that was said, by day, with the commits that came of it.
fn conversation(session: &Session, review: &Review, details: &Details, now: &ZonedDateTime, k: &Kit) -> El {
    let title = if details.shows_conversation { "Hide conversation" } else { "Show conversation" };
    let mut all = col().w_full().gap(22.0);
    // Folded, it isn't worth the work.
    let days = details.shows_conversation.then(|| session_days(session, &review.turns, &review.commits, now));
    for day in days.into_iter().flatten() {
        let turns = day.turns.iter().map(|(turn, commits)| {
            self::turn(turn, commits, &hour(turn, now), details.whole.contains(&turn.time), k)
        });
        let commits = day.commits.iter().map(|c| commit(c, SAID, k));
        let rows = col().w_full().gap(22.0).children(turns);
        let rows =
            rows.children((!day.commits.is_empty()).then(|| col().w_full().gap(6.0).children(commits)));
        all = all.child(section(&day.title, vec![rows], k).key(day.title));
    }
    let is_open = details.shows_conversation;
    fold("conversation", title, is_open, |d| &mut d.shows_conversation, all, k)
}

/// Something that shows only once the user wants to see it.
fn fold(
    key: &str,
    title: &str,
    is_open: bool,
    which: fn(&mut Details) -> &mut bool,
    content: El,
    k: &Kit,
) -> El {
    Collapsible::new(title, is_open)
        .key(key)
        .ghost()
        .control_size(ControlSize::Regular)
        .arrow_start()
        .arrow_always()
        .on_toggle(move |s: &mut App| {
            if let Some(details) = &mut s.details {
                let shows = which(details);
                *shows = !*shows;
            }
        })
        .child(content.pt(8.0))
        .build(k)
}

fn hour(turn: &Turn, now: &ZonedDateTime) -> String {
    turn.time.to_zoned_datetime(now.time_zone().clone()).strftime("%H:%M").to_string()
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
    let made = (!commits.is_empty())
        .then(|| col().w_full().gap(6.0).children(commits.iter().map(|c| commit(c, SAID, k))));
    body.children(made).key(format!("turn-{at}"))
}
