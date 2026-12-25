use rune::{Color, Cx, El, ScrollSpec, col, text};
use rune_kit::shell::{SidebarToggle, SplitPane, SplitView};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Markdown, watch_scroll_viewport};
use sidestack_core::Facts;

use crate::split::Side;
use crate::state::{App, can_follow};
use crate::tabs::{self, Tab};
use crate::{commit, ideas, new_project, sidebar, terminal, tickets, top_bar, welcome};

/// Lines longer than this are hard to read.
pub const WIDTH: f32 = 760.0;

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    // Both are brought up to date in `poll`.
    if s.dark.replace(cx.system_dark()) != cx.system_dark() || s.menu_is_outdated() {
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

pub fn button(label: &str, variant: ButtonVariant, press: fn(&mut App), k: &Kit) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Regular).on_press(press).build(k)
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
    let Some(facts) = s.project() else {
        if s.error.is_none() {
            let note = match s.projects {
                None => "Reading your projects…",
                Some(_) => "No projects found. The settings (⌘,) say where Sidestack looks for them.",
            };
            top = top.child(paragraph(note, k.c.text_muted, k).key("note"));
        }
        return top;
    };
    let tab = tabs::shown(s, facts);
    if let Some(opened) = s.commit.as_ref().filter(|_| s.shows_commit()) {
        let page = commit::page(s, top, opened, k);
        return if s.split_is_open() { beside_terminal(s, page, k) } else { page };
    }

    // Only an error is above a tab.
    let top = s.error.is_some().then_some(top);
    if tab == Tab::Terminal {
        let top = top.map(|top| top.pb(12.0));
        return col().key("terminal").w_full().h_full().children(top).child(terminal::view(s));
    }
    let content = tabs::content(s, facts, &tab, k).w_full().max_w(WIDTH).padding(24.0);
    let content = k.scroll_bar(viewport(page_key(s, facts, &tab)).child(content));
    let content = col().key("tab").w_full().grow(1.0).min_h(0.0).child(content);
    let page = col().w_full().h_full().children(top).child(content);
    if s.split_is_open() { beside_terminal(s, page, k) } else { page }
}

/// `page` with the terminal in a split.
fn beside_terminal(s: &App, page: El, k: &Kit) -> El {
    let (least, terminal) = match s.split.side {
        Side::Below => ((160.0, 120.0), "terminal-below"),
        Side::Beside => ((300.0, 320.0), "terminal-beside"),
    };
    SplitPane::new(s.split.side.axis(), s.split.share(), page, terminal::view(s))
        .key(terminal)
        .min_sizes(least.0, least.1)
        .label("Resize the terminal")
        .on_change(|s: &mut App, share| s.split.set_share(share))
        .on_double_press(|s: &mut App| s.split.halve())
        .build(k)
}

/// Key of what scrolls. By project and tab, so that each one starts at the top, like the details of a
/// session.
pub fn page_key(s: &App, facts: &Facts, tab: &Tab) -> String {
    let project = facts.project.key();
    if let Some(details) = s.details.as_ref().filter(|_| *tab == Tab::History) {
        return format!("page/{project}/{}", details.headline);
    }
    format!("page/{project}/{}", tab.id())
}

/// Scrolls also when a ticket is dragged to its edge.
pub fn viewport(key: String) -> El {
    let page = col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    watch_scroll_viewport(page, tickets::LISTS)
}

pub fn section(title: &str, content: Vec<El>, k: &Kit) -> El {
    let title = text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    col().w_full().gap(8.0).child(title).children(content)
}

/// Text with links to click. Those to files start at `doc`, a document by its path in the project.
pub fn markdown(text: &str, doc: &str) -> Markdown {
    let path = doc.to_owned();
    Markdown::new(text)
        .selectable(true)
        .link_targets(can_follow)
        // The words of a link needn't say where it leads.
        .link_help(|link| Some(link.to_owned()))
        .on_link(move |s: &mut App, link| s.follow(&path, link))
        .on_link_key(doc)
}

pub fn paragraph(line: &str, color: Color, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.body).color(color).wrap().selectable(true)
}

pub fn small(line: &str, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.small).color(k.c.text_faint).wrap()
}
