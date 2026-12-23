use jiff::Timestamp;
use rune::{Color, Cx, El, Icon, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::shell::{
    INSPECTOR, RowStatus, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitPane, SplitView, Toolbar,
};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Markdown, Menu, MenuItem, Select,
    SelectAppearance, SelectOption, Spinner, glyphs,
};
use sidestack_core::agents::{Agent, State};
use sidestack_core::describe::{agent_name, ago, dated, history, risks, running, state};
use sidestack_core::{Briefing, Facts, Status, Stored, Terminal};

use crate::split::Side;
use crate::state::App;
use crate::tabs::{self, Tab};
use crate::terminal;

pub const TERMINAL: &str = "terminal";
const NEW: &str = "new-session";
/// The kit's icon for a split beside the page, turned.
static BELOW: Icon = Icon {
    name: "terminal-below",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1" fill="none"/><path d="M2.5 9H13.5" stroke="currentColor" stroke-width="1"/>"#,
};
/// In the style of the kit's circled check and cross.
static QUESTION: Icon = Icon {
    name: "question",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.5" stroke="currentColor"/><path d="M6.25 6.5C6.25 5.5 7 4.75 8 4.75S9.75 5.5 9.75 6.4C9.75 7.6 8 7.75 8 9M8 10.75V11.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
/// Seconds for which it is news that an agent has finished. Some stay open for weeks after.
const NEWS: i64 = 86_400;
/// Lines longer than this are hard to read.
const WIDTH: f32 = 760.0;

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    if s.dark.replace(cx.system_dark()) != cx.system_dark() {
        s.wake();
    }
    let mut toolbar = Toolbar::new();
    if let Some(facts) = s.project() {
        toolbar = toolbar.title(facts.project.name.clone());
        if facts.status != Status::Gone {
            toolbar = toolbar.trailing(split_buttons(s, &k));
        }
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

/// Where the terminal shows next to the page.
fn split_buttons(s: &App, k: &Kit) -> El {
    let sides = [
        (Side::Below, &BELOW, "split-below", "Terminal below"),
        (Side::Beside, &INSPECTOR, "split-beside", "Terminal beside"),
    ];
    let buttons = sides.map(|(side, icon, key, label)| {
        let current = s.split.side == side;
        // The key opens the side used last.
        let help = if current { format!("{label} (⌘J)") } else { label.into() };
        IconButton::new(icon)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .pressed(current && s.split_is_open())
            .label(label)
            .help(help)
            .on_press(move |s: &mut App| s.toggle_split(side))
            .build(k)
            .key(key)
    });
    row().gap(2.0).children(buttons).key("split-buttons")
}

fn sidebar(s: &App, k: &Kit) -> El {
    let mut sidebar = Sidebar::new().label("Projects");
    for group in s.projects.iter().flatten().collect::<Vec<_>>().chunk_by(|a, b| a.status == b.status) {
        let rows = group.iter().map(|facts| {
            let key = facts.project.key();
            let agents: Vec<_> = s.agents.iter().filter(|a| a.project == key).collect();
            let mut about = vec![facts.project.group.clone()];
            about.extend(risks(facts));
            let mut item = SidebarRow::new(facts.project.name.clone());
            // Agents come sorted: the one that needs the user most is marked at the edge.
            let mut states: Vec<State> =
                agents.iter().filter(|a| !is_old_news(a, s.now)).map(|a| a.state).collect();
            states.dedup();
            let mut marks = states.into_iter().filter_map(|state| mark(state, k));
            if let Some(first) = marks.next() {
                item = item.status(RowStatus::Other(first));
            }
            let others: Vec<El> = marks.collect();
            if !others.is_empty() {
                item = item.trailing(row().gap(6.0).children(others.into_iter().rev()));
            }
            let agents: Vec<String> = agents.iter().map(|agent| running(agent, s.now)).collect();
            let agents = agents.join("\n");
            let last = ago(facts.last_activity, s.now);
            let last = last.trim_end_matches(" ago");
            item.subtitle(about.join(" · "))
                .detail(last)
                .selected(s.selected.as_ref() == Some(&key))
                .on_select({
                    let key = key.clone();
                    move |s: &mut App, _| s.select(key.clone())
                })
                .build(k)
                // Read out instead of the mark, which has no words.
                .description(format!("{last}\n{agents}").trim_end())
                .help(agents)
                .key(key)
        });
        let mut title = group[0].status.label().to_owned();
        title[..1].make_ascii_uppercase();
        sidebar = sidebar.section(SidebarSection::new(title).rows(rows));
    }
    sidebar.build(k)
}

fn is_old_news(agent: &Agent, now: Timestamp) -> bool {
    agent.state == State::Done && agent.since.is_some_and(|t| now.as_second() - t.as_second() > NEWS)
}

/// Shows what an agent is doing or how it ended. `None` when there is nothing to report.
fn mark(state: State, k: &Kit) -> Option<El> {
    let size = k.text_size(14.0);
    let (shape, color) = match state {
        // Agents work for hours. The usual 30 frames a second take 4 % of a processor core.
        State::Working => return Some(Spinner::new().size(size).color(k.c.icon_muted).fps(12.0).build(k)),
        State::Waiting => (&QUESTION, k.c.warning.icon),
        State::Failed => (&glyphs::CIRCLE_X, k.c.danger.icon),
        State::Done => (&glyphs::CIRCLE_CHECK, k.c.success.icon),
        State::Idle | State::Unknown => return None,
    };
    Some(icon(shape, size).color(color))
}

fn page(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    // Stays in place while a tab is scrolled.
    let mut top = col().w_full().max_w(WIDTH).px(24.0).pt(24.0).gap(18.0);
    if let Some(error) = &s.error {
        top = top.child(paragraph(error, k.c.danger.fg, k).key("error"));
    }
    let Some(facts) = s.project() else {
        if s.error.is_none() {
            let note = if s.projects.is_none() { "Reading your projects…" } else { "No projects found." };
            top = top.child(paragraph(note, k.c.text_muted, k).key("note"));
        }
        return top;
    };
    let key = facts.project.key();
    let tab = tabs::shown(s, facts);

    let mut about = col().w_full().gap(6.0);
    about = about.child(small(&facts.project.path.display().to_string(), k).selectable(true).key("path"));
    for line in state(facts) {
        about = about.child(paragraph(&line, k.c.text_muted, k));
    }
    for agent in s.agents_here() {
        about = about.child(paragraph(&running(agent, s.now), k.c.text_muted, k));
    }
    top = top.child(about.key("about"));
    if facts.status != Status::Gone {
        top = top.children(actions(s, facts, k, layer));
    }
    top = top.children(tabs::bar(s, facts, &tab, k));
    if tab == Tab::Terminal {
        return col().key("terminal").w_full().h_full().child(top.pb(12.0)).child(terminal::view(s));
    }
    let content = match &tab {
        Tab::Summary => summary(s, facts, k),
        tab => tabs::content(s, facts, tab, k),
    };
    if s.split_is_open() {
        // There may be little room for the page, so all of it scrolls.
        let page = col().w_full().child(top).child(content.w_full().max_w(WIDTH).padding(24.0));
        let page = k.scroll_bar(viewport(format!("page/{key}")).child(page));
        let (least, terminal) = match s.split.side {
            Side::Below => ((160.0, 120.0), "terminal-below"),
            Side::Beside => ((300.0, 320.0), "terminal-beside"),
        };
        return SplitPane::new(s.split.side.axis(), s.split.share(), page, terminal::view(s))
            .key(terminal)
            .min_sizes(least.0, least.1)
            .label("Resize the terminal")
            .on_change(|s: &mut App, share| s.split.set_share(share))
            .on_double_press(|s: &mut App| s.split.halve())
            .build(k);
    }
    // Keyed by project and tab, so each one starts at the top.
    let content =
        viewport(format!("page/{key}/{}", tab.id())).child(content.w_full().max_w(WIDTH).padding(24.0));
    let content = col().w_full().grow(1.0).min_h(0.0).child(k.scroll_bar(content));
    col().w_full().h_full().child(top).child(content)
}

fn viewport(key: String) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
}

fn summary(s: &App, facts: &Facts, k: &Kit) -> El {
    let stored = s.stored.get(&facts.project.key());
    let body = col().gap(22.0).children(notice(s, facts, stored, k));
    match stored {
        Some(stored) => body.child(briefing(&stored.briefing, s, k)),
        None => body.children(history(facts, s.now).into_iter().map(|(title, lines)| {
            section(title, lines.iter().map(|line| paragraph(line, k.c.text_base, k)).collect(), k)
        })),
    }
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
    let mut buttons = row().w_full().items_center().gap(8.0).flex_wrap();
    if let Some(main) = main {
        buttons = buttons.child(button(&main, ButtonVariant::Contrast, App::resume, k).key("resume"));
    }
    if !s.tools.is_empty() {
        let items = s.tools.iter().map(|&tool| {
            let start = move |s: &mut App| {
                s.open_select = None;
                s.start_agent(tool);
            };
            MenuItem::new(tool.label()).key(format!("new-{}", tool.command())).on_select(start)
        });
        buttons = buttons.child(menu(s, NEW, "New session…", items, k).build(k, layer));
    }
    buttons = buttons.child(button("nvim", ButtonVariant::Outline, App::edit, k).key("edit"));
    let shell = button("Terminal", ButtonVariant::Outline, App::open_terminal, k);
    buttons = buttons.child(shell.key("open-terminal"));
    if facts.git.as_ref().is_some_and(|g| g.page.is_some()) {
        let page = button("Repository", ButtonVariant::Outline, App::browse, k);
        buttons = buttons.child(page.key("browse"));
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
        buttons = buttons.child(el().grow(1.0)).child(choice.build(k, layer));
    }
    let mut actions = col().w_full().gap(8.0).child(buttons);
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

pub fn section(title: &str, content: Vec<El>, k: &Kit) -> El {
    let title = text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    col().w_full().gap(8.0).child(title).children(content)
}

pub fn paragraph(line: &str, color: Color, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.body).color(color).wrap().selectable(true)
}

pub fn small(line: &str, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.small).color(k.c.text_faint).wrap()
}
