use rune::{Color, Cx, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Markdown, Menu, MenuItem, MissingImage, Select,
    SelectAppearance, SelectOption, Spinner,
};
use sidestack_core::describe::{agent_name, ago, busy, dated, history, risks, running, state};
use sidestack_core::{Briefing, Facts, Status, Stored, Terminal};

use crate::state::App;

pub const TERMINAL: &str = "terminal";
const NEW: &str = "new-session";
const OTHER: &str = "other-sessions";

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let mut toolbar = Toolbar::new();
    if let Some(facts) = s.project() {
        toolbar = toolbar.title(facts.project.name.clone());
    }
    let mut layer = Vec::new();
    let split = SplitView::new(page(s, &k, &mut layer))
        .sidebar(&s.sidebar, |s: &mut App| &mut s.sidebar, sidebar(s, &k))
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset())
        .sidebar_toggle(SidebarToggle::new())
        .reduced_motion(cx.is_reduced_motion())
        .build(&k);
    rune_kit::root(split, layer)
}

fn button(label: &str, variant: ButtonVariant, press: fn(&mut App), k: &Kit) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Regular).on_press(press).build(k)
}

fn sidebar(s: &App, k: &Kit) -> El {
    let mut sidebar = Sidebar::new().label("Projects");
    for group in s.projects.iter().flatten().collect::<Vec<_>>().chunk_by(|a, b| a.status == b.status) {
        let rows = group.iter().map(|facts| {
            let key = facts.project.key();
            // Agents come sorted, so the first one is the one that needs the user most.
            let agent = s.agents.iter().find(|a| a.project == key).and_then(|a| busy(a.state));
            let mut about: Vec<String> = agent.map(str::to_owned).into_iter().collect();
            about.push(facts.project.group.clone());
            about.extend(risks(facts));
            SidebarRow::new(facts.project.name.clone())
                .subtitle(about.join(" · "))
                .detail(ago(facts.last_activity, s.now).trim_end_matches(" ago"))
                .selected(s.selected.as_ref() == Some(&key))
                .on_select({
                    let key = key.clone();
                    move |s: &mut App, _| s.select(key.clone())
                })
                .build(k)
                .key(key)
        });
        let mut title = group[0].status.label().to_owned();
        title[..1].make_ascii_uppercase();
        sidebar = sidebar.section(SidebarSection::new(title).rows(rows));
    }
    sidebar.build(k)
}

