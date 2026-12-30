//! The app's own items in the menu bar.

use rune::{MenuItem, Shortcut, Tx};
use sidestack_core::tools::Tool;

use crate::settings;
use crate::state::{App, Offers, Tab};

const PROJECT: &str = "Project";
const VIEW: &str = "View";

/// Brings the menu bar up to date.
pub fn update(s: &mut App) {
    if let Some(offers) = s.new_offers() {
        let items = items(&offers);
        s.set_menu(offers, items);
    }
}

pub fn items(offers: &Offers) -> Vec<MenuItem<App>> {
    let settings = with_key(MenuItem::new("Settings…", |s: &mut App, _| settings::show(s)), "mod+,");
    [settings].into_iter().chain(view_items(offers)).chain(project_items(offers)).collect()
}

fn view_items(offers: &Offers) -> [MenuItem<App>; 6] {
    let refresh = with_key(MenuItem::new("Refresh", |s: &mut App, _| s.refresh()).menu(VIEW), "mod+r");
    let split = MenuItem::new("Show or Hide Terminal", |s: &mut App, _| s.toggle_split(s.split.side));
    let split = with_key(split.menu(VIEW), "mod+j");
    let insights = opening("insights", "Code Insights", "mod+i", |s| s.show_tab(Tab::Insights));
    let insights = insights.menu(VIEW).enabled(offers.has_code);
    let map = opening("map", "Code Map", "mod+shift+m", |s| s.show_tab(Tab::Map));
    let map = map.menu(VIEW).enabled(offers.has_code);
    let security = opening("security", "Security", "mod+shift+s", |s| s.show_tab(Tab::Security));
    let security = security.menu(VIEW).enabled(offers.has_code);
    let pulls = opening("pulls", "Pull Requests", "mod+shift+p", |s| s.show_tab(Tab::Pulls));
    let pulls = pulls.menu(VIEW).enabled(offers.has_pulls);
    [refresh, split, insights, map, security, pulls]
}

fn project_items(offers: &Offers) -> [MenuItem<App>; 7] {
    let way_back = offers.way_back.as_deref().unwrap_or("Continue");
    let resume = opening("resume", way_back, "mod+enter", App::resume).enabled(offers.way_back.is_some());
    let new = sessions(offers, "new", "New Session", App::start_agent).enabled(offers.opens);
    let branch = sessions(offers, "branch", "New Session on a Branch", App::start_on_branch);
    let branch = branch.enabled(offers.can_branch);
    let nvim = opening("edit", "Open in nvim", "mod+e", App::edit).enabled(offers.opens);
    let shell = opening("open-terminal", "Open Terminal", "mod+t", App::open_terminal).enabled(offers.opens);
    let page = MenuItem::new("Open Repository Page", |s: &mut App, _| s.browse()).id("browse");
    let page = with_key(page.menu(PROJECT), "mod+shift+r").enabled(offers.has_page);
    [resume, new, branch, MenuItem::separator().menu(PROJECT), nvim, shell, page]
}

/// Offers each agent that is installed. `id` begins those of the items.
fn sessions(offers: &Offers, id: &str, title: &str, start: fn(&mut App, Tool)) -> MenuItem<App> {
    let agents = offers.tools.iter().map(|&tool| {
        let start = move |s: &mut App, _: &mut Tx| {
            s.show_window();
            start(s, tool);
        };
        MenuItem::with_action(tool.label(), start).id(format!("{id}-{}", tool.command()))
    });
    MenuItem::submenu(title, agents).id(format!("{id}-session")).menu(PROJECT)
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
