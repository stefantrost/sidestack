//! The settings window. Every change is saved at once.

use std::path::Path;

use rune::login_item::LoginItemStatus;
use rune::{Cx, El, FileDialogOptions, ScrollSpec, SharedWindowSpec, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Kit, Select, SelectAppearance, SelectOption, Switch};
use rune_notify::Permission;
use serde_json::{Value, json};
use sidestack_core::Status;
use sidestack_core::config::{Approvals, Config, Day, Llm, Provider};
use sidestack_core::describe::pulls as words;
use sidestack_core::gate::MAX_LINES;

use crate::state::App;

pub const DAY: &str = "reminder-day";
pub const TIME: &str = "reminder-time";
pub const WRITER: &str = "writer";
pub const APPROVALS: &str = "agent-approvals";

const CLAUDE: &str = "claude";
const LOCAL: &str = "local";
const NOBODY: &str = "nobody";
const CLAUDE_MODEL: &str = "claude-sonnet-5-6";

/// Shows them, for a button or a menu.
pub fn show(s: &mut App) {
    let window = SharedWindowSpec::new("settings", "Sidestack Settings", (520.0, 640.0), view);
    s.show_settings(window.min_size((460.0, 420.0)));
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let mut layer = Vec::new();
    let mut body = col().w_full().padding(24.0).gap(26.0);
    if let Some(problem) = &s.settings_problem {
        body = body.child(note(problem, &k).color(k.c.danger.fg).key("settings-problem"));
    }
    body = match s.config() {
        Some(config) => body
            .child(reminder(s, config, &k, &mut layer))
            .child(general(s, &k))
            .children(s.checking.is_on().map(|on| commits(s, on, &k)))
            .child(security(config, &k))
            .child(github(s, config, &k, &mut layer))
            .child(readmes(s, config, &k, &mut layer))
            .child(folders(s, config, &k)),
        None => body.child(note("The settings can't be read.", &k)),
    };
    let viewport =
        col().key("settings").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).child(body);
    rune_kit::root(col().w_full().h_full().fill(k.c.bg_base).child(k.scroll_bar(viewport)), layer)
}

fn reminder(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let on = config.reminder.enabled;
    let toggle = Switch::new(on).label("Weekly reminder").hide_label().key("reminder").on_toggle(
        move |s: &mut App| {
            s.change_settings(json!({"reminder": {"enabled": !on}}));
        },
    );
    let section = section("Weekly reminder", k)
        .child(line("Remind me of projects left hanging", toggle.build(k), k))
        .child(note("Names up to three with unfinished work that you haven't touched for a week.", k));
    if !on {
        return section;
    }
    let problem = notification_problem(s).map(|problem| note(problem, k).color(k.c.warning.fg));
    let answer = s.reminder_answer.as_ref().map(|answer| note(answer, k).key("reminder-answer"));
    section
        .child(line("When", day_and_time(s, config, k, layer), k))
        .children(problem)
        .children(answer)
        .child(notification_buttons(s, k))
}

/// The fields for when the reminder comes.
fn day_and_time(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let reminder = config.reminder;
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
    row().gap(8.0).child(day.build(k, layer)).child(time.build(k, layer))
}

/// Why no reminder can be shown.
fn notification_problem(s: &App) -> Option<&'static str> {
    match s.notifications {
        Some(Permission::Denied) => Some("Notifications from Sidestack are turned off in System Settings."),
        Some(Permission::Unavailable) => Some("Reminders only work in the installed app."),
        _ => None,
    }
}

