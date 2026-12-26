//! What the window shows until the user has said where their projects are.

use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, Kit};
use sidestack_core::Config;

use crate::settings;
use crate::state::App;
use crate::view::{WIDTH, paragraph, section, viewport};

const ABOUT: &str = "Sidestack shows where each of your projects stands: its current state, what happened last and \
                     what's next. It works that out from git, documents and the sessions of your coding agents, \
                     so you don't have to keep notes. First, choose the folders your projects are in.";

pub fn page(s: &App, config: &Config, top: El, k: &Kit, layer: &mut Vec<El>) -> El {
    let done = Button::new("Show my projects")
        .variant(ButtonVariant::Contrast)
        .disabled(config.has_no_places())
        .on_press(App::finish_welcome)
        .build(k)
        .key("finish-welcome");
    let mut body = col().w_full().max_w(WIDTH).padding(24.0).gap(26.0);
    body = body.child(section("Welcome to Sidestack", vec![paragraph(ABOUT, k.c.text_base, k)], k));
    if !s.missing.is_empty() {
        let missing = s.missing.iter().map(|what| paragraph(what, k.c.warning.fg, k)).collect();
        body = body.child(section("Missing on this computer", missing, k).key("missing"));
    }
    if let Some(problem) = &s.settings_problem {
        body = body.child(paragraph(problem, k.c.danger.fg, k).key("settings-problem"));
    }
    body = body
        .child(settings::folders(s, config, k))
        .children(s.checking.is_known().then(|| settings::commits(s, s.checking.is_wanted(), k)))
        .child(settings::readmes(s, config, k, layer))
        .child(row().child(done));
    let content =
        col().w_full().grow(1.0).min_h(0.0).child(k.scroll_bar(viewport("page/welcome".into()).child(body)));
    col().key("welcome").w_full().h_full().child(top).child(content)
}