fn page(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut body = col().w_full().max_w(760.0).padding(24.0).gap(22.0);
    if let Some(error) = &s.error {
        body = body.child(paragraph(error, k.c.danger.fg, k).key("error"));
    }
    let Some(facts) = s.project() else {
        if s.error.is_none() {
            let note = if s.projects.is_none() { "Reading your projects…" } else { "No projects found." };
            body = body.child(paragraph(note, k.c.text_muted, k));
        }
        return body;
    };
    let key = facts.project.key();
    let stored = s.stored.get(&key);

    let mut about = col().w_full().gap(6.0);
    about = about.child(small(&facts.project.path.display().to_string(), k).selectable(true).key("path"));
    for line in state(facts) {
        about = about.child(paragraph(&line, k.c.text_muted, k));
    }
    for agent in s.agents_here() {
        about = about.child(paragraph(&running(agent, s.now), k.c.text_muted, k));
    }
    body = body.child(about);
    if facts.status != Status::Gone {
        body = body.children(actions(s, facts, k, layer));
    }
    body = body.children(notice(s, facts, stored, k));
    body = match stored {
        Some(stored) => body.child(briefing(&stored.briefing, s, k)),
        None => body.children(history(facts, s.now).into_iter().map(|(title, lines)| {
            section(title, lines.iter().map(|line| paragraph(line, k.c.text_base, k)).collect(), k)
        })),
    };
    if let Some(doc) = &facts.doc {
        let markdown = Markdown::new(doc.text.as_str())
            .selectable(true)
            .missing_image(MissingImage::AltText)
            .build(k)
            .key("doc");
        body = body
            .child(el().w_full().h(1.0).fill(k.c.border_muted))
            .child(col().w_full().gap(14.0).child(small(&doc.path, k)).child(markdown));
    }
    // Keyed by project, so each page starts at the top.
    let viewport = col()
        .key(format!("page/{key}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(body);
    k.scroll_bar(viewport)
}

/// The ways back to work on the project. `None` without a terminal to do it in.
fn actions(s: &App, facts: &Facts, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let terminal = s.terminal()?;
    let last = facts.sessions.first().filter(|session| session.id.is_some());
    let main = match (s.agent(), last) {
        (Some(agent), _) => Some(format!("Go to {}", agent_name(agent))),
        (None, Some(last)) => Some(format!("Continue in {}", last.tool.label())),
        (None, None) => s.tools.first().map(|tool| format!("Start {}", tool.label())),
    };
    let mut first = row().w_full().items_center().gap(8.0);
    if let Some(main) = main {
        first = first.child(button(&main, ButtonVariant::Contrast, App::resume, k).key("resume"));
    }
    if !s.tools.is_empty() {
        let items = s.tools.iter().map(|&tool| {
            let start = move |s: &mut App| {
                s.open_select = None;
                s.start_agent(tool);
            };
            MenuItem::new(tool.label()).key(format!("new-{}", tool.command())).on_select(start)
        });
        first = first.child(menu(s, NEW, "New session…", items, k).build(k, layer));
    }
    let others = s.other_sessions();
    if !others.is_empty() {
        let items = others.into_iter().filter_map(|session| {
            let (dir, command) = (session.cwd.clone(), session.resume()?);
            let about = format!("{}, {}", session.tool.label(), ago(Some(session.ended), s.now));
            let item = MenuItem::new(session.base_title().unwrap_or("untitled"))
                .key(format!("continue-{}", session.id.as_ref()?))
                .description(about)
                .on_select(move |s: &mut App| {
                    s.open_select = None;
                    s.continue_session(dir.clone(), command.clone());
                });
            Some(item)
        });
        first = first.child(menu(s, OTHER, "Other sessions…", items, k).max_width(420.0).build(k, layer));
    }
    let mut second = row().w_full().items_center().gap(8.0);
    second = second.child(button("Edit in nvim", ButtonVariant::Outline, App::edit, k).key("edit"));
    let shell = button("Open terminal", ButtonVariant::Outline, App::open_terminal, k);
    second = second.child(shell.key("open-terminal"));
    if facts.git.as_ref().is_some_and(|g| g.page.is_some()) {
        let page = button("Repository page", ButtonVariant::Outline, App::browse, k);
        second = second.child(page.key("browse"));
    }
    if s.terminals.len() > 1 {
        let options: Vec<SelectOption> =
            s.terminals.iter().map(|t| SelectOption::new(t.label(), t.label())).collect();
        let choice = Select::options(TERMINAL, options)
            .label("Open in")
            .appearance(SelectAppearance::Field)
            .width(120.0)
            .current(Some(terminal.label()))
            .open(s.open_select == Some(TERMINAL))
            .on_toggle(|s: &mut App| {
                s.open_select = if s.open_select == Some(TERMINAL) { None } else { Some(TERMINAL) };
            })
            .on_close(|s: &mut App| s.open_select = None)
            .on_choose(|s: &mut App, label: &str, _: &mut Tx| {
                s.open_select = None;
                if let Some(terminal) = Terminal::ALL.into_iter().find(|t| t.label() == label) {
                    s.choose_terminal(terminal);
                }
            });
        first = first.child(el().grow(1.0)).child(small("Open in", k)).child(choice.build(k, layer));
    }
    let mut actions = col().w_full().gap(8.0).child(first).child(second);
    // What continuing brings back.
    if let (None, Some(last)) = (s.agent(), last) {
        let title = last.base_title().unwrap_or("untitled");
        actions =
            actions.child(small(&format!("Last session: {title}, {}", ago(Some(last.ended), s.now)), k));
    }
    Some(actions)
}

/// A button that opens a menu.
fn menu(s: &App, key: &'static str, label: &str, items: impl IntoIterator<Item = MenuItem>, k: &Kit) -> Menu {
    let open = s.open_select == Some(key);
    let trigger = Button::new(label)
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .expanded(open)
        .on_press(move |s: &mut App| s.open_select = (s.open_select != Some(key)).then_some(key))
        .build(k);
    let menu = Menu::new(key).trigger(trigger).open(open).on_close(|s: &mut App| s.open_select = None);
    items.into_iter().fold(menu, Menu::item)
}

/// What stands between the user and a current summary, with the way to get one.
fn notice(s: &App, facts: &Facts, stored: Option<&Stored>, k: &Kit) -> Option<El> {
    let key = facts.project.key();
    if s.writing.contains(&key) {
        let note = paragraph(&format!("{} is writing a summary…", s.model()), k.c.text_muted, k);
        return Some(
            row().items_center().gap(10.0).child(Spinner::new().build(k)).child(note).key("writing"),
        );
    }
    let failure = s.failed.get(&key).map(|e| format!("The summary failed: {e}"));
    let (note, action) = match stored {
        Some(Stored { current: true, .. }) => (failure?, "Try again"),
        Some(Stored { briefing, .. }) => {
            let reason = if briefing.model == s.model() {
                "The project changed since this summary.".into()
            } else {
                format!("This summary is by {}, not {}.", briefing.model, s.model())
            };
            (failure.unwrap_or(reason), "Update summary")
        }
        None if !facts.has_traces() => return None,
        None => (failure.unwrap_or("No summary yet.".into()), "Write summary"),
    };
    let write = button(action, ButtonVariant::Outline, App::write_summary, k).key("write-summary");
    Some(col().w_full().gap(10.0).child(paragraph(&note, k.c.text_muted, k)).child(row().child(write)))
}

fn briefing(b: &Briefing, s: &App, k: &Kit) -> El {
    let said = |as_of, text: &str, sources: &[String]| {
        let mut said = col().w_full().gap(4.0);
        // Summaries mark names of files and commands as code.
        said = said.child(Markdown::new(dated(as_of, text)).selectable(true).build(k));
        if !sources.is_empty() {
            said = said.child(small(&format!("from {}", sources.join("; ")), k));
        }
        said
    };
    let next = if b.next.is_empty() {
        vec![paragraph("No plan or open question found.", k.c.text_muted, k)]
    } else {
        let steps = b.next.iter().enumerate().map(|(i, step)| {
            let number = text(format!("{}.", i + 1)).font(k.ty.body).color(k.c.text_faint).w(18.0);
            let step = said(step.as_of, &step.text, std::slice::from_ref(&step.source));
            row().w_full().gap(6.0).child(number).child(step.grow(1.0).min_w(0.0))
        });
        steps.collect()
    };
    let written =
        format!("Summary by {}, {}. Check it against its sources.", b.model, ago(Some(b.generated), s.now));
    let mut footer = row().w_full().items_center().gap(8.0).child(small(&written, k).shrink());
    if s.selected.as_ref().is_some_and(|key| !s.writing.contains(key)) {
        let again = button("Rewrite", ButtonVariant::GhostMuted, App::write_summary, k);
        footer = footer.child(again.key("rewrite-summary"));
    }
    col()
        .key("briefing")
        .w_full()
        .gap(22.0)
        .child(section("Current state", vec![said(b.state.as_of, &b.state.text, &b.state.sources)], k))
        .child(section("What happened last", vec![said(b.last.as_of, &b.last.text, &b.last.sources)], k))
        .child(section("What's next", next, k))
        .child(footer)
}

fn section(title: &str, content: Vec<El>, k: &Kit) -> El {
    let title = text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    col().w_full().gap(8.0).child(title).children(content)
}

fn paragraph(line: &str, color: Color, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.body).color(color).wrap().selectable(true)
}

fn small(line: &str, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.small).color(k.c.text_faint).wrap()
}
