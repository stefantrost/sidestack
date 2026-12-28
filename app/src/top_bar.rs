//! The bar at the top of the window: what is shown, the project's tabs, and icons for where it stands.

use rune::{Cursor, El, Icon, icon, row, text};
use rune_kit::shell::{INSPECTOR, Toolbar};
use rune_kit::{ControlSize, CopyButton, IconButton, IconButtonVariant, Kit, glyphs};
use sidestack_core::describe::{Sign, Topic, ago, folder, running, signs};
use sidestack_core::{Facts, Status};

use crate::split::Side;
use crate::state::{App, Tab};
use crate::{sidebar, tabs};

/// Room for a project's name. A longer one is cut.
const NAME: f32 = 200.0;
/// How much sooner the name gets smaller than the tabs, when there isn't room for both: it is in the
/// project list, too.
const YIELD: f32 = 10_000.0;

static BRANCH: Icon = Icon {
    name: "branch",
    view: 16.0,
    body: r#"<circle cx="4.5" cy="3.5" r="1.75" stroke="currentColor"/><circle cx="4.5" cy="12.5" r="1.75" stroke="currentColor"/><circle cx="11.5" cy="5" r="1.75" stroke="currentColor"/><path d="M4.5 5.25V10.75M11.5 6.75C11.5 9.5 4.5 7.5 4.5 10.75" stroke="currentColor" fill="none"/>"#,
};
static NO_GIT: Icon = Icon {
    name: "no-git",
    view: 16.0,
    body: r#"<circle cx="4.5" cy="3.5" r="1.75" stroke="currentColor"/><circle cx="4.5" cy="12.5" r="1.75" stroke="currentColor"/><path d="M4.5 5.25V10.75M8.5 5.5L13.5 10.5M13.5 5.5L8.5 10.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
};
static CHANGED: Icon = Icon {
    name: "changed",
    view: 16.0,
    body: r#"<path d="M3.5 1.5H9.5L12.5 4.5V14.5H3.5V1.5Z" stroke="currentColor" stroke-linejoin="round" fill="none"/><path d="M8 5V9M6 7H10M6 11.5H10" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
};
static STASHED: Icon = Icon {
    name: "stashed",
    view: 16.0,
    body: r#"<path d="M8 2.5L14 5.5L8 8.5L2 5.5L8 2.5ZM2 8.25L8 11.25L14 8.25M2 11L8 14L14 11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static UP: Icon = Icon {
    name: "up",
    view: 16.0,
    body: r#"<path d="M8 13V3.5M4 7.5L8 3.5L12 7.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static DOWN: Icon = Icon {
    name: "down",
    view: 16.0,
    body: r#"<path d="M8 3V12.5M4 8.5L8 12.5L12 8.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static NO_REMOTE: Icon = Icon {
    name: "no-remote",
    view: 16.0,
    body: r#"<path d="M4.5 12.5C2.75 12.5 1.5 11.25 1.5 9.75C1.5 8.25 2.75 7 4.25 7C4.5 5 6 3.5 8 3.5C10 3.5 11.5 5 11.75 7C13.25 7 14.5 8.25 14.5 9.75C14.5 11.25 13.25 12.5 11.5 12.5H4.5ZM6.5 7.5L9.5 10.5M9.5 7.5L6.5 10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static SHIELD: Icon = Icon {
    name: "shield",
    view: 16.0,
    body: r#"<path d="M8 1.75L13 3.5V7.5C13 10.75 10.9 13.1 8 14.25C5.1 13.1 3 10.75 3 7.5V3.5L8 1.75Z" stroke="currentColor" stroke-linejoin="round" fill="none"/><path d="M8 5V8.5M8 10.5V10.75" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
};
/// In the style of the marks for agents.
static RESUME: Icon = Icon {
    name: "resume",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="6.5" stroke="currentColor"/><path d="M6.5 5.25L11 8L6.5 10.75V5.25Z" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};
/// The kit's icon for a split beside the page, turned.
static BELOW: Icon = Icon {
    name: "terminal-below",
    view: 16.0,
    body: r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1" fill="none"/><path d="M2.5 9H13.5" stroke="currentColor" stroke-width="1"/>"#,
};

