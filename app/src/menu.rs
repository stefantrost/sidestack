//! The app's own items in the menu bar.

use rune::{MenuItem, Shortcut, Tx};
use sidestack_core::Status;
use sidestack_core::sessions::Tool;

use crate::state::App;
use crate::tabs::Tab;

const PROJECT: &str = "Project";
const VIEW: &str = "View";

/// What the items depend on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    /// Whether there is a project to open something in.
    opens: bool,
    /// Whether that may have code.
    has_code: bool,
    /// See [`App::way_back`].
    way_back: Option<String>,
    tools: Vec<Tool>,
    /// Whether its repository has a page.
    has_page: bool,
}

impl Shown {
    pub fn of(s: &App) -> Shown {
        let Some(facts) = s.project().filter(|facts| facts.status != Status::Gone) else {
            return Shown::default();
        };
        Shown {
            opens: true,
            has_code: facts.status != Status::Empty,
            way_back: s.way_back(),
            tools: s.tools.clone(),
            has_page: facts.git.as_ref().is_some_and(|git| git.page.is_some()),
        }
    }
}

pub fn items(shown: &Shown) -> Vec<MenuItem<App>> {
    let settings = with_key(MenuItem::new("Settings…", |s: &mut App, _| s.show_settings()), "mod+,");
    let refresh = with_key(MenuItem::new("Refresh", |s: &mut App, _| s.scan()).menu(VIEW), "mod+r");
    let split = MenuItem::new("Show or Hide Terminal", |s: &mut App, _| s.toggle_split(s.split.side));
    let split = with_key(split.menu(VIEW), "mod+j");
    let insights = opening("insights", "Code Insights", "mod+i", |s| s.show_tab(Tab::Insights));
    let insights = insights.menu(VIEW).enabled(shown.has_code);

    let way_back = shown.way_back.as_deref().unwrap_or("Continue");
    let resume = opening("resume", way_back, "mod+enter", App::resume).enabled(shown.way_back.is_some());
    let agents = shown.tools.iter().map(|&tool| {
        let start = move |s: &mut App, _: &mut Tx| {
            s.show_window();
            s.start_agent(tool);
        };
        MenuItem::with_action(tool.label(), start).id(format!("new-{}", tool.command()))
    });
    let new = MenuItem::submenu("New Session", agents).id("new-session").menu(PROJECT);
    let nvim = opening("edit", "Open in nvim", "mod+e", App::edit).enabled(shown.opens);
    let shell = opening("open-terminal", "Open Terminal", "mod+t", App::open_terminal).enabled(shown.opens);
    let page = MenuItem::new("Open Repository Page", |s: &mut App, _| s.browse()).id("browse");
    let page = with_key(page.menu(PROJECT), "mod+shift+r").enabled(shown.has_page);
    vec![
        settings,
        refresh,
        split,
        insights,
        resume,
        new.enabled(shown.opens && !shown.tools.is_empty()),
        MenuItem::separator().menu(PROJECT),
        nvim,
        shell,
        page,
    ]
}

/// An item that opens something in the window, which has to be there.
fn opening(id: &str, title: &str, key: &str, open: fn(&mut App)) -> MenuItem<App> {
    let open = move |s: &mut App, _: &mut Tx| {
        s.show_window();
        open(s);
    };
    with_key(MenuItem::with_action(title, open).id(id).menu(PROJECT), key)
}

fn with_key(item: MenuItem<App>, key: &str) -> MenuItem<App> {
    match key.parse::<Shortcut>() {
        Ok(shortcut) => item.key_equivalent(shortcut),
        Err(_) => item,
    }
}