/// To try a reminder, or to allow them.
fn notification_buttons(s: &App, k: &Kit) -> El {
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
    buttons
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

/// Whether git checks the code before each commit. `on` is how the switch stands.
pub fn commits(s: &App, on: bool, k: &Kit) -> El {
    let section = section("Commits", k);
    let checking = &s.checking;
    let too_old = checking.too_old().map(|old| note(&old, k).color(k.c.warning.fg).key("git-too-old"));
    if !checking.is_possible() {
        return section.children(too_old);
    }
    let about = format!(
        "Git then refuses a commit that adds a function with more than {MAX_LINES} lines or one that is hard to \
         follow, or makes an old one worse. The same goes for modules that need each other, for rules in AGENTS.md, \
         and for keys and tokens. It is a hook in your own git config. Nothing is written to your projects."
    );
    let toggle = Switch::new(on).label("Check the code before each commit").hide_label().key("check-commits");
    let toggle = toggle.on_toggle(App::toggle_commit_check);
    let problem = checking.problem.as_ref().map(|problem| note(problem, k).color(k.c.danger.fg));
    section
        .child(line("Check the code before each commit", toggle.build(k), k))
        .child(note(&about, k))
        .children(too_old)
        .children(problem.map(|problem| problem.key("commits-problem")))
}

fn security(config: &Config, k: &Kit) -> El {
    let switch = |label: &str, key: &'static str, name: &'static str, on: bool| {
        let toggle = Switch::new(on).label(label).hide_label().key(key);
        let toggle = toggle.on_toggle(move |s: &mut App| s.change_settings(json!({name: !on})));
        line(label, toggle.build(k), k)
    };
    let holes = "For the Security tab, Sidestack then downloads public lists about the languages of your projects, once a \
                 day at most. Which packages they have isn't told.";
    let licenses = "For the list of all packages. They are in ~/.cargo and ~/go, outside of your project folders. Sidestack \
                    opens nothing else in them.";
    section("Security", k)
        .child(switch("Look up known holes in packages", "known-holes", "known_holes", config.known_holes))
        .child(note(holes, k))
        .child(switch(
            "Read the licenses of Rust and Go packages",
            "package-folders",
            "package_folders",
            config.package_folders,
        ))
        .child(note(licenses, k))
}

/// The connection, with the way to end it. It begins in the PRs tab.
fn github(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let section = section("GitHub", k);
    let problem = s.github.problem.as_ref().map(|problem| note(problem, k).color(k.c.danger.fg));
    let Some(connection) = &s.github.connection else {
        let about = "Not connected. The PRs tab of a project on GitHub does that, to show its pull requests.";
        return section.child(note(about, k)).children(problem);
    };
    let who = connection.user.as_ref().map_or("Signed out".into(), |user| format!("Connected as {user}"));
    let settings = connection.settings.clone();
    let open = Button::new("Open the app on GitHub").variant(ButtonVariant::Outline);
    let open = open.on_press(move |s: &mut App| s.browse_to(settings.clone())).build(k).key("github-app");
    let about = format!(
        "Sidestack reads pull requests with your app {}. Disconnecting deletes your login on this computer. The app itself stays \
         on GitHub until you delete it there, on its page under Advanced.",
        connection.app
    );
    section
        .child(line(&who, button("Disconnect", App::disconnect_github, k).key("disconnect-github"), k))
        .child(note(&about, k))
        .children(problem)
        .child(row().child(open))
        .children(approvals(s, config.agent_approvals, &connection.app, k, layer))
}

/// Whether agents may approve pull requests, and what that means.
fn approvals(s: &App, chosen: Approvals, app: &str, k: &Kit, layer: &mut Vec<El>) -> [El; 2] {
    let options = vec![
        SelectOption::new("never", "Never"),
        SelectOption::new("app", "As your app"),
        SelectOption::new("user", "In your name"),
    ];
    let (current, color) = match chosen {
        Approvals::Never => ("never", k.c.text_muted),
        Approvals::App => ("app", k.c.text_muted),
        Approvals::User => ("user", k.c.warning.fg),
    };
    let choice = select(s, APPROVALS, "Agents approve", options, current, 160.0, |s, id| {
        s.change_settings(json!({"agent_approvals": id}));
    });
    let about = note(&words::approvals(chosen, app), k).color(color).key("about-approvals");
    [line("Agents approve pull requests", choice.build(k, layer), k), about]
}

pub fn readmes(s: &App, config: &Config, k: &Kit, layer: &mut Vec<El>) -> El {
    let llm = &config.llm;
    // The model in use, or the one a switch would bring.
    let claude_model = if llm.provider == Provider::ClaudeCode { &llm.model } else { CLAUDE_MODEL };
    let options = vec![
        SelectOption::new(CLAUDE, format!("Claude ({claude_model})")),
        SelectOption::new(LOCAL, "Local model"),
        SelectOption::new(NOBODY, "Nobody"),
    ];
    let (current, about) = current_writer(s, llm);
    let writer = select(s, WRITER, "READMEs by", options, current, 240.0, |s, id| {
        s.change_settings(writer_changes(id));
    });
    section("Missing READMEs", k).child(line("Written by", writer.build(k, layer), k)).child(note(&about, k))
}

/// The option for who writes READMEs now, and what that means for the user.
fn current_writer(s: &App, llm: &Llm) -> (&'static str, String) {
    match llm.provider {
        Provider::ClaudeCode => (
            CLAUDE,
            "When you ask for a README, the names of the project's files, how each one starts, and its commit \
             messages go to Anthropic. It uses your Claude Code login."
                .to_owned(),
        ),
        Provider::Openai => (
            LOCAL,
            format!(
                "{} at {}. To use another one, change {}. Nothing leaves this computer unless that file \
                 allows it.",
                llm.model,
                llm.base_url,
                s.config_file()
            ),
        ),
        Provider::Nobody => (
            NOBODY,
            "Claude or a model on this computer can write a README for a project that has none, when you ask \
             for it."
                .to_owned(),
        ),
    }
}

fn writer_changes(writer: &str) -> Value {
    // Permission to send data doesn't carry over from Claude to the others.
    match writer {
        CLAUDE => json!({"llm": {"provider": "claude-code", "model": CLAUDE_MODEL, "allow_remote": true}}),
        LOCAL => json!({"llm": {"provider": "openai", "model": null, "allow_remote": null}}),
        _ => json!({"llm": {"provider": null, "model": null, "allow_remote": null}}),
    }
}

pub fn folders(s: &App, config: &Config, k: &Kit) -> El {
    let about = "Sidestack only reads what is in these folders, agent sessions from there, and what you allow above. Removing one \
                 changes nothing in it.";
    let mut section = section("Projects", k).child(note(about, k));
    for folder in &config.folders {
        let count = projects_in(s, &s.expand(folder));
        let count = if count == 1 { "1 project".into() } else { format!("{count} projects") };
        section = section.child(place(s, folder, &format!("Each folder in it is a project: {count}"), k));
    }
    for project in &config.projects {
        section = section.child(place(s, project, "One project", k));
    }
    let add = |label: &str, key: &'static str, message: &'static str, projects: bool| {
        let press = move |_: &mut App, tx: &mut Tx| {
            let options = FileDialogOptions::new().message(message).confirm_label("Add");
            tx.open_folders(options, move |s: &mut App, picked, _| match picked {
                Ok(Some(paths)) => s.add_folders(&paths, projects),
                Ok(None) => {}
                Err(e) => s.settings_problem = Some(format!("Can't choose a folder: {}", e.0)),
            });
        };
        Button::new(label).variant(ButtonVariant::Outline).on_press(press).build(k).key(key)
    };
    let folder =
        add("Add folder with projects…", "add-folder", "Each folder in it will be a project.", false);
    let project = add("Add one project…", "add-project", "The folder itself will be a project.", true);
    section.child(row().gap(8.0).child(folder).child(project))
}

fn projects_in(s: &App, folder: &Path) -> usize {
    let all = s.projects.iter().flatten();
    all.filter(|f| f.status != Status::Gone && f.project.path.parent() == Some(folder)).count()
}

/// A folder from the config, with the way to remove it.
fn place(s: &App, folder: &str, about: &str, k: &Kit) -> El {
    let about = if s.expand(folder).is_dir() { about } else { "This folder doesn't exist." };
    let name = text(folder.to_owned()).font(k.ty.ui).color(k.c.text_base).wrap();
    let name = col().gap(2.0).grow(1.0).min_w(0.0).child(name).child(note(about, k));
    let remove = {
        let gone = folder.to_owned();
        Button::new("Remove")
            .variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut App| s.remove_folder(&gone))
            .build(k)
            .key(format!("remove-{folder}"))
    };
    row().w_full().items_center().gap(16.0).child(name).child(remove)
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
