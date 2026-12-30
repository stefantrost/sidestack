//! The window as a whole: puts the bar at the top, the project list, the page and the terminal together.

use rune::{Cx, El, col};
use rune_kit::Kit;
use rune_kit::shell::{SidebarToggle, SplitPane, SplitView};
use sidestack_core::Facts;

use crate::split::Side;
use crate::state::{App, Tab};
use crate::view::{WIDTH, page_key, paragraph, viewport};
use crate::{commit, ideas, new_project, pulls, sidebar, tabs, terminal_view, top_bar, welcome};

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    // Both are brought up to date in `poll`.
    if s.dark.replace(cx.system_dark()) != cx.system_dark() || s.new_offers().is_some() {
        s.wake();
    }
    let mut layer = Vec::new();
    let page = page(s, &k, &mut layer);
    let split = SplitView::new(page)
        .sidebar(&s.sidebar, |s: &mut App| &mut s.sidebar, sidebar::view(s, &k, &mut layer))
        .toolbar(top_bar::view(s, &k))
        .titlebar_inset(cx.titlebar_inset())
        .sidebar_toggle(SidebarToggle::new())
        .reduced_motion(cx.is_reduced_motion())
        .build(&k);
    new_project::dialog(s, &k, &mut layer);
    rune_kit::root(split, layer)
}

fn page(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    // Stays in place while a tab is scrolled.
    let mut top = col().w_full().max_w(WIDTH).px(24.0).pt(24.0).gap(18.0);
    if let Some(error) = &s.error {
        top = top.child(paragraph(error, k.c.danger.fg, k).key("error"));
    }
    if s.ideas_shown {
        return ideas::page(s, top, k);
    }
    if let Some(config) = s.config().filter(|_| s.welcome) {
        return welcome::page(s, config, top, k, layer);
    }
    match s.project() {
        Some(facts) => project_page(s, facts, top, k),
        // The error says why there is none.
        None if s.error.is_some() => top,
        None => top.child(no_project(s, k)),
    }
}

/// Says why no project is shown.
fn no_project(s: &App, k: &Kit) -> El {
    let note = match s.projects {
        None => "Reading your projects…",
        Some(_) => "No projects found. The settings (⌘,) say where Sidestack looks for them.",
    };
    paragraph(note, k.c.text_muted, k).key("note")
}

/// The tab that is chosen for a project, or one of its commits or pull requests. `top` is what stays above it.
fn project_page(s: &App, facts: &Facts, top: El, k: &Kit) -> El {
    let tab = s.shown_tab(facts);
    if let Some(opened) = s.commit.as_ref().filter(|_| s.shows_commit()) {
        return with_terminal(s, commit::page(s, top, opened, k), k);
    }
    if let Some(opened) = s.shown_pull() {
        return with_terminal(s, pulls::page::view(s, top, opened, k), k);
    }

    // Only an error is above a tab.
    let top = s.error.is_some().then_some(top);
    if tab == Tab::Terminal {
        let top = top.map(|top| top.pb(12.0));
        return col().key("terminal").w_full().h_full().children(top).child(terminal_view::view(s));
    }
    let content = fitted(tabs::content(s, facts, &tab, k).w_full(), &tab).padding(24.0);
    let content = k.scroll_bar(viewport(page_key(s, facts, &tab)).child(content));
    let content = col().key("tab").w_full().grow(1.0).min_h(0.0).child(content);
    with_terminal(s, col().w_full().h_full().children(top).child(content), k)
}

/// `page`, with the terminal beside it when that is open.
fn with_terminal(s: &App, page: El, k: &Kit) -> El {
    if s.split_is_open() { beside_terminal(s, page, k) } else { page }
}

/// Text as wide as it can be read well. A picture takes all the room there is.
fn fitted(content: El, tab: &Tab) -> El {
    if *tab == Tab::Map { content } else { content.max_w(WIDTH) }
}

/// `page` with the terminal in a split.
fn beside_terminal(s: &App, page: El, k: &Kit) -> El {
    let (least, terminal) = match s.split.side {
        Side::Below => ((160.0, 120.0), "terminal-below"),
        Side::Beside => ((300.0, 320.0), "terminal-beside"),
    };
    SplitPane::new(s.split.side.axis(), s.split.share(), page, terminal_view::view(s))
        .key(terminal)
        .min_sizes(least.0, least.1)
        .label("Resize the terminal")
        .on_change(|s: &mut App, share| s.split.set_share(share))
        .on_double_press(|s: &mut App| s.split.halve())
        .build(k)
}
