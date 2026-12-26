//! The project list: by activity, or in the user's own groups.

use std::sync::Arc;

use jiff::Timestamp;
use rune::{El, Icon, Key, KeyEvent, PayloadHover, Tx, icon, row};
use rune_kit::shell::{RowStatus, Sidebar, SidebarRow, SidebarSection};
use rune_kit::{
    ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem, SegmentedControl, Spinner, TextInput,
    glyphs,
};
use sidestack_core::arrangement::{Arrangement, Section};
use sidestack_core::describe::{ago, risks, running};
use sidestack_core::turns::State;
use sidestack_core::{Agent, Facts};

use crate::state::{App, Naming};
use crate::view::small;

const ADD: &str = "add";
/// Seconds for which it is news that an agent has finished. Some stay open for weeks after.
const NEWS: i64 = 86_400;
/// In the style of the kit's circled check and cross.
static QUESTION: Icon = Icon {
    name: "question",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.5" stroke="currentColor"/><path d="M6.25 6.5C6.25 5.5 7 4.75 8 4.75S9.75 5.5 9.75 6.4C9.75 7.6 8 7.75 8 9M8 10.75V11.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static BULB: Icon = Icon {
    name: "bulb",
    view: 16.0,
    body: r#"<path d="M6 11V10.2C4.8 9.5 4 8.2 4 6.6C4 4.4 5.8 2.5 8 2.5S12 4.4 12 6.6C12 8.2 11.2 9.5 10 10.2V11ZM6.5 13.5H9.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static MORE: Icon = Icon {
    name: "more",
    view: 16.0,
    body: r#"<circle cx="3.5" cy="8" r="1.1" fill="currentColor"/><circle cx="8" cy="8" r="1.1" fill="currentColor"/><circle cx="12.5" cy="8" r="1.1" fill="currentColor"/>"#,
};

/// A project on its way to a group, by key.
struct Dragged(String);

pub fn view(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut sidebar = Sidebar::new().label("Projects");
    let arrangement = s.arrangement.as_ref().filter(|_| s.projects.is_some());
    if let Some(arrangement) = arrangement {
        let header = row().w_full().items_center().gap(6.0);
        sidebar = sidebar.header(header.child(switch(arrangement, k)).child(add_menu(s, k, layer)));
        project_menu(s, arrangement, k, layer);
    }
    if s.projects.is_some() {
        sidebar = sidebar.header_gap(6.0).header(ideas(s, k));
    }
    let sidebar = match arrangement.filter(|a| a.by_group) {
        Some(arrangement) => by_group(s, arrangement, sidebar, k, layer),
        None => by_activity(s, sidebar, k),
    };
    sidebar.build(k)
}

/// Adds the projects to `sidebar`, with a section for each status.
fn by_activity(s: &App, mut sidebar: Sidebar, k: &Kit) -> Sidebar {
    let projects = s.projects.as_deref().unwrap_or_default();
    for group in projects.chunk_by(|a, b| a.status == b.status) {
        let mut title = group[0].status.label().to_owned();
        title[..1].make_ascii_uppercase();
        let rows = group.iter().map(|facts| project(s, facts, k));
        sidebar = sidebar.section(SidebarSection::new(title).rows(rows));
    }
    sidebar
}

/// Adds the user's groups to `sidebar`, then the folders with the other projects.
fn by_group(
    s: &App,
    arrangement: &Arrangement,
    mut sidebar: Sidebar,
    k: &Kit,
    layer: &mut Vec<El>,
) -> Sidebar {
    let projects = s.projects.as_deref().unwrap_or_default();
    let mut new = matches!(s.arranging.naming, Some(Naming::New { .. }))
        .then(|| name_field(s, k).key("new-group-name"));
    for (section, projects) in arrangement.sections(projects) {
        if matches!(section, Section::Folder(_)) {
            // Where the new group will be.
            sidebar = new.take().into_iter().fold(sidebar, Sidebar::child);
        }
        sidebar = sidebar.child(part(s, arrangement, section, &projects, k, layer));
    }
    new.into_iter().fold(sidebar, Sidebar::child)
}

/// Leads to the user's ideas, and says how many there are.
fn ideas(s: &App, k: &Kit) -> El {
    let open = s.ideas.iter().filter(|idea| !idea.done).count();
    let mut row = SidebarRow::new("Ideas").icon(&BULB).selected(s.ideas_shown);
    if open > 0 {
        row = row.detail(open.to_string());
    }
    row.on_select(|s: &mut App, _: &mut Tx| s.show_ideas()).build(k).key("ideas")
}

/// Chooses between the two ways to show the list.
fn switch(arrangement: &Arrangement, k: &Kit) -> El {
    SegmentedControl::new(&["Activity", "Groups"], Some(usize::from(arrangement.by_group)))
        .label("Show projects by")
        .key("arrange")
        .segment_key(0, "by-activity")
        .segment_key(1, "by-group")
        .on_pick(|s: &mut App, picked, _: &mut Tx| s.arrange(|a| a.by_group = picked == 1))
        .build(k)
        .grow(1.0)
        .min_w(0.0)
}

/// The button for a new project or group.
fn add_menu(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let open = s.open_select == Some(ADD);
    let toggle = move |s: &mut App| s.open_select = (!open).then_some(ADD);
    let project = |s: &mut App| {
        s.open_select = None;
        s.start_project();
    };
    let group = |s: &mut App| {
        s.open_select = None;
        s.start_naming(Naming::New { project: None });
    };
    let idea = |s: &mut App| {
        s.open_select = None;
        s.start_new_idea();
    };
    Menu::new(ADD)
        .trigger(icon_button(&glyphs::PLUS, "New project, group or idea", toggle, k))
        .open(open)
        .on_close(|s: &mut App| s.open_select = None)
        .item(MenuItem::new("New project…").key("new-project").on_select(project))
        .item(MenuItem::new("New group…").key("new-group").on_select(group))
        .item(MenuItem::new("New idea…").key("new-idea").on_select(idea))
        .build(k, layer)
}

pub fn icon_button(icon: &'static Icon, label: &str, press: impl Fn(&mut App) + 'static, k: &Kit) -> El {
    IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(label)
        .help(label)
        .on_press(press)
        .build(k)
}

/// A group or a folder with its projects. Projects can be dropped on it.
fn part(
    s: &App,
    arrangement: &Arrangement,
    section: Section,
    projects: &[&Arc<Facts>],
    k: &Kit,
    layer: &mut Vec<El>,
) -> El {
    let mut part = titled_rows(s, arrangement, &section, projects, k, layer);
    if s.arranging.drop.as_ref() == Some(&section) {
        part = part.fill(k.c.hover);
    }
    if matches!(&s.arranging.naming, Some(Naming::Rename(name)) if name == section.title()) {
        part = row().w_full().child(name_field(s, k)).key("rename-group");
    }
    accept_projects(part, section)
}

/// The title of a group or a folder, and its projects unless it is closed.
fn titled_rows(
    s: &App,
    arrangement: &Arrangement,
    section: &Section,
    projects: &[&Arc<Facts>],
    k: &Kit,
    layer: &mut Vec<El>,
) -> El {
    let title = section.title();
    let closed = arrangement.is_closed(section);
    let rows = projects.iter().map(|facts| project(s, facts, k).drag_payload(Dragged(facts.project.key())));
    let mut part = SidebarSection::new(title).collapsed(closed).rows(rows).on_toggle({
        let section = section.clone();
        move |s: &mut App, _: &mut Tx| s.arrange(|a| a.toggle(&section))
    });
    if closed {
        part = part.count(projects.len());
    }
    let mut key = format!("folder-{title}");
    if let Section::Group(name) = section {
        key = format!("group-{title}");
        if projects.is_empty() && !closed {
            part = part.row(small("Drag projects here, or right-click one.", k).px(8.0).py(4.0));
        }
        part = part.action(group_menu(s, arrangement, name, k, layer));
    }
    part.key(key).build(k).radius(k.radius.md)
}

/// Has the projects that are dropped on `part` go to `section`.
fn accept_projects(part: El, section: Section) -> El {
    let over = section.clone();
    part.on_payload_hover(move |s: &mut App, hover: &PayloadHover, _| {
        if hover.over() {
            s.arranging.drop = Some(over.clone());
        } else if s.arranging.drop.as_ref() == Some(&over) {
            // The next one may have been entered already.
            s.arranging.drop = None;
        }
    })
    .on_payload_drop_as(move |s: &mut App, Dragged(project): &Dragged, _, _| {
        let group = match &section {
            Section::Group(name) => Some(name.as_str()),
            Section::Folder(_) => None,
        };
        s.arrange(|a| a.put(project, group));
    })
}

fn name_field(s: &App, k: &Kit) -> El {
    TextInput::new(&s.arranging.name)
        .label("Group name")
        .placeholder("Group name")
        .width(None)
        .on_edit(|s: &mut App| &mut s.arranging.name)
        .on_submit(|s: &mut App, _: &mut Tx| s.finish_naming())
        .on_blur(|s: &mut App, _: &mut Tx| s.finish_naming())
        .on_key_preview(|s: &mut App, event: &KeyEvent, _| {
            let cancel = event.key == Key::Escape;
            if cancel {
                s.arranging.naming = None;
            }
            cancel
        })
        .build(k)
}

/// The button with what can be done to a group.
fn group_menu(s: &App, arrangement: &Arrangement, name: &str, k: &Kit, layer: &mut Vec<El>) -> El {
    let open = s.arranging.group_menu.as_deref() == Some(name);
    let act = |act: fn(&mut App, &str)| {
        let name = name.to_owned();
        move |s: &mut App| {
            s.arranging.group_menu = None;
            act(s, &name);
        }
    };
    let first = arrangement.groups().next() == Some(name);
    let last = arrangement.groups().last() == Some(name);
    let rename = act(|s, name| s.start_naming(Naming::Rename(name.to_owned())));
    let up = act(|s, name| s.arrange(|a| a.shift(name, true)));
    let down = act(|s, name| s.arrange(|a| a.shift(name, false)));
    let remove = act(|s, name| s.arrange(|a| a.remove(name)));
    Menu::new(format!("group-menu-{name}"))
        .trigger(group_menu_button(name, open, k))
        .open(open)
        .on_close(|s: &mut App| s.arranging.group_menu = None)
        .item(MenuItem::new("Rename").key("rename").on_select(rename))
        .item(MenuItem::new("Move up").key("move-up").disabled(first).on_select(up))
        .item(MenuItem::new("Move down").key("move-down").disabled(last).on_select(down))
        .separator()
        .item(MenuItem::new("Remove group").key("remove-group").on_select(remove))
        .build(k, layer)
}

/// Opens the menu of the group `name`, or closes it when it is open.
fn group_menu_button(name: &str, open: bool, k: &Kit) -> El {
    let name = name.to_owned();
    let press = move |s: &mut App| s.arranging.group_menu = (!open).then(|| name.clone());
    icon_button(&MORE, "Change group", press, k)
}

/// Opened with the right mouse button on a project.
fn project_menu(s: &App, arrangement: &Arrangement, k: &Kit, layer: &mut Vec<El>) {
    let Some((project, at)) = &s.arranging.project_menu else { return };
    let current = arrangement.group_of(project);
    let put = |group: Option<&str>| {
        let (project, group) = (project.clone(), group.map(str::to_owned));
        move |s: &mut App| {
            s.arranging.project_menu = None;
            s.arrange(|a| a.put(&project, group.as_deref()));
        }
    };
    let mut menu = Menu::new("project-menu")
        .at(at.x, at.y)
        .open(true)
        .on_close(|s: &mut App| s.arranging.project_menu = None)
        .group_label("Group");
    for group in arrangement.groups() {
        let item = MenuItem::new(group).key(format!("to-group-{group}")).radio(current == Some(group));
        menu = menu.item(item.on_select(put(Some(group))));
    }
    if arrangement.groups().len() > 0 {
        let none = MenuItem::new("None").key("to-no-group").radio(current.is_none());
        menu = menu.item(none.on_select(put(None))).separator();
    }
    let project = project.clone();
    menu.item(MenuItem::new("New group…").key("to-new-group").on_select(move |s: &mut App| {
        s.arranging.project_menu = None;
        s.start_naming(Naming::New { project: Some(project.clone()) });
    }))
    .build_overlay(k, layer);
}

fn project(s: &App, facts: &Facts, k: &Kit) -> El {
    let key = facts.project.key();
    let agents: Vec<_> = s.agents.iter().filter(|a| a.project == key).collect();
    let mut about = vec![facts.project.group.clone()];
    about.extend(risks(facts));
    let mut item = SidebarRow::new(facts.project.name.clone());
    // The one that needs the user most is marked at the edge.
    let mut marks = marks(&agents, s.now, k);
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
    let (select, menu) = (key.clone(), key.clone());
    item.subtitle(about.join(" · "))
        .detail(last)
        .selected(s.selected.as_ref() == Some(&key))
        .on_select(move |s: &mut App, _: &mut Tx| s.select(select.clone()))
        .build(k)
        .on_secondary_press(move |s: &mut App, at, _| s.arranging.project_menu = Some((menu.clone(), at)))
        // Read out instead of the mark, which has no words.
        .description(format!("{last}\n{agents}").trim_end())
        .help(agents)
        .key(key)
}

/// The marks for what the agents of a project do. Agents come sorted: the first needs the user most.
fn marks(agents: &[&Agent], now: Timestamp, k: &Kit) -> impl Iterator<Item = El> {
    let mut states: Vec<State> = agents.iter().filter(|a| !is_old_news(a, now)).map(|a| a.state).collect();
    // Both are a question to the user.
    states.dedup_by_key(|state| if *state == State::Asked { State::Waiting } else { *state });
    states.into_iter().filter_map(|state| mark(state, k))
}

/// The mark for one agent, unless it finished long ago.
pub fn mark_of(agent: &Agent, now: Timestamp, k: &Kit) -> Option<El> {
    if is_old_news(agent, now) { None } else { mark(agent.state, k) }
}

fn is_old_news(agent: &Agent, now: Timestamp) -> bool {
    agent.state == State::Done && agent.since.is_some_and(|t| now.as_second() - t.as_second() > NEWS)
}

/// Shows what an agent is doing or how it ended. `None` when there is nothing to report.
pub fn mark(state: State, k: &Kit) -> Option<El> {
    let size = k.text_size(14.0);
    let (shape, color) = match state {
        // Agents work for hours. The usual 30 frames a second take 4 % of a processor core.
        State::Working => return Some(Spinner::new().size(size).color(k.c.icon_muted).fps(12.0).build(k)),
        State::Waiting | State::Asked => (&QUESTION, k.c.warning.icon),
        State::Failed => (&glyphs::CIRCLE_X, k.c.danger.icon),
        State::Done => (&glyphs::CIRCLE_CHECK, k.c.success.icon),
        State::Idle | State::Unknown => return None,
    };
    Some(icon(shape, size).color(color))
}
