//! The tabs of a project's page, and what is in them.

use jiff::Timestamp;
use rune::{El, Tx, col, el, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl, SegmentedMetrics, Spinner};
use sidestack_core::describe::age;
use sidestack_core::docs::{Part, Plan};
use sidestack_core::{Facts, Status};

use crate::state::{App, Tab};
use crate::view::{button, document, paragraph, section, small};
use crate::{details, history, insights, map, pulls, security, settings, tickets};

/// `None` when there is only one.
pub fn bar(s: &App, facts: &Facts, shown: &Tab, k: &Kit) -> Option<El> {
    let tabs = s.tabs(facts);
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
        if let Some(tab) = s.project().and_then(|facts| s.tabs(facts).into_iter().nth(i)) {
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
        Tab::History => past(s, facts, k),
        Tab::Plan => plans(s, facts, k),
        Tab::Insights => insights::page(s, k),
        Tab::Map => map::page(s, k),
        Tab::Security => security::page(s, k),
        Tab::Pulls => pulls::view(s, k),
        Tab::Doc(path) => {
            let doc = facts.docs.iter().find(|doc| doc.path == *path);
            col().children(doc.map(|doc| document(&doc.text, path, k).key("doc")))
        }
        Tab::Terminal => col(),
    }
}

/// All days, or the session that was clicked there.
fn past(s: &App, facts: &Facts, k: &Kit) -> El {
    match s.details.as_ref().zip(s.detailed()) {
        Some((details, session)) => details::page(s, facts, session, details, k),
        None => history::page(s, facts, k),
    }
}

/// The tickets, unless the project's own plan is frozen, and what is left of each plan.
fn plans(s: &App, facts: &Facts, k: &Kit) -> El {
    let plans = facts.plans.iter().map(|p| plan(p, s, k).key(p.path.clone()));
    let frozen = facts.plans.iter().any(|p| p.frozen && !p.path.contains('/'));
    let tickets = (!frozen).then(|| tickets::view(s, facts, k).key("ticket-view"));
    col().gap(36.0).children(tickets).children(plans)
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
        let choose = button("Choose who writes it", ButtonVariant::Outline, settings::show, k);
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
