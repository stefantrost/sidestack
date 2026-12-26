//! The tabs of a project's page. A tab is only there when it has something to show.

use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rune::{El, Tx, col, el, row};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, MissingImage, SegmentedControl,
    SegmentedMetrics, Spinner,
};
use sidestack_core::describe::{Stint, age, timeline};
use sidestack_core::docs::{Part, Plan};
use sidestack_core::git::{COMMITS, Commit};
use sidestack_core::sessions::Session;
use sidestack_core::{Facts, Status, text as plain};

use crate::state::App;
use crate::view::{button, markdown, paragraph, section, small};
use crate::{details, insights, tickets};

/// Uncommitted files listed before the rest is only counted.
const FILES: usize = 20;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Tab {
    /// The project's README, or the way to get one.
    #[default]
    Readme,
    History,
    Plan,
    /// What the code tells about where work is hard.
    Insights,
    /// Programs running in tmux.
    Terminal,
    /// Another document, by path.
    Doc(String),
}

impl Tab {
    fn label(&self) -> &str {
        match self {
            Tab::Readme => "README",
            Tab::History => "History",
            Tab::Plan => "Plan",
            Tab::Insights => "Insights",
            Tab::Terminal => "Terminal",
            Tab::Doc(path) => path,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Tab::Readme => "readme",
            Tab::History => "history",
            Tab::Plan => "plan",
            Tab::Insights => "insights",
            Tab::Terminal => "terminal",
            Tab::Doc(path) => path,
        }
    }
}

fn of(s: &App, facts: &Facts) -> Vec<Tab> {
    let git = facts.git.as_ref().is_some_and(|g| !g.commits.is_empty() || !g.changed.is_empty());
    let mut tabs = Vec::new();
    tabs.extend((facts.status != Status::Gone).then_some(Tab::Readme));
    tabs.extend((s.session().is_some() && !s.split_is_open()).then_some(Tab::Terminal));
    tabs.extend((git || !facts.sessions.is_empty()).then_some(Tab::History));
    // Also without a plan: that is where the first ticket is added.
    tabs.extend((facts.status != Status::Gone).then_some(Tab::Plan));
    // Whether there is code is only known once it was read.
    tabs.extend((!matches!(facts.status, Status::Gone | Status::Empty)).then_some(Tab::Insights));
    let others = facts.docs.iter().filter(|doc| !doc.is_readme());
    tabs.extend(others.map(|doc| Tab::Doc(doc.path.clone())));
    tabs
}

/// The chosen tab, or the first one once that has nothing to show anymore.
pub fn shown(s: &App, facts: &Facts) -> Tab {
    let tabs = of(s, facts);
    if tabs.contains(&s.tab) { s.tab.clone() } else { tabs.into_iter().next().unwrap_or_default() }
}

/// `None` when there is only one.
pub fn bar(s: &App, facts: &Facts, shown: &Tab, k: &Kit) -> Option<El> {
    let tabs = of(s, facts);
    let labels: Vec<&str> = tabs.iter().map(Tab::label).collect();
    let selected = tabs.iter().position(|tab| tab == shown);
    // Each as wide as its label: as wide as the longest, they wouldn't all fit next to the icons.
    let mut k = k.clone();
    k.segments_fit_labels = true;
    let padding = 2.0 * SegmentedMetrics::kit(&k).padding_x;
    let widths = labels.iter().map(|label| rune::text::measure(label, &[], k.ty.ui, None).0 + padding);
    let bar = SegmentedControl::new(&labels, selected).as_tabs().width(Some(widths.sum()));
    let mut bar = bar.scrolls(true).label("Project").key("tabs");
    for (i, tab) in tabs.iter().enumerate() {
        bar = bar.segment_key(i, format!("tab-{}", tab.id()));
    }
    let bar = bar.on_pick(|s: &mut App, i, _: &mut Tx| {
        if let Some(tab) = s.project().and_then(|facts| of(s, facts).into_iter().nth(i)) {
            s.show_tab(tab);
        }
    });
    // In a small window they scroll.
    (tabs.len() > 1).then(|| bar.build(&k).shrink().min_w(0.0))
}

/// Everything but the terminal.
pub fn content(s: &App, facts: &Facts, tab: &Tab, k: &Kit) -> El {
    match tab {
        Tab::Readme => match facts.readme() {
            Some(doc) => col().child(document(&doc.text, &doc.path, k).key("doc")),
            None => no_readme(s, facts, k),
        },
        Tab::History => match s.details.as_ref().zip(s.detailed()) {
            Some((details, session)) => details::page(s, facts, session, details, k),
            None => history(s, facts, k),
        },
        Tab::Plan => {
            let plans = facts.plans.iter().map(|p| plan(p, s, k).key(p.path.clone()));
            let frozen = facts.plans.iter().any(|p| p.frozen && !p.path.contains('/'));
            let tickets = (!frozen).then(|| tickets::view(s, facts, k).key("ticket-view"));
            col().gap(36.0).children(tickets).children(plans)
        }
        Tab::Insights => insights::page(s, k),
        Tab::Doc(path) => {
            let doc = facts.docs.iter().find(|doc| doc.path == *path);
            col().children(doc.map(|doc| document(&doc.text, path, k).key("doc")))
        }
        Tab::Terminal => col(),
    }
}

