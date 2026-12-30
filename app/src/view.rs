//! What the pages are made of. The window that they are in is in [`crate::window`].

use rune::{Color, El, Icon, ScrollSpec, col, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Markdown, MissingImage, Spinner, watch_scroll_viewport,
};
use sidestack_core::Facts;

use crate::state::{App, Tab, can_follow};

/// Lines longer than this are hard to read.
pub const WIDTH: f32 = 760.0;
/// Key of the lists of tickets or ideas. The page they scroll with has to know it.
pub const LISTS: &str = "tickets";

pub static BIN: Icon = Icon {
    name: "bin",
    view: 16.0,
    body: r#"<path d="M3 4.5H13M6.25 4.5V3H9.75V4.5M4.25 4.5L4.75 13H11.25L11.75 4.5M6.75 7V10.5M9.25 7V10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub fn button(label: &str, variant: ButtonVariant, press: fn(&mut App), k: &Kit) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Regular).on_press(press).build(k)
}

/// Key of what scrolls. By project and tab, so that each one starts at the top, like the details of a
/// session and each picture of the code, flow and trace.
pub fn page_key(s: &App, facts: &Facts, tab: &Tab) -> String {
    let project = facts.project.key();
    if let Some(details) = s.details.as_ref().filter(|_| *tab == Tab::History) {
        return format!("page/{project}/{}", details.headline);
    }
    if let Some(page) = s.insights.as_ref().filter(|_| *tab == Tab::Map) {
        return format!("page/{project}/map/{}", page.map.key());
    }
    format!("page/{project}/{}", tab.id())
}

/// Scrolls also when a ticket is dragged to its edge.
pub fn viewport(key: String) -> El {
    let page = col().key(key).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false });
    watch_scroll_viewport(page, LISTS)
}

pub fn section(title: &str, content: Vec<El>, k: &Kit) -> El {
    let title = text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    col().w_full().gap(8.0).child(title).children(content)
}

/// What was read of `what`, or a note until it was, or when it can't be.
pub fn reading<T>(read: &Option<Result<T, String>>, what: &str, k: &Kit, show: impl FnOnce(&T) -> El) -> El {
    match read {
        Some(Ok(read)) => show(read),
        Some(Err(why)) => paragraph(&format!("Can't read {what}: {why}"), k.c.danger.fg, k),
        None => {
            let note = paragraph(&format!("Reading {what}…"), k.c.text_muted, k);
            row().items_center().gap(10.0).child(Spinner::new().build(k)).child(note)
        }
    }
}

/// The text of a file, or a part of it. `path` is the file's in the project.
pub fn document(text: &str, path: &str, k: &Kit) -> El {
    // Data for other programs above the text would be drawn as one big heading.
    let front = text.strip_prefix("---\n").and_then(|rest| rest.split_once("\n---\n"));
    let front = front.filter(|(data, _)| data.lines().next().is_some_and(|line| line.contains(':')));
    let text = front.map_or(text, |(_, text)| text);
    markdown(text, path).missing_image(MissingImage::AltText).build(k)
}

/// Text with links to click. Those to files start at `doc`, a document by its path in the project.
fn markdown(text: &str, doc: &str) -> Markdown {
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

/// What went wrong last, if anything did.
pub fn problem(s: &App, k: &Kit) -> Option<El> {
    s.error.as_ref().map(|error| paragraph(error, k.c.danger.fg, k).key("error"))
}

pub fn small(line: &str, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.small).color(k.c.text_faint).wrap()
}
