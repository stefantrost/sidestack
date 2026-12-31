//! The PRs tab: the open pull requests of the project, or the way to connect GitHub. See decision 74.

mod effect;
mod merging;
pub mod page;
mod reviewing;
mod writing;

use rune::{El, col, row};
use rune_kit::{ButtonVariant, Kit, Link, LinkVariant, Spinner, Switch};
use sidestack_core::describe::{count, pulls as words};
use sidestack_core::github::Connection;
use sidestack_core::github::pulls::{Found, Summary};

use crate::state::{App, PullsPage};
use crate::view::{button, paragraph, reading, small};

pub fn view(s: &App, k: &Kit) -> El {
    if s.github.is_waiting() {
        return waiting(k);
    }
    match &s.github.connection {
        Some(connection) if connection.user.is_some() => {
            let nothing = PullsPage::default();
            let page = s.pulls.as_ref().unwrap_or(&nothing);
            reading(&page.list, "the pull requests", k, |found| self::found(s, found, connection, k))
        }
        Some(_) => question(s, "GitHub wants you to sign in again.", "Sign in", RENEW, None, k),
        None => question(s, words::CONNECT, "Connect GitHub…", words::STEPS, Some(pushing(s, k)), k),
    }
}

/// Whether the app gets the right to push. Changing that later is hard to find on GitHub.
fn pushing(s: &App, k: &Kit) -> El {
    let on = s.github.lets_push;
    let label = "Let agents push";
    let toggle = Switch::new(on).label(label).hide_label().key("lets-push");
    let toggle = toggle.on_toggle(|s: &mut App| s.github.lets_push = !s.github.lets_push).build(k);
    let line = row().items_center().gap(10.0).child(toggle).child(paragraph(label, k.c.text_base, k));
    col().w_full().gap(4.0).py(6.0).child(line).child(small(words::pushing(on), k))
}

const RENEW: &str = "Your browser opens GitHub. If it doesn't know the app anymore, disconnect GitHub in the settings (⌘,) and \
                     connect it anew.";

/// Asks the user to go to GitHub.
fn question(s: &App, why: &str, label: &str, about: &str, choice: Option<El>, k: &Kit) -> El {
    let problem = s.github.problem.as_ref().map(|problem| {
        paragraph(&format!("Can't connect GitHub: {problem}"), k.c.danger.fg, k).key("github-problem")
    });
    let connect = button(label, ButtonVariant::Outline, App::connect_github, k).key("connect-github");
    let why = paragraph(why, k.c.text_muted, k);
    let words = col().w_full().gap(10.0).children(problem).child(why).child(small(about, k));
    words.children(choice).child(row().child(connect))
}

fn waiting(k: &Kit) -> El {
    let note = paragraph("Go on in your browser. Sidestack waits for you…", k.c.text_muted, k);
    let note = row().items_center().gap(10.0).child(Spinner::new().build(k)).child(note);
    let stop = button("Cancel", ButtonVariant::Outline, App::stop_connecting, k).key("stop-connecting");
    col().w_full().gap(10.0).key("connecting").child(note).child(row().child(stop))
}

fn found(s: &App, found: &Found, connection: &Connection, k: &Kit) -> El {
    match found {
        Found::Hidden => hidden(connection, k),
        Found::Open { pulls, count } => {
            let conclusion = paragraph(&words::open(*count, pulls.len()), k.c.text_base, k);
            let rows = pulls.iter().map(|pull| row_of(s, pull, k));
            col().w_full().gap(18.0).child(conclusion).children(rows)
        }
    }
}

/// Says why there are none, with the way to change that.
fn hidden(connection: &Connection, k: &Kit) -> El {
    let why = format!(
        "GitHub doesn't show this repository to your app {}. Choose it there, then come back. An app only gets repositories of your \
         own account.",
        connection.app
    );
    let page = connection.repositories.clone();
    let choose = rune_kit::Button::new("Choose repositories…").variant(ButtonVariant::Outline);
    let choose = choose.on_press(move |s: &mut App| s.browse_to(page.clone())).build(k);
    let why = paragraph(&why, k.c.text_muted, k);
    col().w_full().gap(10.0).child(why).child(row().child(choose.key("choose-repositories")))
}

fn row_of(s: &App, pull: &Summary, k: &Kit) -> El {
    let key = format!("pull-{}", pull.number);
    let (opened, from) = (pull.clone(), key.clone());
    let title = Link::new(&pull.title)
        .variant(LinkVariant::Neutral)
        .font(k.ty.body)
        .wrap()
        .on_press(move |s: &mut App| s.show_pull(opened.clone(), from.clone()))
        .build(k);
    let standing = Some(words::standing(pull)).filter(|words| !words.is_empty());
    let unsent = s.unsent(pull.number);
    let unsent = (unsent > 0).then(|| format!("{} not sent yet", count(unsent, "comment")));
    let about = [Some(words::about(pull, s.now)), standing, unsent];
    let about = about.into_iter().flatten().map(|line| small(&line, k));
    col().w_full().items_start().gap(2.0).child(title.key(key)).children(about)
}