pub fn view(s: &App, k: &Kit) -> Toolbar {
    let bar = Toolbar::new();
    if s.ideas_shown {
        return bar.label("Ideas").leading(title("Ideas", k));
    }
    let Some(facts) = s.project() else { return bar };
    let name = &facts.project.name;
    let mut bar = bar.label(name.clone()).leading(title(name, k));
    if let Some(tabs) = tabs::bar(s, facts, &s.shown_tab(facts), k) {
        bar = bar.leading(tabs);
    }
    let signs = signs(facts).into_iter().map(|about| sign(about, k));
    let mut standing = row().key("standing").items_center().gap(2.0).child(path(s, facts, k)).children(signs);
    standing = standing.children(s.alarm().map(|alarm| {
        let help = format!("{}\nClick to see where.", alarm.words);
        let sign = sign(alarm.clone(), k).radius(k.radius.sm).hover_fill(k.c.hover).cursor(Cursor::Pointer);
        sign.role("button").help(help).on_press(|s: &mut App| s.show_tab(Tab::Security))
    }));
    if facts.status != Status::Gone {
        standing = standing.children(agent(s, facts, k));
    }
    bar = bar.trailing(standing);
    if facts.status != Status::Gone {
        let line = row().w(1.0).h(16.0).mx(6.0).fill(k.c.border_muted);
        bar = bar.trailing(line).trailing(split_buttons(s, k));
    }
    bar
}

fn title(name: &str, k: &Kit) -> El {
    let title = text(name.to_owned()).key("title").font(k.ty.ui_medium).color(k.c.text_base);
    let title = title.truncate().help_when_truncated(name);
    row().pl(4.0).pr(10.0).max_w(NAME).min_w(0.0).shrink_by(YIELD).child(title)
}

/// Copies the project's path.
fn path(s: &App, facts: &Facts, k: &Kit) -> El {
    let about = folder(facts);
    let button = CopyButton::new(facts.project.path.display().to_string())
        .icon(if facts.status == Status::Gone { &glyphs::WARNING } else { &glyphs::FOLDER })
        .icon_variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Copy path")
        .help(format!("{about}\nClick to copy the path."))
        .bind(&s.path_copied, |s: &mut App| &mut s.path_copied);
    button.build(k).key("path")
}

/// Its icon and key.
fn shape(about: Topic) -> (&'static Icon, &'static str) {
    match about {
        Topic::Repository => (&BRANCH, "repository"),
        Topic::Changed => (&CHANGED, "changed"),
        Topic::Stashed => (&STASHED, "stashed"),
        Topic::Behind => (&DOWN, "behind"),
        Topic::Unpushed => (&UP, "unpushed"),
        Topic::NoRemote => (&NO_REMOTE, "no-remote"),
        Topic::NoGit => (&NO_GIT, "no-git"),
        Topic::Problem => (&glyphs::WARNING, "problem"),
        Topic::Security => (&SHIELD, "security-sign"),
    }
}

fn sign(sign: Sign, k: &Kit) -> El {
    let (shape, key) = shape(sign.about);
    // What the menu of the icon in the system's top bar lists: work that is only on this computer.
    let at_risk = matches!(sign.about, Topic::Unpushed | Topic::NoRemote | Topic::NoGit | Topic::Problem);
    let (color, ink) = match sign.about {
        Topic::Security => (k.c.danger.icon, k.c.danger.fg),
        _ if at_risk => (k.c.warning.icon, k.c.warning.fg),
        _ => (k.c.icon_muted, k.c.text_muted),
    };
    let count = (sign.count > 0).then(|| text(sign.count.to_string()).font(k.ty.small).color(ink));
    row()
        .key(key)
        .h(24.0)
        .px(5.0)
        .items_center()
        .gap(3.0)
        .child(icon(shape, k.text_size(14.0)).color(color))
        .children(count)
        .role("img")
        .label(sign.words.clone())
        .help(sign.words)
}

/// What the project's agents are doing, and the way back to work with a click.
fn agent(s: &App, facts: &Facts, k: &Kit) -> Option<El> {
    let way_back = s.way_back()?;
    let mut about: Vec<String> = s.agents_here().map(|agent| running(agent, s.now)).collect();
    if about.is_empty()
        && let Some(last) = facts.sessions.first().filter(|session| session.id.is_some())
    {
        let title = last.base_title().unwrap_or("untitled");
        about.push(format!("Last session: {title}, {}", ago(Some(last.ended), s.now)));
    }
    about.push(format!("{way_back} (⌘↩)"));
    let mark = s.agent().and_then(|agent| sidebar::mark_of(agent, s.now, k));
    let button = mark.map_or_else(|| IconButton::new(&RESUME), IconButton::from_el);
    let button = button
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label(way_back)
        .help(about.join("\n"))
        .on_press(App::resume);
    Some(button.build(k).key("resume"))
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