/// Says that there is no README, with the way to get one.
fn no_readme(s: &App, facts: &Facts, k: &Kit) -> El {
    let key = facts.project.key();
    let body = col().w_full().gap(10.0);
    if s.writing.contains(&key) {
        let note = paragraph(&format!("{} is writing a README…", s.model()), k.c.text_muted, k);
        let spinner = Spinner::new().build(k);
        return body.child(row().items_center().gap(10.0).child(spinner).child(note).key("writing"));
    }
    let body = body.child(paragraph("This project has no README yet.", k.c.text_muted, k));
    if facts.status == Status::Empty {
        return body;
    }
    if !s.has_llm() {
        let choose = button("Choose who writes it", ButtonVariant::Outline, App::show_settings, k);
        let note = "Claude or a model on this computer can write one.";
        return body.child(small(note, k)).child(row().child(choose.key("choose-llm")));
    }
    let failed = s.failed.get(&key);
    let why = failed.map(|why| paragraph(&format!("Writing one failed: {why}"), k.c.danger.fg, k));
    let label = if failed.is_some() { "Try again" } else { "Write a README" };
    let write = button(label, ButtonVariant::Outline, App::write_readme, k).key("write-readme");
    let note = format!(
        "{} writes it from the project's files and commits, as README.md. It isn't committed, so you can \
         change it first.",
        s.model()
    );
    body.children(why).child(small(&note, k)).child(row().child(write))
}

/// The text of a file, or a part of it. `path` is the file's in the project.
pub fn document(text: &str, path: &str, k: &Kit) -> El {
    // Data for other programs above the text would be drawn as one big heading.
    let front = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n"));
    let front = front.filter(|(data, _)| data.lines().next().is_some_and(|line| line.contains(':')));
    let text = front.map_or(text, |(_, text)| text);
    markdown(text, path).missing_image(MissingImage::AltText).build(k)
}

/// What is left of a plan. The whole file only when asked for, or when it has no checkboxes to tell.
fn plan(plan: &Plan, s: &App, k: &Kit) -> El {
    let mut body = col().w_full().gap(22.0).child(small(&about(plan, s.now), k));
    let tells = plan.tickets.is_some() || plan.open + plan.done > 0;
    if plan.tickets.is_none() && tells && plan.open == 0 {
        body = body.child(paragraph("Nothing is left to do.", k.c.text_muted, k));
    }
    let parts = plan.left.iter().enumerate();
    body = body.children(parts.map(|(i, p)| part(p, &plan.path, k).key(format!("part-{i}"))));
    match &plan.file {
        Some(file) => body.children(plan_file(plan, file, tells, s, k)),
        None => body,
    }
}

/// Where a plan is, how much of it is open, and how far it can be trusted.
fn about(plan: &Plan, now: Timestamp) -> String {
    let mut about = plan.path.clone();
    if plan.open > 0 {
        about += &format!(", {} open", plan.open);
    }
    about += ".";
    if let Some(age) = age(plan, now) {
        about += &format!(" {age}");
    }
    if plan.frozen {
        about += " No longer maintained, so it may be out of date.";
    }
    about
}

/// The buttons for a plan's file, and its text. That is hidden at first when the plan `tells` what is left.
fn plan_file(plan: &Plan, file: &str, tells: bool, s: &App, k: &Kit) -> impl Iterator<Item = El> {
    let whole = s.whole_plans.contains(&plan.path);
    let button = |label: &str, press: fn(&mut App, &str)| {
        let path = plan.path.clone();
        let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
        button.on_press(move |s: &mut App| press(s, &path)).build(k)
    };
    let toggle = tells.then(|| {
        let label = if whole { "Hide the whole file" } else { "Show the whole file" };
        button(label, App::toggle_whole_plan).key(format!("whole-{}", plan.path))
    });
    let edit = button("Edit in nvim", App::edit_file).key(format!("edit-{}", plan.path));
    let buttons = row().gap(8.0).children(toggle).child(edit);
    let line = (tells && whole).then(|| el().w_full().h(1.0).fill(k.c.border_muted));
    let text = (whole || !tells).then(|| document(file, &plan.path, k).key("file"));
    [Some(buttons), line, text].into_iter().flatten()
}

fn part(part: &Part, path: &str, k: &Kit) -> El {
    let items: Vec<String> = part.items.iter().map(|item| format!("- {item}")).collect();
    let items = document(&items.join("\n"), path, k);
    let Some(heading) = &part.heading else { return items };
    let progress = format!("{} of {} done", part.done, part.done + part.items.len());
    let progress = (part.done > 0).then(|| small(&progress, k));
    section(heading, progress.into_iter().chain([items]).collect(), k)
}

fn history(s: &App, facts: &Facts, k: &Kit) -> El {
    let mut body = col().gap(22.0);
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
    if !files.is_empty() {
        body = body.child(section("Uncommitted", files, k).key("uncommitted"));
    }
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
