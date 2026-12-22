//! The settings window. Every change is saved at once.

use rune::login_item::LoginItemStatus;
use rune::{Cx, El, SharedWindowSpec, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Kit, Select, SelectAppearance, SelectOption, Switch};
use rune_notify::Permission;
use serde_json::{Value, json};
use sidestack_core::config::{Config, Day, Provider};

use crate::state::App;

pub const DAY: &str = "reminder-day";
pub const TIME: &str = "reminder-time";
pub const WRITER: &str = "writer";

const CLAUDE: &str = "claude";
const LOCAL: &str = "local";
const CLAUDE_MODEL: &str = "claude-sonnet-5-6";

pub fn window() -> SharedWindowSpec<App> {
    SharedWindowSpec::new("settings", "Sidestack Settings", (520.0, 560.0), view).min_size((460.0, 420.0))
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let mut layer = Vec::new();
    let mut body = col().w_full().h_full().padding(24.0).gap(26.0).fill(k.c.bg_base);
    if let Some(problem) = &s.settings_problem {
        body = body.child(note(problem, &k).color(k.c.danger.fg).key("settings-problem"));
    }
    body = match s.config() {
        Some(config) => body
            .child(reminder(s, config, &k, &mut layer))
            .child(general(s, &k))
            .child(summaries(s, config, &k, &mut layer))
            .child(folders(s, config, &k)),
        None => body.child(note("The settings can't be read.", &k)),
    };
    rune_kit::root(body, layer)
}

fn reminder(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let reminder = config.reminder;
    let on = reminder.enabled;
    let days: Vec<SelectOption> = Day::ALL.map(|d| SelectOption::new(day_id(d), d.label())).into();
    let mut times: Vec<String> = (0..24).map(|hour| format!("{hour:02}:00")).collect();
    // The config file may name any minute.
    let time = reminder.time_label();
    if let Err(at) = times.binary_search(&time) {
        times.insert(at, time.clone());
    }
    let times: Vec<SelectOption> = times.into_iter().map(|t| SelectOption::new(t.clone(), t)).collect();
    let day = select(s, DAY, "Day", days, &day_id(reminder.day), 130.0, |s, day| {
        s.change_settings(json!({"reminder": {"day": day}}));
    });
    let time = select(s, TIME, "Time", times, &time, 90.0, |s, time| {
        s.change_settings(json!({"reminder": {"time": time}}));
    });
    let toggle = Switch::new(on).label("Weekly reminder").hide_label().key("reminder").on_toggle(
        move |s: &mut App| {
            s.change_settings(json!({"reminder": {"enabled": !on}}));
        },
    );
    let mut section = section("Weekly reminder", k)
        .child(line("Remind me of projects left hanging", toggle.build(k), k))
        .child(note("Names up to three with unfinished work that you haven't touched for a week.", k));
    if on {
        let when = row().gap(8.0).child(day.build(k, layer)).child(time.build(k, layer));
        section = section.child(line("When", when, k));
        let problem = match s.notifications {
            Some(Permission::Denied) => {
                Some("Notifications from Sidestack are turned off in System Settings.")
            }
            Some(Permission::Unavailable) => Some("Reminders only work in the installed app."),
            _ => None,
        };
        let mut buttons = row().gap(8.0);
        if s.can_notify() {
            buttons = buttons.child(button("Show one now", App::remind_now, k).key("remind-now"));
        }
        if s.notifications == Some(Permission::Denied) {
            let open = |_: &mut App| {
                // Nothing more to offer when even System Settings doesn't open.
                let _ = rune_notify::open_settings();
            };
            buttons = buttons.child(button("Open System Settings", open, k));
        }
        if let Some(problem) = problem {
            section = section.child(note(problem, k).color(k.c.warning.fg));
        }
        if let Some(answer) = &s.reminder_answer {
            section = section.child(note(answer, k).key("reminder-answer"));
        }
        section = section.child(buttons);
    }
    section
}

fn general(s: &App, k: &Kit) -> El {
    let section = section("General", k);
    if !s.can_start_at_login() {
        return section.child(note("Only the installed app can start at login.", k));
    }
    let on = s.login.is_some_and(LoginItemStatus::is_enabled);
    let toggle =
        Switch::new(on).label("Start at login").hide_label().key("login").on_toggle(App::toggle_login);
    section.child(line("Start at login", toggle.build(k), k))
}

fn summaries(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let llm = &config.llm;
    let claude = llm.provider == Provider::ClaudeCode;
    // The model in use, or the one a switch would bring.
    let claude_model = if claude { llm.model.as_str() } else { CLAUDE_MODEL };
    let options = vec![
        SelectOption::new(CLAUDE, format!("Claude ({claude_model})")),
        SelectOption::new(LOCAL, "Local model"),
    ];
    let writer =
        select(s, WRITER, "Summaries by", options, if claude { CLAUDE } else { LOCAL }, 240.0, |s, id| {
            s.change_settings(writer_changes(id == CLAUDE));
        });
    let about = if claude {
        "When you ask for a summary, session excerpts, commit messages, file names, plans and docs go to \
         Anthropic. It uses your Claude Code login."
            .to_owned()
    } else {
        format!(
            "{} at {}. Nothing leaves this computer unless the config file allows it.",
            llm.model, llm.base_url
        )
    };
    section("Summaries", k).child(line("Written by", writer.build(k, layer), k)).child(note(&about, k))
}

fn writer_changes(claude: bool) -> Value {
    if claude {
        json!({"llm": {"provider": "claude-code", "model": CLAUDE_MODEL, "allow_remote": true}})
    } else {
        // Back to the defaults for the local model. Permission to send data doesn't carry over.
        json!({"llm": {"provider": null, "model": null, "allow_remote": null}})
    }
}

fn folders(s: &App, config: &Config, k: &Kit) -> El {
    let places: Vec<String> = config.groups.iter().map(|g| format!("{}/{g}", config.root)).collect();
    let about =
        format!("Every folder in {} is a project. Change this in {}.", places.join(", "), s.config_path());
    section("Projects", k).child(note(&about, k).selectable(true))
}

fn day_id(day: Day) -> String {
    day.label().to_lowercase()
}

fn select(
    s: &App,
    key: &'static str,
    label: &str,
    options: Vec<SelectOption>,
    current: &str,
    width: f32,
    choose: fn(&mut App, &str),
) -> Select {
    Select::options(key, options)
        .label(label)
        .appearance(SelectAppearance::Field)
        .width(width)
        .current(Some(current))
        .open(s.open_select == Some(key))
        .on_toggle(move |s: &mut App| {
            s.open_select = if s.open_select == Some(key) { None } else { Some(key) };
        })
        .on_close(|s: &mut App| s.open_select = None)
        .on_choose(move |s: &mut App, id: &str, _: &mut Tx| {
            s.open_select = None;
            choose(s, id);
        })
}

fn button(label: &str, press: fn(&mut App), k: &Kit) -> El {
    Button::new(label).variant(ButtonVariant::Outline).on_press(press).build(k)
}

fn section(title: &str, k: &Kit) -> El {
    let title = text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base).role("heading");
    col().w_full().gap(10.0).child(title)
}

fn line(label: &str, control: El, k: &Kit) -> El {
    let label = text(label.to_owned()).font(k.ty.ui).color(k.c.text_base);
    row().w_full().items_center().justify_between().gap(16.0).child(label).child(control)
}

fn note(line: &str, k: &Kit) -> El {
    text(line.to_owned()).font(k.ty.small).color(k.c.text_muted).wrap()
}
