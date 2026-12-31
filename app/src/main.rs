mod branches;
mod changes;
mod commit;
mod details;
mod history;
mod ideas;
mod insights;
mod map;
mod menu;
mod new_project;
mod outside;
mod placement;
mod pulls;
mod security;
mod settings;
mod sidebar;
mod split;
mod state;
mod tabs;
mod terminal;
mod terminal_view;
mod tickets;
mod top_bar;
mod tray;
mod view;
mod welcome;
mod window;

use rune::{AppSpec, Chrome, Ime, KeyEvent, Tx};
use rune_kit::shell;
use sidestack_core::Sidestack;

use outside::Outside;
use state::{App, News, Offers};

fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    if shell::is_sidebar_toggle(ev) {
        s.sidebar.toggle();
    } else if ev.is_command('r') {
        s.refresh();
    } else if ev.is_command('j') {
        s.toggle_split(s.split.side);
    } else {
        return false;
    }
    true
}

/// [`App::poll`], and what shows the state outside of the window.
fn poll(s: &mut App, time: f64, tx: &mut Tx) -> bool {
    let changed = s.poll(time, tx);
    menu::update(s);
    if changed {
        tray::update(s);
    }
    changed
}

/// The window with its keys and its menu bar.
fn main_window(state: App) -> rune::App<App> {
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 17.0)), drag_regions: true };
    let spec = AppSpec {
        setup: Some(App::start),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Sidestack", (1040.0, 680.0), || unreachable!("started with a state"), window::view)
    };
    let app = spec.with_state(state).chrome(chrome);
    menu::items(&Offers::default()).into_iter().fold(app, |app, item| app.menu_item(item))
}

fn app(state: App) -> rune::App<App> {
    let outbox = state.outbox();
    let placement = state.placement;
    let app = main_window(state)
        // The icon in the top bar stays when the window is closed.
        .keep_running()
        .release_gpu_when_closed()
        .on_placement(|s, placement, _| {
            s.placement = Some(placement);
            false
        })
        // Before what has the focus: a button that was clicked would react to a space.
        .on_key_capture(App::terminal_key)
        .on_ime(|s, ime, _| matches!(ime, Ime::Commit(text) if s.terminal_text(text)))
        .on_quit(|s, _| s.quit())
        .on_window_focus(move |event| {
            if event.focused() {
                // This one can't wake the window, but the focus change itself draws the next frame.
                outbox.send(News::Focused);
            }
        });
    match placement {
        Some(placement) => app.window_placement(placement),
        None => app,
    }
}

fn main() {
    let sidestack = Sidestack::load().map(|mut sidestack| {
        sidestack.config.llm.login_shell = true;
        sidestack
    });
    // Debug builds can draw the window to a file. That needs no icon and must not send reminders.
    let drawing = std::env::args().any(|arg| arg == "--snap");
    let outside = Outside::real();
    let app = app(App::new(sidestack, if drawing { Outside { notify: None, ..outside } } else { outside }));
    let handle = app.handle();
    app.handle().update(|s, _| s.control(handle));
    if !drawing {
        let clicked = app.handle();
        rune_notify::on_click(move |click| {
            if let Some(key) = click.get(outside::PROJECT).map(str::to_owned) {
                clicked.update(|s, _| s.select(key));
            }
            clicked.open();
        });
        match tray::new(app.handle()) {
            Ok(icon) => app.handle().update(|s, _| {
                s.attach(icon);
                tray::update(s);
            }),
            Err(e) => eprintln!("sidestack: no icon in the top bar: {e}"),
        }
    }
    app.run();
}

#[cfg(all(test, unix))]
#[path = "../../crates/core/tests/hub/mod.rs"]
mod hub;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use std::{fs, thread};

    use anyhow::Result;
    use rune::{Env, GesturePhase, Key, MenuItem, Mods, Runtime, TrayItem, WheelEvent};
    use serde_json::{Value, json};
    use sidestack_core::config::{Approvals, Day, Provider};
    use sidestack_core::git::Commit;
    use sidestack_core::github::{Connection, Site};
    use sidestack_core::security::download::Sources;
    use sidestack_core::tools::Tool;
    use sidestack_core::turns::State;
    use sidestack_core::{Agent, Config};
    use state::Tab;
    use tempfile::TempDir;
    use terminal::Screen;

    /// What the windows of all tests opened: session, folder and command.
    static OPENED: Mutex<Vec<(String, PathBuf, Option<String>)>> = Mutex::new(Vec::new());

    /// Notes what was opened, under a session of its own.
    fn record(dir: &Path, command: Option<&str>) -> Result<String> {
        let mut all = OPENED.lock().unwrap();
        let session = format!("session {}", all.len());
        all.push((session.clone(), dir.to_owned(), command.map(str::to_owned)));
        Ok(session)
    }

    /// An agent runs in alpha while the data folder has a file `agent`.
    const RECORD: Outside = Outside {
        tools: || vec![Tool::Omp, Tool::Hermes],
        missing: Vec::new,
        command: || Ok("/bin/echo".into()),
        open: |_, dir, command| record(dir, command),
        // The user's own tmux stays out of this.
        attach: |_| vec!["/bin/cat".into()],
        agents: |sidestack| {
            let agent = Agent {
                project: "playground/alpha".into(),
                tool: Tool::Claude,
                state: State::Waiting,
                since: None,
                cwd: sidestack.data().into(),
                pid: 7,
                tty: "ttys007".into(),
            };
            Ok(sidestack.data().join("agent").exists().then_some(agent).into_iter().collect())
        },
        go_to: |agent| record(&agent.cwd, Some("go to")),
        programs: Vec::new,
        browse: |_| Ok(()),
        notify: None,
    };

    struct Window {
        home: TempDir,
        rt: Runtime<App>,
    }

    impl Window {
        /// A window on two projects, whose missing README comes from the shell script `claude`.
        fn open(claude: &str, outside: Outside) -> Window {
            Window::with(outside, claude, (1040.0, 680.0), app)
        }

        fn with(
            outside: Outside,
            claude: &str,
            size: (f32, f32),
            app: impl Fn(App) -> rune::App<App>,
        ) -> Window {
            let home = tempfile::tempdir().unwrap();
            let write = |path: &str, text: &str| {
                let file = home.path().join(path);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, text).unwrap();
                file
            };
            write("Projects/personal/zeta/README.md", "# Zeta");
            write("Projects/playground/alpha/TODO.md", "- [ ] ship it");
            let command = write("claude", &format!("#!/bin/sh\ncat > /dev/null\n{claude}\n"));
            fs::set_permissions(&command, fs::Permissions::from_mode(0o755)).unwrap();
            let llm = json!({"provider": "claude-code", "command": command, "allow_remote": true});
            let folders = ["~/Projects/personal", "~/Projects/playground"];
            let config = json!({"folders": folders, "llm": llm}).to_string();
            let config = Config::load(&write(".config/sidestack/config.json", &config)).unwrap();
            let mut sidestack = Sidestack::new(config, home.path().into(), home.path().join("data"));
            // Nobody answers there.
            let nowhere = || "http://127.0.0.1:9".to_owned();
            sidestack.sources = Sources { holes: nowhere(), exploited: nowhere(), likelihoods: nowhere() };
            sidestack.site = Site::at(&nowhere());
            let env = Env { system_dark: true, scale: 2.0 };
            let rt = app(App::new(Ok(sidestack), outside)).headless_runtime(size, env);
            let mut window = Window { home, rt };
            window.until("the first scan", |s| s.projects.is_some());
            window
        }

        /// A window on alpha, whose terminal shows the shell script `program` in place of tmux.
        fn with_program(program: &str) -> Window {
            let programs = || vec![("playground/alpha".into(), "%1 sh".into())];
            let mut window = Window::open(REPLY, Outside { programs, ..RECORD });
            window.click("playground/alpha");
            window.until("the session", |s| s.session().is_some());
            let command = ["/bin/sh", "-c", program].map(String::from);
            let (home, size) = (window.home.path().to_owned(), Screen::fitting(400.0, 300.0));
            let screen = Screen::run(&command, "playground/alpha", &home, size, true, Arc::new(|| {}));
            window.rt.state.screen = Some(screen.unwrap());
            window
        }

        /// Whether the terminal shows `text`. Its rows are only in the full tree.
        fn prints(&self, text: &str) -> bool {
            format!("{:?}", self.rt.accessibility_tree()).contains(text)
        }

        fn wait(&mut self, what: &str, done: impl Fn(&Window) -> bool) {
            let start = Instant::now();
            while !done(self) {
                assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}");
                self.rt.frame(1.0 / 60.0);
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
            let start = Instant::now();
            loop {
                self.rt.frame(1.0 / 60.0);
                if done(&self.rt.state) {
                    self.rt.frame(1.0 / 60.0);
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}");
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn click(&mut self, key: &str) {
            let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("{key} is not on screen"));
            self.rt.pointer_down(x, y);
            self.rt.pointer_up(x, y);
            self.rt.frame(1.0 / 60.0);
        }

        /// The items of the menu bar that can be chosen now, by id, with their titles.
        fn menu_bar(&self) -> Vec<(String, MenuItem<App>)> {
            fn add(items: &[MenuItem<App>], all: &mut Vec<(String, MenuItem<App>)>) {
                for item in items.iter().filter(|item| item.is_enabled()) {
                    match item.children() {
                        Some(children) => add(children, all),
                        None => all.push((item.item_id().to_owned(), item.clone())),
                    }
                }
            }
            let mut all = Vec::new();
            add(&menu::items(&self.rt.state.offers()), &mut all);
            all
        }

        /// The title of an item in the menu bar, when it can be chosen.
        fn offers(&self, id: &str) -> Option<String> {
            self.menu_bar().into_iter().find(|(item, _)| item == id).map(|(_, item)| item.title().to_owned())
        }

        fn pick(&mut self, id: &str) {
            let (_, item) = self.menu_bar().into_iter().find(|(item, _)| item == id).expect(id);
            self.rt.update(move |s, tx| assert!(item.invoke(s, tx)));
            self.rt.frame(1.0 / 60.0);
        }

        /// What this window opened, with folders below its home.
        fn opened(&self) -> Vec<(String, String, Option<String>)> {
            let all = OPENED.lock().unwrap();
            let here = all.iter().filter_map(|(session, dir, command)| {
                // Git names folders with links resolved.
                let home = self.home.path().canonicalize().unwrap();
                let dir = dir.strip_prefix(self.home.path()).or_else(|_| dir.strip_prefix(home)).ok()?;
                Some((session.clone(), dir.to_str()?.to_owned(), command.clone()))
            });
            here.collect()
        }

        /// `command` with the flag that gives an agent the rules for tickets.
        fn with_rules(&self, command: &str, flag: &str) -> Option<String> {
            Some(format!("{command} {flag} '{}'", self.home.path().join("data/ticket-rules.md").display()))
        }

        fn click_and_open(&mut self, key: &str) -> (String, Option<String>) {
            self.opens(key, |window| window.click(key))
        }

        fn pick_and_open(&mut self, id: &str) -> (String, Option<String>) {
            self.opens(id, |window| window.pick(id))
        }

        /// The folder and command that `act` opened, once the window shows them in its terminal.
        fn opens(&mut self, what: &str, act: impl FnOnce(&mut Window)) -> (String, Option<String>) {
            let before = self.opened().len();
            act(self);
            let start = Instant::now();
            while self.opened().len() == before {
                assert!(start.elapsed() < Duration::from_secs(20), "{what} opened nothing");
                thread::sleep(Duration::from_millis(5));
            }
            let (session, folder, command) = self.opened().pop().unwrap();
            self.until("its terminal", |s| s.screen.as_ref().is_some_and(|screen| screen.session == session));
            (folder, command)
        }

        /// Lets menus and fields appear or fade.
        fn settle(&mut self) {
            for _ in 0..60 {
                self.rt.frame(1.0 / 60.0);
            }
        }

        /// Clicks something that may be further down the page.
        fn scroll_and_click(&mut self, key: &str) {
            self.rt.update(|_, tx| tx.scroll_into_view(key));
            self.settle();
            self.click(key);
            self.settle();
        }

        fn choose(&mut self, menu: &str, item: &str) {
            self.click(&format!("{menu}-trigger"));
            self.settle();
            self.click(item);
            self.settle();
        }

        fn press(&mut self, key: Key) {
            self.rt.key(KeyEvent { key, mods: Mods::default() });
            self.settle();
        }

        fn write(&mut self, text: &str) {
            self.press(Key::Text(text.into()));
        }

        fn drag(&mut self, from: &str, to: &str) {
            let to = self.rt.find(to).unwrap();
            self.drag_to(from, to);
        }

        fn drag_to(&mut self, from: &str, (to_x, to_y): (f32, f32)) {
            let (x, y) = self.rt.find(from).unwrap();
            self.rt.pointer_down(x, y);
            for step in 1..=10 {
                let share = step as f32 / 10.0;
                self.rt.pointer_move(x + (to_x - x) * share, y + (to_y - y) * share);
                self.rt.frame(1.0 / 60.0);
            }
            self.rt.pointer_up(to_x, to_y);
            self.settle();
        }

        fn shows(&self, text: &str) -> bool {
            self.rt.accessibility_json().to_string().contains(text)
        }
    }

    const REPLY: &str = r##"printf '%s\n' '{"structured_output": {"readme": "# Alpha\n\nHalf done, see [more](TODO.md)."}}'"##;

    #[test]
    fn a_missing_readme_is_written_on_request() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("playground/alpha");
        window.click("tab-readme");
        assert!(window.shows("This project has no README yet.") && window.rt.find("doc").is_none());
        let choose = |window: &mut Window, provider: Value| {
            window.rt.update(|s, _| s.change_settings(json!({"llm": {"provider": provider}})));
            window.settle();
        };
        choose(&mut window, Value::Null);
        assert!(window.rt.find("write-readme").is_none() && window.rt.find("choose-llm").is_some());
        choose(&mut window, json!("claude-code"));
        window.click("write-readme");
        assert!(window.rt.find("writing").is_some());
        window.until("the README", |s| s.writing.is_empty());
        assert!(window.shows("Half done") && window.rt.find("write-readme").is_none());
        let file = window.home.path().join("Projects/playground/alpha/README.md");
        assert_eq!(fs::read_to_string(file).unwrap(), "# Alpha\n\nHalf done, see [more](TODO.md).\n");
        window.until("the last scan", |s| s.project().is_some_and(|facts| !facts.is_outdated()));
        assert!(window.shows("Half done"));
    }

    /// The window as it is before the user has said where their projects are.
    fn first_start() -> Window {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        fs::remove_file(home.join(".config/sidestack/config.json")).unwrap();
        let sidestack = Sidestack::new(Config::default(), home.clone(), home.join("data"));
        let outside = Outside { missing: || vec!["There is no tmux."], ..RECORD };
        let env = Env { system_dark: true, scale: 2.0 };
        window.rt = app(App::new(Ok(sidestack), outside)).headless_runtime((1040.0, 680.0), env);
        window.until("the first scan", |s| s.projects.is_some() && s.checking.is_known());
        window
    }

    /// Chooses the folder `personal` on the welcome page.
    fn choose_a_folder(window: &mut Window) {
        window.click("add-folder");
        let folder = window.home.path().join("Projects/personal");
        window.rt.resolve_file_dialog_files(Some(vec![folder])).unwrap();
        window.until("the project", |s| s.projects.as_ref().is_some_and(|p| p.len() == 1));
    }

    /// Whether the user's git config leads to the hook.
    fn has_hook(window: &Window) -> bool {
        let config = fs::read_to_string(window.home.path().join(".gitconfig")).unwrap_or_default();
        config.contains("path = ~/data/commit-check.gitconfig")
    }

    #[test]
    fn commits_are_checked_from_the_first_start_unless_the_user_declines() {
        for declines in [false, true] {
            let mut window = first_start();
            if !window.rt.state.checking.is_possible() {
                assert!(window.rt.find("git-too-old").is_some());
                return;
            }
            choose_a_folder(&mut window);
            if declines {
                window.click("check-commits");
            }
            assert!(!has_hook(&window), "it only begins with the way on");
            window.click("finish-welcome");
            if !declines {
                window.until("the hook", |s| s.checking.is_on() == Some(true));
            }
            window.settle();
            assert_eq!(has_hook(&window), !declines);
        }
    }

    #[test]
    fn the_settings_turn_the_check_of_commits_on_and_off() {
        let mut window = settings_window();
        window.until("the check", |s| s.checking.is_known());
        if !window.rt.state.checking.is_possible() {
            return;
        }
        assert!(!has_hook(&window), "nobody who has Sidestack already gets it without asking");
        window.click("check-commits");
        window.until("the hook", |s| s.checking.is_on() == Some(true));
        assert!(has_hook(&window));
        let folders = |window: &Window| {
            fs::read_to_string(window.home.path().join("data/commit-check.gitconfig")).unwrap()
        };
        assert!(folders(&window).contains("/Projects/playground/"));
        window.click("remove-~/Projects/playground");
        window.wait("the folder to go", |w| !folders(w).contains("/Projects/playground/"));
        assert!(folders(&window).contains("/Projects/personal/"));

        window.click("check-commits");
        window.until("no hook", |s| s.checking.is_on() == Some(false));
        assert!(!has_hook(&window));
        // A config that git can't write.
        fs::create_dir(window.home.path().join(".gitconfig.lock")).unwrap();
        window.click("check-commits");
        window.wait("the problem", |w| w.rt.find("commits-problem").is_some());
        assert!(window.shows("Can't have commits checked: can't change your git config: "));
        assert_eq!(window.rt.state.checking.is_on(), Some(false));
    }

    #[test]
    fn the_first_start_asks_where_the_projects_are() {
        let mut window = first_start();
        assert!(window.shows("Welcome to Sidestack") && window.shows("There is no tmux."));
        window.click("finish-welcome");
        assert!(window.rt.state.welcome, "there is nothing to go on with yet");

        choose_a_folder(&mut window);
        assert!(window.shows("Welcome to Sidestack"), "there may be another folder to add");
        window.click("finish-welcome");
        window.settle();
        assert_eq!(window.rt.state.selected.as_deref(), Some("personal/zeta"));
        assert!(!window.shows("Welcome to Sidestack"));
        window.wait("its insights, which one sees first", |w| w.shows("There is no code here"));
        assert_eq!(saved(&window), json!({"folders": ["~/Projects/personal"]}));

        window.rt.update(|s, _| s.remove_folder("~/Projects/personal"));
        window.settle();
        assert!(window.shows("Welcome to Sidestack"), "it is as on the first start");
    }

    #[test]
    fn links_in_documents_open() {
        static PAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let browse = |page: &str| {
            PAGES.lock().unwrap().push(page.to_owned());
            Ok(())
        };
        let mut window = Window::open(REPLY, Outside { browse, ..RECORD });
        let alpha = window.home.path().join("Projects/playground/alpha");
        fs::create_dir(alpha.join("docs")).unwrap();
        fs::write(alpha.join("docs/a guide.md"), "").unwrap();
        fs::write(alpha.join("AGENTS.md"), "Be nice.").unwrap();
        fs::write(alpha.join("TODO.md"), "Begin with [this](./README.md).").unwrap();
        let readme = "[page](https://a.dev), [rules](./AGENTS.md), [guide](docs/a%20guide.md#start), \
                      [gone](gone.md), [zeta](../../personal/zeta), [below](#below), [app](other:app)";
        fs::write(alpha.join("README.md"), readme).unwrap();
        window.rt.state.scan();
        window.click("playground/alpha");
        window.until("the documents", |s| s.project().is_some_and(|facts| facts.docs.len() == 2));
        window.click("tab-readme");

        assert!(window.shows("below") && window.rt.find("#below").is_none());
        assert!(window.rt.find("other:app").is_none(), "a document can't start another app");
        window.click("https://a.dev");
        window.until("the page", |_| *PAGES.lock().unwrap() == ["https://a.dev"]);
        window.click("gone.md");
        assert!(window.shows("Can't open gone.md: No such file"));
        window.click("../../personal/zeta");
        assert!(window.shows("outside of the project"));
        window.click("tab-plan");
        window.click("./README.md");
        assert!(window.rt.state.error.is_none() && window.rt.state.tab == Tab::Readme);
        for (link, file) in [("./AGENTS.md", "AGENTS.md"), ("docs/a%20guide.md#start", "docs/a guide.md")] {
            let opened = window.click_and_open(link);
            assert_eq!(opened, ("Projects/playground/alpha".into(), Some(format!("nvim -- '{file}'"))));
            window.click("tab-readme");
        }
    }

    #[test]
    fn the_top_bar_menu_lists_work_at_risk() {
        let mut window = Window::open(REPLY, RECORD);
        let labels = |s: &App| -> Vec<String> {
            let label = |item: TrayItem| match item {
                TrayItem::Action { label, .. } => Some(label),
                TrayItem::Check { label, checked, .. } => Some(format!("{label} {checked}")),
                _ => None,
            };
            tray::menu(s).into_iter().filter_map(label).collect()
        };
        window.until("the login item", |s| s.login.is_some());
        let mut shown = labels(&window.rt.state);
        shown[1..3].sort();
        assert_eq!(
            shown,
            [
                "Work that could get lost",
                "alpha: no git",
                "zeta: no git",
                "Open Sidestack",
                "Settings…",
                "Start at Login false",
                "Quit Sidestack"
            ]
        );

        for i in 0..5 {
            let dir = window.home.path().join(format!("Projects/personal/p{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("a"), "").unwrap();
        }
        window.rt.state.scan();
        window.until("the new projects", |s| s.projects.as_ref().is_some_and(|p| p.len() == 7));
        assert_eq!(labels(&window.rt.state)[6], "2 more in Sidestack");

        fs::remove_dir_all(window.home.path().join("Projects")).unwrap();
        window.rt.state.scan();
        window.until("the empty list", |s| s.projects.as_ref().is_some_and(Vec::is_empty));
        assert_eq!(labels(&window.rt.state)[0], "No work at risk in recent projects");
    }

    #[test]
    fn a_readme_that_was_not_written_says_why_and_can_be_retried() {
        let mut window =
            Window::open(r#"echo '{"is_error": true, "result": "Please log in"}'; exit 1"#, RECORD);
        window.click("playground/alpha");
        window.click("tab-readme");
        window.click("write-readme");
        window.until("the failure", |s| s.writing.is_empty());
        assert!(window.shows("Please log in") && window.rt.find("write-readme").is_some());
        window.click("personal/zeta");
        window.click("tab-readme");
        assert!(!window.shows("Please log in"));
    }

    #[test]
    fn a_shell_and_nvim_open_in_the_terminal_tab() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("personal/zeta");
        let zeta = || "Projects/personal/zeta".to_owned();
        assert_eq!(window.pick_and_open("open-terminal"), (zeta(), None));
        assert!(window.rt.state.tab == Tab::Terminal);
        assert_eq!(window.pick_and_open("edit"), (zeta(), Some("nvim .".into())));
        assert_eq!(window.offers("browse"), None, "without a remote there is no page");
        window.click("ideas");
        for item in ["resume", "new-omp", "open-terminal", "edit"] {
            assert_eq!(window.offers(item), None, "{item} needs a project");
        }
    }

    #[test]
    fn the_top_bar_tells_where_a_project_stands() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("personal/zeta");
        assert!(window.rt.find("no-git").is_some() && window.shows("Not under git."));
        assert!(window.rt.find("repository").is_none());

        let zeta = window.home.path().join("Projects/personal/zeta");
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let git = Command::new("git").args(identity).args(args).current_dir(&zeta).output().unwrap();
            assert!(git.status.success(), "git {args:?}");
        };
        git(&["init", "-qb", "main"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "First"]);
        window.rt.state.scan();
        window.until("the repository", |s| s.project().is_some_and(|facts| facts.git.is_some()));
        assert!(window.shows("On main, nothing uncommitted, no remote."));
        assert!(window.rt.find("no-remote").is_some() && window.rt.find("no-git").is_none());
        assert!(window.rt.find("changed").is_none(), "nothing to tell needs no icon");
        fs::write(zeta.join("a.txt"), "").unwrap();
        window.rt.state.scan();
        window.until("the change", |s| {
            s.project().is_some_and(|facts| facts.git.as_ref().is_some_and(|git| !git.changed.is_empty()))
        });
        assert!(window.rt.find("changed").is_some() && window.shows("1 changed file."));

        window.click("path");
        assert!(window.rt.state.path_copied.is_copied());
        window.click("playground/alpha");
        assert!(!window.rt.state.path_copied.is_copied(), "that was the other project's");

        fs::remove_dir_all(&zeta).unwrap();
        window.click("ideas");
        assert!(window.rt.find("path").is_none() && window.rt.find("tabs").is_none());
    }

    #[test]
    fn the_main_button_goes_to_an_agent_continues_a_session_or_starts_one() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("playground/alpha");
        let alpha = || "Projects/playground/alpha".to_owned();
        assert!(window.shows("Start omp") && window.rt.find("tab-history").is_none());
        let omp = (alpha(), window.with_rules("omp", "--append-system-prompt"));
        assert_eq!(window.click_and_open("resume"), omp);
        assert_eq!(window.pick_and_open("new-omp"), omp);
        let hermes = (alpha(), Some("hermes".into()));
        assert_eq!(window.pick_and_open("new-hermes"), hermes);

        let home = window.home.path().to_owned();
        let cwd = home.join("Projects/playground/alpha/sub");
        fs::create_dir_all(&cwd).unwrap();
        let folder: String = cwd.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let line = |role: &str| {
            json!({"type": role, "timestamp": "2026-01-01T10:00:00Z", "cwd": cwd,
                   "message": {"role": role, "content": "Plan the launch"}})
        };
        let transcript = home.join(format!(".claude/projects/{folder}/11aa-22.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(&transcript, format!("{}\n{}\n", line("user"), line("assistant"))).unwrap();
        window.rt.state.scan();
        window.until("the session", |s| s.project().is_some_and(|f| !f.sessions.is_empty()));
        assert!(window.shows("Continue in Claude Code") && window.shows("Last session: "));
        assert_eq!(window.offers("resume").as_deref(), Some("Continue in Claude Code"));
        let resume = window.with_rules("claude --resume 11aa-22", "--append-system-prompt-file");
        let resume = (alpha() + "/sub", resume);
        assert_eq!(window.click_and_open("resume"), resume);
        assert_eq!(window.pick_and_open("resume"), resume);

        fs::create_dir_all(home.join("data")).unwrap();
        fs::write(home.join("data/agent"), "").unwrap();
        window.rt.state.scan();
        window.until("the agent", |s| !s.agents.is_empty());
        assert!(window.shows("Go to Claude Code"));
        assert_eq!(window.offers("resume").as_deref(), Some("Go to Claude Code"));
        assert_eq!(window.click_and_open("resume"), ("data".into(), Some("go to".into())));
        // The agent runs in another folder, so the session isn't the one it has open.
        window.click("tab-history");
        assert_eq!(window.click_and_open("continue-11aa-22"), resume);
        let open =
            |s: &App| s.project().unwrap().sessions.iter().any(|session| s.agent_in(session).is_some());
        assert!(!open(&window.rt.state));
        window.rt.state.agents[0].cwd = cwd;
        window.click("tab-readme");
        window.click("tab-history");
        assert!(window.shows("open now") && open(&window.rt.state));
        assert!(window.rt.find("continue-11aa-22").is_none(), "that would open it twice");
        window.click("personal/zeta");
        assert!(window.shows("Start omp"), "the agent runs in another project");
    }

    #[test]
    fn the_headline_of_a_session_shows_what_was_said() {
        let mut window = Window::open(REPLY, RECORD);
        let cwd = window.home.path().join("Projects/playground/alpha");
        let folder: String = cwd.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let transcript = window.home.path().join(format!(".claude/projects/{folder}/11aa-22.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        let line = |role: &str, time: &str, text: &str| {
            json!({"type": role, "timestamp": format!("2026-01-01T{time}Z"), "cwd": cwd,
                   "aiTitle": "Launch", "message": {"role": role, "content": text}})
        };
        let answer = format!("Three steps.\n\n{}\n\nThe last word.", "Many words. ".repeat(40));
        let mut said = [line("user", "10:00:00", "Plan the launch"), line("assistant", "10:01:00", &answer)]
            .map(|line| format!("{line}\n"))
            .concat();
        fs::write(&transcript, &said).unwrap();
        window.click("playground/alpha");
        window.rt.state.scan();
        window.until("the session", |s| s.project().is_some_and(|f| !f.sessions.is_empty()));
        window.click("tab-history");
        assert!(window.shows("Launch") && !window.shows("Plan the launch"));

        let headline = "session-2026-01-01-11aa-22";
        window.click(headline);
        assert!(window.rt.find(headline).is_none(), "the list is gone");
        window.until("the session", |s| s.details.as_ref().is_some_and(|d| d.review.is_some()));
        assert!(window.shows("Finished · Claude Code") && window.rt.find("left").is_none());
        assert!(window.shows("Plan the launch") && window.shows("Three steps."), "nothing else came out");
        assert!(
            window.rt.find("messages").is_none() && window.rt.find("whole-2026-01-01T10:00:00Z").is_none()
        );
        window.scroll_and_click("conversation-trigger");
        assert!(!window.shows("The last word."), "a long answer only begins");
        window.scroll_and_click("whole-2026-01-01T10:00:00Z");
        assert!(window.shows("The last word.") && window.shows("Show less"));

        // It goes on while it is shown.
        for (role, time, text) in
            [("user", "10:05:00", "And the party?"), ("assistant", "10:06:00", "Ok. Where?")]
        {
            said += &format!("{}\n", line(role, time, text));
        }
        fs::write(&transcript, said).unwrap();
        window.rt.state.scan();
        window.wait("the open question", |w| w.shows("Waiting for you · Claude Code"));
        assert!(window.rt.find("left").is_some() && window.shows("1 more message"));
        assert!(window.shows("The last word."), "what was unfolded stays so");
        window.scroll_and_click("conversation-trigger");
        assert!(!window.shows("The last word.") && !window.shows("And the party?"));
        window.scroll_and_click("messages-trigger");
        assert!(window.shows("And the party?"));
        window.scroll_and_click("back-to-history");
        assert!(window.rt.find(headline).is_some() && !window.shows("Plan the launch"));

        window.click(headline);
        window.click("tab-history");
        assert!(window.rt.find(headline).is_some(), "the tab leads back to the list, too");
    }

    #[test]
    fn a_session_lists_its_tickets_and_commits_also_without_its_transcript() {
        let mut window = Window::open(REPLY, RECORD);
        let cwd = window.home.path().join("Projects/playground/alpha");
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(identity).args(args).current_dir(&cwd).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-b", "main"]);
        fs::write(cwd.join("long.txt"), "line\n".repeat(200)).unwrap();
        fs::write(cwd.join("short.txt"), "the end\n").unwrap();
        git(&["add", "long.txt", "short.txt"]);
        for (subject, time, tickets) in [
            ("By hand", "09:00", "- [ ] ship `it`\n- [x] old\n- [ ] later\n- [ ] undone\n"),
            ("Add login", "10:01", "- [x] ship `it`\n- [x] old\n- [ ] later\n- [x] undone\n"),
            ("Add logout", "10:02", "- [x] ship `it`\n- [x] old\n- [ ] later\n- [ ] undone\n"),
        ] {
            fs::write(cwd.join("TODO.md"), tickets).unwrap();
            git(&["add", "TODO.md"]);
            let date = format!("--date=2026-01-01T{time}:00Z");
            git(&["commit", "-m", subject, &date]);
        }
        let folder: String = cwd.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let transcript = window.home.path().join(format!(".claude/projects/{folder}/11aa-22.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        let line = |role: &str, minute: u8, content: Value| {
            let time = format!("2026-01-01T10:{minute:02}:00Z");
            let message = json!({"role": role, "content": content});
            json!({"type": role, "timestamp": time, "cwd": cwd, "message": message}).to_string() + "\n"
        };
        let commit = |minute| {
            let input = json!({"command": "git commit"});
            line(
                "assistant",
                minute,
                json!([{"type": "tool_use", "id": minute.to_string(), "name": "Bash", "input": input}]),
            )
        };
        let said =
            [line("user", 0, json!("Do it")), commit(1), commit(2), line("assistant", 3, json!("Done."))];
        fs::write(&transcript, said.concat()).unwrap();
        window.click("playground/alpha");
        window.rt.state.scan();
        window.until("the session", |s| s.project().is_some_and(|f| !f.sessions.is_empty()));
        window.click("tab-history");
        window.click("session-2026-01-01-11aa-22");
        window.wait("the session", |w| w.rt.find("came-out").is_some());
        let lists_them = |w: &Window| {
            let listed = ["1 ticket finished, 2 commits", "ship it", "Add login", "Add logout"];
            listed.iter().all(|text| w.shows(text)) && !w.shows("By hand") && !w.shows("undone")
        };
        assert!(lists_them(&window) && window.rt.find("conversation").is_some());

        // A commit is shown in place of the session, and leads back to it.
        let log = Command::new("git").args(["log", "--format=%h"]).current_dir(&cwd).output().unwrap();
        let log = String::from_utf8(log.stdout).unwrap();
        let hashes: Vec<&str> = log.lines().collect();
        window.scroll_and_click(&format!("commit-{}", hashes[1]));
        window.wait("its changes", |w| w.shows("1 file, +2 −2"));
        assert!(window.shows("Add login") && window.shows("- [x] ship `it`") && window.shows("- [x] undone"));
        assert!(!lists_them(&window) && window.rt.find("came-out").is_none());
        window.click("back-from-commit");
        window.settle();
        assert!(lists_them(&window) && window.rt.state.diff.files().is_empty());
        // From the list of the days, also the first one of the repository.
        window.scroll_and_click("back-to-history");
        fs::remove_file(cwd.join("long.txt")).unwrap();
        window.scroll_and_click(&format!("commit-{}", hashes[2]));
        window.wait("the first commit", |w| w.shows("3 files, +205 −0"));
        assert!(!window.shows("the end") && window.rt.find("open-0").is_some());
        window.write("]");
        assert!(window.shows("long.txt") && window.rt.find("open-1").is_none(), "it is gone");
        window.write("]");
        window.wait("the third file", |w| w.shows("the end"));
        let nvim = Some("nvim -- 'short.txt'".into());
        assert_eq!(window.click_and_open("open-2"), ("Projects/playground/alpha".into(), nvim));
        assert!(window.rt.state.tab == Tab::Terminal);
        window.click("tab-history");
        window.settle();
        assert!(window.shows("3 files, +205 −0"), "back from nvim, the commit is still open");
        window.pick_and_open("edit");
        // The end of what `cat` reads, which ends it.
        assert!(window.rt.state.terminal_text("\u{4}"));
        window.until("the end of nvim", |s| s.session().is_none());
        window.click("tab-history");
        window.settle();
        assert!(window.shows("3 files, +205 −0"), "also when nvim has ended");
        window.click("back-from-commit");
        window.settle();
        assert!(window.rt.find("tab-history").is_some() && window.shows("Add logout"));
        // One that git can't find anymore.
        let gone = window.rt.state.project().unwrap().git.as_ref().unwrap().commits[0].clone();
        window.rt.state.show_commit(Commit { hash: "0000000".into(), ..gone }, String::new());
        window.wait("why there is nothing", |w| w.shows("Can't show this commit"));
        window.click("playground/alpha");
        window.settle();
        assert!(window.rt.state.commit.is_none());
        window.click("tab-history");
        window.click("session-2026-01-01-11aa-22");
        window.wait("the session", |w| w.rt.find("came-out").is_some());

        fs::remove_file(&transcript).unwrap();
        window.rt.state.scan();
        window.wait("what is left", |w| w.shows("What was said is gone"));
        assert!(lists_them(&window) && window.rt.find("conversation").is_none());
    }

    #[test]
    fn the_files_of_a_commit_are_listed_beside_its_changes_unless_the_terminal_is() {
        let mut window = Window::with_program("read line");
        let cwd = window.home.path().join("Projects/playground/alpha");
        for name in ["a", "b", "c", "d"] {
            fs::write(cwd.join(format!("{name}.txt")), format!("{name}\n").repeat(80)).unwrap();
        }
        // Too short to get to the top.
        fs::write(cwd.join("e.txt"), "end\n").unwrap();
        fs::remove_file(cwd.join("TODO.md")).unwrap();
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(who).args(args).current_dir(&cwd).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-qb", "main"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "Five files"]);
        let hash = git(&["log", "--format=%h"]);
        window.rt.state.scan();
        window.until("the commit", |s| s.project().is_some_and(|f| f.git.is_some()));
        window.click("tab-history");
        window.scroll_and_click(&format!("commit-{hash}"));
        window.wait("the list", |w| w.rt.find("file-4").is_some());

        let marked = |window: &Window| window.rt.state.marked_file();
        assert_eq!(marked(&window), 0);
        window.click("file-2");
        window.settle();
        assert_eq!((marked(&window), window.rt.state.diff.visible_file()), (2, 2));
        // The changes have the keys, and the list follows.
        window.write("[");
        assert_eq!(marked(&window), 1);
        window.click("file-4");
        window.settle();
        assert_eq!(marked(&window), 4);
        assert_ne!(window.rt.state.diff.visible_file(), 4, "it is marked though it isn't at the top");
        // One that was closed opens.
        window.rt.update(|s, _| s.diff.set_collapsed(0, true));
        window.click("file-0");
        window.settle();
        assert!(!window.rt.state.diff.collapsed(0) && marked(&window) == 0);

        // The terminal needs the room.
        window.rt.update(|s, _| s.toggle_split(s.split.side));
        window.settle();
        assert!(window.rt.find("file-0").is_none() && window.shows("a.txt"));
        window.rt.update(|s, _| s.toggle_split(s.split.side));
        window.settle();
        assert!(window.rt.find("file-0").is_some());
    }

    #[test]
    fn history_follows_git_without_a_switch_to_another_app() {
        let mut window = Window::open(REPLY, RECORD);
        let cwd = window.home.path().join("Projects/playground/alpha");
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(identity).args(args).current_dir(&cwd).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "--allow-empty", "-m", "First"]);
        window.click("playground/alpha");
        window.rt.state.scan();
        window.until("the commit", |s| s.project().is_some_and(|f| f.git.is_some()) && !s.is_looking());
        window.click("tab-history");
        window.settle();
        assert!(window.shows("First") && !window.shows("Uncommitted"));

        fs::write(cwd.join("new.txt"), "").unwrap();
        window.rt.state.look();
        window.wait("the new file", |w| w.shows("Uncommitted") && w.shows("new.txt"));
        window.until("the end of the look", |s| !s.is_looking());
        git(&["add", "."]);
        git(&["commit", "-m", "Second"]);
        window.rt.state.look();
        window.wait("its commit", |w| w.shows("Second") && !w.shows("Uncommitted") && !w.shows("new.txt"));
    }

    #[test]
    fn a_session_is_read_again_when_its_agent_stops_or_goes_on() {
        static STATE: Mutex<State> = Mutex::new(State::Working);
        let agents = |_: &Sidestack| {
            let agent = Agent {
                project: "playground/alpha".into(),
                tool: Tool::Claude,
                state: *STATE.lock().unwrap(),
                since: None,
                cwd: CWD.lock().unwrap().clone(),
                pid: 7,
                tty: "ttys007".into(),
            };
            Ok(vec![agent])
        };
        static CWD: Mutex<PathBuf> = Mutex::new(PathBuf::new());
        static PROGRAM: AtomicUsize = AtomicUsize::new(0);
        // Something else each time, so that every look asks for the agents.
        let programs = || vec![("main".into(), PROGRAM.fetch_add(1, Ordering::SeqCst).to_string())];
        let mut window = Window::open(REPLY, Outside { agents, programs, ..RECORD });
        let cwd = window.home.path().join("Projects/playground/alpha");
        *CWD.lock().unwrap() = cwd.clone();
        let folder: String = cwd.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let transcript = window.home.path().join(format!(".claude/projects/{folder}/11aa-22.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        let line = |role: &str, minute: u8, text: &str| {
            let time = format!("2026-01-01T10:{minute:02}:00Z");
            let message = json!({"role": role, "content": text});
            json!({"type": role, "timestamp": time, "cwd": cwd, "message": message}).to_string() + "\n"
        };
        let mut said = line("user", 0, "Plan it") + &line("assistant", 1, "On it.");
        fs::write(&transcript, &said).unwrap();
        window.click("playground/alpha");
        window.rt.state.scan();
        window.until("the session", |s| s.project().is_some_and(|f| !f.sessions.is_empty()));
        window.click("tab-history");
        window.click("session-2026-01-01-11aa-22");
        window.wait("the session", |w| w.shows("Working · Claude Code") && w.rt.find("asked").is_some());

        said += &line("assistant", 2, "Planned. Shall I start?");
        fs::write(&transcript, &said).unwrap();
        *STATE.lock().unwrap() = State::Asked;
        window.rt.state.look();
        window.wait("the question", |w| {
            w.shows("Waiting for you · Claude Code") && w.rt.find("left").is_some()
        });
        // Another session doesn't answer this one, though it settles the question in the project list.
        window.rt.update(|s, _| s.agents[0].state = State::Idle);
        window.rt.frame(1.0 / 60.0);
        assert!(window.shows("Waiting for you · Claude Code"));

        said += &line("user", 3, "Yes");
        fs::write(&transcript, &said).unwrap();
        *STATE.lock().unwrap() = State::Working;
        window.rt.state.look();
        window.wait("the answer", |w| w.shows("Working · Claude Code") && w.rt.find("left").is_none());
    }

    #[test]
    fn the_sidebar_marks_projects_by_the_agent_that_needs_the_user_most() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("personal/zeta");
        assert!(window.rt.find("status-mark").is_none());
        fs::create_dir_all(window.home.path().join("data")).unwrap();
        fs::write(window.home.path().join("data/agent"), "").unwrap();
        window.rt.state.scan();
        window.until("the agent", |s| !s.agents.is_empty());
        let change = |window: &mut Window, change: &dyn Fn(&mut Vec<Agent>)| {
            window.rt.update(|s, _| change(&mut s.agents));
            window.rt.frame(1.0 / 60.0);
        };
        for (state, words) in [
            (State::Waiting, "Claude Code is waiting for you."),
            (State::Failed, "Claude Code stopped with an error."),
            (State::Working, "Claude Code is working."),
            (State::Done, "Claude Code has finished."),
        ] {
            change(&mut window, &|agents| agents[0].state = state);
            // The page shows another project, so the words are the row's.
            assert!(window.rt.find("status-mark").is_some() && window.shows(words), "{words}");
        }
        change(&mut window, &|agents| agents.push(Agent { state: State::Idle, ..agents[0].clone() }));
        assert!(window.shows("Claude Code has finished.\\nClaude Code is open."));
        let old = Some("2026-01-01T10:00:00Z".parse().unwrap());
        change(&mut window, &|agents| agents[0].since = old);
        assert!(window.rt.find("status-mark").is_none(), "only what finished lately is marked");
        change(&mut window, &|agents| agents[0].state = State::Waiting);
        assert!(window.rt.find("status-mark").is_some(), "a question stays open");
    }

    #[test]
    fn a_question_is_marked_until_the_user_goes_on_in_another_session() {
        let agents = |_: &Sidestack| {
            let agent = |state, pid| Agent {
                project: "playground/alpha".into(),
                tool: Tool::Omp,
                state,
                since: Some("2026-01-01T10:00:00Z".parse().unwrap()),
                cwd: "/".into(),
                pid,
                tty: format!("ttys00{pid}"),
            };
            Ok(vec![agent(State::Asked, 1), agent(State::Working, 2)])
        };
        let go_to = |agent: &Agent| record(&agent.cwd, Some(&format!("asked {}", agent.pid)));
        // Something else each time, so that every look asks for the agents: these keep no notes to read.
        static PROGRAM: AtomicUsize = AtomicUsize::new(0);
        let programs = || vec![("main".into(), PROGRAM.fetch_add(1, Ordering::SeqCst).to_string())];
        let mut window = Window::open(REPLY, Outside { agents, go_to, programs, ..RECORD });
        let went_to = |pid: u32| {
            let all = OPENED.lock().unwrap();
            all.iter().any(|(.., command)| *command == Some(format!("asked {pid}")))
        };
        window.click("playground/alpha");
        window.until("the agents", |s| s.agents.len() == 2);
        assert!(window.shows("omp is waiting for you."));
        window.click("resume");
        window.until("the agent that asked", |_| went_to(1));

        let cwd = window.home.path().join("Projects/playground/alpha");
        let folder: String = cwd.to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let line = |role: &str| {
            json!({"type": role, "timestamp": "2026-01-01T11:00:00Z", "cwd": cwd,
                   "message": {"role": role, "content": "Something else"}})
        };
        let transcript = window.home.path().join(format!(".claude/projects/{folder}/11aa-22.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(&transcript, format!("{}\n{}\n", line("user"), line("assistant"))).unwrap();
        window.rt.state.scan();
        window.until("the session", |s| s.project().is_some_and(|f| !f.sessions.is_empty()));
        // A look that began earlier must not bring it back.
        window.until("the last look to end", |s| !s.is_looking());
        assert!(!window.shows("omp is waiting for you.") && window.shows("omp is open, last active"));
        window.click("resume");
        window.until("the agent that works", |_| went_to(2));
    }

    #[test]
    fn projects_are_put_into_groups_by_menu_and_by_dragging() {
        let mut window = Window::open(REPLY, RECORD);
        let file = window.home.path().join("data/arrangement.json");
        let groups = |w: &Window| {
            let arrangement = w.rt.state.arrangement.as_ref().unwrap();
            let of = |project| arrangement.group_of(project).map(str::to_owned);
            (of("personal/zeta"), of("playground/alpha"))
        };
        let some = |name: &str| Some(name.to_owned());
        assert!(window.rt.find("folder-personal").is_none(), "the list starts by activity");

        // From the menu of a project, into a group that doesn't exist yet.
        let (x, y) = window.rt.find("personal/zeta").unwrap();
        window.rt.secondary_down(x, y);
        window.rt.secondary_up(x, y);
        window.settle();
        window.click("to-new-group");
        window.settle();
        window.write("Work");
        window.press(Key::Enter);
        assert_eq!(groups(&window), (some("Work"), None));
        assert!(window.rt.find("folder-playground").is_some() && window.rt.find("folder-personal").is_none());
        assert_eq!(window.rt.state.selected.as_deref(), Some("playground/alpha"), "typing selects nothing");

        window.drag("playground/alpha", "group-Work");
        assert_eq!(groups(&window), (some("Work"), some("Work")));
        assert_eq!(window.rt.state.arranging.drop, None);
        assert!(window.rt.find("folder-playground").is_none(), "a folder without projects isn't shown");

        window.choose("group-menu-Work", "rename");
        window.write("Home");
        window.press(Key::Escape);
        assert!(window.rt.find("group-Work").is_some(), "Escape keeps the name");
        window.choose("group-menu-Work", "rename");
        window.write("Home");
        window.press(Key::Enter);
        assert_eq!(groups(&window), (some("Home"), some("Home")));

        window.choose("add", "new-group");
        window.write("Later");
        // Clicking elsewhere is enough.
        window.click("tab-readme");
        window.choose("group-menu-Later", "move-up");
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!((&saved["groups"][0]["name"], &saved["by_group"]), (&json!("Later"), &json!(true)));

        window.choose("group-menu-Home", "remove-group");
        assert_eq!(groups(&window), (None, None));
        window.click("by-activity");
        window.settle();
        assert!(window.rt.find("group-Later").is_none() && window.rt.find("personal/zeta").is_some());

        fs::write(&file, "{").unwrap();
        let sidestack =
            Sidestack::new(Config::default(), window.home.path().into(), window.home.path().join("data"));
        let mut state = App::new(Ok(sidestack), RECORD);
        assert!(state.error.take().unwrap().contains("Can't read your groups"));
        state.arrange(|a| a.by_group = true);
        assert_eq!(fs::read_to_string(&file).unwrap(), "{", "what the user made isn't overwritten");
    }

    #[test]
    fn a_new_project_is_created_and_shown() {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        window.click("personal/zeta");
        window.choose("add", "new-project");
        window.write("zeta");
        window.press(Key::Enter);
        assert!(window.shows("zeta already exists in this folder"));
        window.write("2");
        assert!(!window.shows("already exists"), "typing takes the problem back");
        window.press(Key::Enter);
        window.until("the new project", |s| s.project().is_some_and(|f| f.project.key() == "personal/zeta2"));
        assert!(home.join("Projects/personal/zeta2").is_dir() && window.rt.find("create-project").is_none());

        // It is empty, so it opens on its plan, and stays there when it gets its first code.
        assert!(window.rt.find("new-ticket").is_some() && window.rt.find("tab-insights").is_none());
        fs::write(home.join("Projects/personal/zeta2/a.rs"), "fn a() {}\n").unwrap();
        window.rt.state.scan();
        window.wait("the code", |w| w.rt.find("tab-insights").is_some());
        assert!(window.rt.find("new-ticket").is_some());
        window.click("personal/zeta");
        window.click("personal/zeta2");
        window.wait("its insights", |w| w.shows("1 line of code"));

        // Next to the project shown, unless another place is chosen.
        window.choose("add", "new-project");
        window.write("tool");
        window.choose(new_project::PLACE, &format!("{}-option-other", new_project::PLACE));
        window.rt.resolve_file_dialog(Some(home.clone())).unwrap();
        window.settle();
        window.click("create-project");
        window
            .until("the other project", |s| s.project().is_some_and(|f| f.project.path == home.join("tool")));
        assert_eq!(saved(&window)["projects"], json!(["~/tool"]));

        window.choose("add", "new-project");
        window.press(Key::Escape);
        assert!(window.rt.find("create-project").is_none() && window.rt.state.new_project.is_none());
    }

    #[test]
    fn tabs_show_what_a_project_has() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        window.click("personal/zeta");
        assert!(window.rt.find("tab-readme").is_some() && window.rt.find("tab-history").is_none());
        window.click("tab-readme");
        assert!(window.rt.find("doc").is_some() && window.rt.find("write-readme").is_none());

        window.click("playground/alpha");
        window.wait("the insights, which each project opens on", |w| w.shows("There is no code here"));
        window.click("tab-plan");
        assert!(window.shows("TODO.md, 1 open. Last changed just now.") && window.shows("ship it"));

        fs::remove_file(alpha.join("TODO.md")).unwrap();
        fs::write(alpha.join("a.txt"), "").unwrap();
        window.rt.state.scan();
        window.until("the missing plan", |s| s.project().is_some_and(|f| f.plans.is_empty()));
        assert!(window.rt.find("new-ticket").is_some(), "there is a place for the first ticket");
        assert!(window.offers("open-terminal").is_some());

        // All of them, in their order. What agents are told has none.
        fs::write(alpha.join("AGENTS.md"), "Be nice.").unwrap();
        fs::write(alpha.join("CLAUDE.md"), "Be quick.").unwrap();
        let git = |args: &[&str]| {
            assert!(Command::new("git").args(args).current_dir(&alpha).status().unwrap().success());
        };
        git(&["init", "-qb", "main"]);
        git(&["remote", "add", "origin", "git@github.com:someone/alpha.git"]);
        window.rt.state.scan();
        window.until("the documents", |s| s.project().is_some_and(|f| f.docs.len() == 2 && f.git.is_some()));
        window.pick_and_open("open-terminal");
        let labels = |s: &App| -> Vec<String> {
            s.tabs(s.project().unwrap()).iter().map(|tab| tab.label().to_owned()).collect()
        };
        let all = ["Insights", "Plan", "History", "Map", "Security", "README", "PRs", "Terminal"];
        assert_eq!(labels(&window.rt.state), all);
        let ids = ["insights", "plan", "history", "map", "security", "readme", "pulls", "terminal"];
        let at = |id: &str| window.rt.find(&format!("tab-{id}")).unwrap().0;
        assert!(ids.map(at).is_sorted(), "they are on screen from left to right");
    }

    #[test]
    fn insights_are_read_again_when_they_take_the_place_of_the_terminal() {
        // Ends once it gets a line.
        let attach = |_: &str| ["/bin/sh", "-c", "read line"].map(String::from).to_vec();
        let mut window = Window::open(REPLY, Outside { attach, ..RECORD });
        let code = window.home.path().join("Projects/playground/alpha/a.rs");
        window.click("playground/alpha");
        window.wait("no code", |w| w.shows("There is no code here"));

        window.pick_and_open("open-terminal");
        fs::write(&code, "fn a() {}\n").unwrap();
        assert!(window.rt.state.terminal_text("\r"));
        window.wait("the code after the end", |w| w.shows("1 line of code"));

        window.pick_and_open("open-terminal");
        fs::write(&code, "fn a() {}\nfn b() {}\n").unwrap();
        window.click("split-below");
        window.wait("the code above the split", |w| w.shows("2 lines of code"));
    }

    #[test]
    fn an_empty_project_stays_on_its_plan_after_its_terminal_has_ended() {
        // Ends once it gets a line.
        let attach = |_: &str| ["/bin/sh", "-c", "read line"].map(String::from).to_vec();
        let mut window = Window::open(REPLY, Outside { attach, ..RECORD });
        fs::create_dir(window.home.path().join("Projects/personal/new")).unwrap();
        window.rt.state.scan();
        window.wait("the empty project", |w| w.rt.find("personal/new").is_some());
        window.click("personal/new");
        window.pick_and_open("open-terminal");
        assert!(window.rt.state.terminal_text("\r"));
        window.wait("the plan after the end", |w| w.rt.find("new-ticket").is_some());

        // The first ticket is also the first file.
        window.click("new-ticket");
        window.write("one");
        window.press(Key::Enter);
        window.write("two");
        window.rt.state.scan();
        window.wait("the insights", |w| w.rt.find("tab-insights").is_some());
        assert!(window.rt.find("new-ticket").is_some(), "the page stays while the user types");
        assert_eq!(window.rt.state.planning.ticket.text, "two");
    }

    #[test]
    fn insights_show_where_work_is_hard_and_follow_the_code() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(identity).args(args).current_dir(&alpha).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        let is_read = |s: &App| s.insights.as_ref().is_some_and(|page| page.read.is_some());
        window.click("personal/zeta");
        window.pick("insights");
        window.until("a project without code", is_read);
        assert!(window.shows("There is no code here"));
        // Without functions, there can still be duplicates, or none.
        let zeta = window.home.path().join("Projects/personal/zeta");
        fs::write(zeta.join("a.css"), "a {\n  color: red;\n}\n").unwrap();
        window.rt.state.scan();
        window.wait("the style", |w| w.shows("No code is there more than once."));
        assert!(window.rt.find("insight-Duplicated code").is_some() && !window.shows("No function has"));
        assert!(window.shows("a.css"));

        // Two files that always change together, in different folders.
        fs::create_dir_all(alpha.join("core")).unwrap();
        fs::create_dir_all(alpha.join("it's")).unwrap();
        git(&["init", "-qb", "main"]);
        let change = |mark: &str| {
            let long = format!("    a({mark});\n").repeat(70);
            let long = format!("// Doc\nfn long() {{\n    if a {{ if b {{ if c {{\n{long}    }} }} }}\n}}\n");
            let short = |i: usize| format!("fn short{i}() {{ {mark} }}\n");
            fs::write(alpha.join("core/a.rs"), long).unwrap();
            fs::write(alpha.join("it's/b.rs"), (0..7).map(short).collect::<String>()).unwrap();
            git(&["add", "."]);
            git(&["commit", "-qm", "Fix the count"]);
        };
        change("0");
        window.click("playground/alpha");
        assert!(!window.shows("a.css"), "that was the other project's");
        window.rt.state.scan();
        window.until("the repository", |s| s.project().is_some_and(|facts| facts.git.is_some()));
        window
            .wait("the code", |w| w.shows("81 lines of code, in 2 files.") && w.shows("So far, there is 1."));
        assert!(window.rt.find("hotspots-0").is_none() && window.rt.find("trend-Lines").is_none());

        // The page follows, and stays as it is meanwhile.
        window.click("more-longest");
        (1..5).for_each(|i| change(&i.to_string()));
        window.rt.state.scan();
        window.wait("the hotspot", |w| w.rt.find("insight-Hotspots").is_some());
        assert!(window.shows("Making long in a.rs simpler would help most."));
        assert!(window.rt.find("trend-Lines").is_some() && window.rt.find("trend-Copied").is_some());
        assert!(window.shows("5 commits fix a bug. 2 files were part of more than one."));
        assert!(window.shows("1 pair of files often changes together, in different folders."));
        assert!(window.rt.find("longest-7").is_some(), "the whole list was asked for");

        let folder = || "Projects/playground/alpha".to_owned();
        let opened = window.opens("a hotspot", |window| window.scroll_and_click("hotspots-0"));
        assert_eq!(opened, (folder(), Some("nvim +2 -- 'core/a.rs'".into())));
        window.click("tab-insights");
        assert!(window.rt.find("insight-Hotspots").is_some(), "it is there at once");
        let opened = window.opens("a pair", |window| window.scroll_and_click("coupled-0"));
        assert_eq!(opened, (folder(), Some(r"nvim -O -- 'core/a.rs' 'it'\''s/b.rs'".into())));
        window.click("tab-insights");
        let opened = window.opens("a file", |window| window.scroll_and_click("fixed-0"));
        assert!(opened.1.is_some_and(|command| command.starts_with("nvim -- ")));
        window.click("tab-insights");
        fs::copy(alpha.join("it's/b.rs"), alpha.join("core/c.rs")).unwrap();
        window.rt.state.scan();
        window.wait("the copy", |w| {
            w.shows("1 piece of code is there more than once. Exact copies are 16 % of all lines.")
        });
        let opened = window.opens("a copy", |window| window.scroll_and_click("copies-0"));
        let both = r"nvim -O -c 1 -c 'wincmd l' -c 1 -- 'core/c.rs' 'it'\''s/b.rs'";
        assert_eq!(opened, (folder(), Some(both.into())));

        // Without a second module, there is only a note about them.
        window.click("tab-insights");
        assert!(
            window.rt.find("no-architecture").is_some()
                && window.rt.find("insight-Links in and out").is_none()
        );
        fs::write(alpha.join("AGENTS.md"), "# Alpha\n\n`one.ts` must not use `ui`.\n").unwrap();
        fs::write(alpha.join("one.ts"), "import 'ui';\nimport './two';\n").unwrap();
        fs::write(alpha.join("two.ts"), "f();\nimport './one';\n").unwrap();
        window.rt.state.scan();
        window.wait("the loop", |w| {
            w.shows(
                "100 % of the modules are in a loop, where each needs all others. It has 2 of the 2 modules.",
            ) && w.shows("The rule is broken, in 1 place.")
        });
        assert!(window.rt.find("rules-1").is_some(), "the rule itself is below the place");
        assert!(window.shows("No package has at least 5 modules, so this says nothing yet."));
        assert!(window.rt.find("insight-Modules that change together").is_none(), "each is a file");
        let opened = window.opens("what closes the loop", |window| window.scroll_and_click("closing-0"));
        assert_eq!(opened, (folder(), Some("nvim +2 -- 'one.ts'".into())));
        window.click("tab-insights");
        let opened = window.opens("a broken rule", |window| window.scroll_and_click("rules-0"));
        assert_eq!(opened, (folder(), Some("nvim +1 -- 'one.ts'".into())));
        window.click("tab-insights");
        let opened = window.opens("the rule", |window| window.scroll_and_click("rules-1"));
        assert_eq!(opened, (folder(), Some("nvim +3 -- 'AGENTS.md'".into())));
        window.click("ideas");
        assert_eq!(window.offers("insights"), None);
    }

    #[test]
    fn secrets_lead_to_where_they_are_and_can_be_revoked() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(identity).args(args).current_dir(&alpha).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        let is_read = |s: &App| s.security.as_ref().is_some_and(|page| page.secrets.is_some());
        window.click("playground/alpha");
        window.pick("security");
        window.until("the search", is_read);
        assert!(window.shows("Nothing that looks like a key or token is in 1 file."));

        // Never written out, or this repository would have them.
        let token = |start: &str| format!("{start}_{}", "q7Rk2mXv9TzB4nLw".repeat(3));
        fs::write(alpha.join("a.sh"), format!("\nTOKEN={}\n", token("ghp"))).unwrap();
        fs::write(alpha.join("b.sh"), format!("TOKEN={}\n", token("npm"))).unwrap();
        git(&["init", "-qb", "main"]);
        git(&["add", "a.sh"]);
        git(&["commit", "-qm", "Deploy"]);
        window.rt.state.scan();
        window.wait("the tokens", |w| w.shows("2 secrets are where they don't belong."));
        let mark = |window: &Window, kind: &str| {
            let read = window.rt.state.security.as_ref().unwrap().secrets.as_ref().unwrap().as_ref().unwrap();
            read.leaks.iter().find(|leak| leak.kind == kind).unwrap().mark.clone()
        };
        let (github, npm) = (mark(&window, "GitHub token"), mark(&window, "npm token"));
        assert!(window.rt.find(&format!("revoke-{npm}")).is_none(), "it is gone with the line in the file");
        let line = format!("place-{github}-1");
        let opened = window.opens("a file", |window| window.click(&line));
        assert_eq!(opened.1, Some("nvim +2 -- 'a.sh'".into()));

        window.click("tab-security");
        window.click(&format!("place-{github}-0"));
        window.wait("the commit", |w| w.rt.find("commit-page").is_some());
        window.click("back-from-commit");
        assert_eq!(window.rt.state.tab, Tab::History);

        window.click("tab-security");
        window.click(&format!("revoke-{github}"));
        window.wait("one less", |w| w.shows("1 secret is where it doesn't belong."));
        assert!(window.rt.find(&format!("leak-{github}")).is_none());
        window.click("show-revoked");
        window.click(&format!("revoke-{github}"));
        window.wait("both again", |w| w.shows("2 secrets are where they don't belong."));
        window.click("ideas");
        assert_eq!(window.offers("security"), None);
        assert!(window.rt.find("security-sign").is_none());

        // In another project, a sign tells without the tab, and leads there.
        let zeta = window.home.path().join("Projects/personal/zeta");
        fs::write(zeta.join("c.sh"), format!("TOKEN={}\n", token("ghp"))).unwrap();
        window.rt.state.scan();
        window.click("personal/zeta");
        window.wait("the sign", |w| w.rt.find("security-sign").is_some());
        assert!(window.rt.state.tab != Tab::Security && window.rt.find("security").is_none());
        window.click("security-sign");
        window.wait("the token", |w| w.shows("1 secret is where it doesn't belong."));

        // What was found stays known, and is gone with the token.
        window.click("playground/alpha");
        assert!(window.rt.find("security-sign").is_some());
        window.click("personal/zeta");
        window.click("tab-security");
        fs::remove_file(zeta.join("c.sh")).unwrap();
        window.rt.state.scan();
        window.wait("no sign", |w| w.rt.find("security-sign").is_none());
    }

    #[test]
    fn all_packages_are_listed_and_saved_as_an_sbom() {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        let names: Vec<String> = (10..52).map(|n| format!("a{n}")).collect();
        let needs =
            |names: &[String]| -> Value { names.iter().map(|name| (name.clone(), json!("1"))).collect() };
        let mut packages = json!({"": {"dependencies": needs(&names[..32])}});
        for name in &names {
            packages[format!("node_modules/{name}")] = json!({"version": "1.0.0", "license": "MIT"});
        }
        packages["node_modules/a10"]["dependencies"] = needs(&names[32..]);
        let lock = json!({ "packages": packages }).to_string();
        fs::write(home.join("Projects/playground/alpha/package-lock.json"), lock).unwrap();
        window.rt.state.scan();
        window.click("playground/alpha");
        window.click("tab-security");
        let line = |name: &str| format!("package-npm-{name}-1.0.0");
        window.wait("the packages", |w| w.rt.find("all-packages").is_some());
        assert!(
            window.shows(
                "42 npm packages. The project itself asks for 32 of them, and those bring the others."
            )
        );
        assert!(
            window.shows("Licenses: 42 MIT.") && window.shows("brings 10") && window.shows("Show all 42")
        );
        assert!(window.rt.find(&line("a39")).is_some() && window.rt.find(&line("a40")).is_none());
        window.scroll_and_click("all-packages");
        assert!(window.rt.find(&line("a51")).is_some() && window.shows("MIT, comes with a10"));

        // Where to read about one, and what it brings.
        window.scroll_and_click(&line("a10"));
        assert!(window.shows("www.npmjs.com/package/a10/v/1.0.0"));
        assert!(window.rt.find("package-npm-a10-1.0.0-10").is_some());
        assert!(window.rt.find("package-npm-a10-1.0.0-11").is_none());

        window.scroll_and_click("save-sbom");
        window.rt.resolve_file_dialog(None).unwrap();
        window.settle();
        assert!(window.rt.find("sbom-saved").is_none());
        window.scroll_and_click("save-sbom");
        let file = home.join("alpha.cdx.json");
        window.rt.resolve_file_dialog(Some(file.clone())).unwrap();
        window.wait("the file", |w| w.rt.find("sbom-saved").is_some());
        assert!(window.shows("Saved as ~/alpha.cdx.json."));
        let sbom: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(sbom["components"].as_array().unwrap().len(), 42);
        window.scroll_and_click("save-sbom");
        window.rt.resolve_file_dialog(Some(home.join("none/alpha.json"))).unwrap();
        window.wait("the problem", |w| w.rt.find("sbom-problem").is_some());
    }

    #[test]
    fn licenses_are_read_in_other_folders_once_the_user_says_so() {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        let alpha = home.join("Projects/playground/alpha");
        fs::write(alpha.join("requirements.txt"), "django==5.2.8\n").unwrap();
        window.rt.state.scan();
        window.click("playground/alpha");
        window.click("tab-security");
        window.wait("the packages", |w| w.shows("1 Python package."));
        assert!(window.rt.find("allow-package-folders").is_none(), "there is nothing to ask for");

        let package = |name: &str| {
            let source = "registry+https://github.com/rust-lang/crates.io-index";
            format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\nsource = \"{source}\"\n\n")
        };
        fs::write(alpha.join("Cargo.lock"), package("left") + &package("windows")).unwrap();
        let folder = home.join(".cargo/registry/src/index/left-1.0.0");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Cargo.toml"), "[package]\nlicense = \"ISC\"\n").unwrap();
        window.rt.state.scan();
        window.wait("the question", |w| w.rt.find("allow-package-folders").is_some());
        assert!(window.shows("in ~/.cargo and ~/go, with their licenses.") && !window.shows("ISC"));

        window.scroll_and_click("allow-package-folders");
        window.wait("the license", |w| w.shows("Licenses: 1 ISC, 2 not known."));
        assert!(window.rt.find("allow-package-folders").is_none());
        assert!(window.shows("were never downloaded here"));
        assert_eq!(saved(&window)["package_folders"], true);

        // Taken back in the settings.
        window.rt.state.change_settings(json!({"package_folders": false}));
        window.wait("no license", |w| !w.shows("1 ISC"));
        assert!(window.rt.find("allow-package-folders").is_some());
    }

    #[test]
    fn lists_of_known_holes_are_downloaded_once_the_user_says_so() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        let updates = |s: &App| s.security.as_ref().is_some_and(|page| page.updates.is_some());
        window.click("playground/alpha");
        window.click("tab-security");
        window.until("the lockfiles", updates);
        assert!(
            window.shows("No lockfile here names the packages") && window.rt.find("allow-lists").is_none()
        );

        fs::write(alpha.join("requirements.txt"), "django==5.2.8\n").unwrap();
        window.rt.state.scan();
        window.wait("the question", |w| w.rt.find("allow-lists").is_some());
        assert!(window.shows("Python packages, 44 MB") && window.rt.find("downloading").is_none());
        window.click("allow-lists");
        window.wait("the failure", |w| w.rt.find("lists-problem").is_some());
        assert!(window.shows("can't get the known holes of Python packages"));
        assert_eq!(saved(&window)["known_holes"], true);

        // Requests are in groups, and one without anything before it is open at once.
        assert!(window.rt.find("requests-0").is_none());
        let shop =
            "@app.get('/a')\ndef a(): ...\n\n@app.post('/b')\n@check\ndef b(): ...\n\ndef check(f): ...\n";
        fs::write(alpha.join("shop.py"), shop).unwrap();
        window.rt.state.scan();
        window.wait("the requests", |w| w.rt.find("requests-0-0").is_some());
        assert!(window.shows("Nothing was found that runs before 1 of the 2 requests."));
        assert!(window.rt.find("requests-1-0").is_none());
        window.scroll_and_click("requests-1");
        assert!(window.rt.find("requests-1-before-0").is_some() && window.rt.find("requests-1-0").is_some());
        window.scroll_and_click("requests-0");
        assert!(window.rt.find("requests-0-0").is_none());

        assert!(window.rt.find("right-0").is_none());
        fs::create_dir_all(alpha.join(".github/workflows")).unwrap();
        fs::write(alpha.join(".github/workflows/test.yml"), "on: push\njobs:\n  test:\n    steps: []\n")
            .unwrap();
        window.rt.state.scan();
        window.wait("the workflow", |w| w.rt.find("right-0").is_some());
        assert!(window.shows("1 workflow doesn't say what it may do."));

        // The field keeps its keys, and leads to the other project.
        let zeta = window.home.path().join("Projects/personal/zeta");
        fs::write(zeta.join("requirements.txt"), "Django==5.1\n").unwrap();
        window.scroll_and_click("package-search");
        window.write("django");
        window.press(Key::Enter);
        window.wait("both projects", |w| w.rt.find("uses-1").is_some());
        window.scroll_and_click("uses-0");
        assert_eq!(window.rt.state.selected.as_deref(), Some("personal/zeta"));
    }

    #[test]
    fn the_map_leads_from_the_whole_project_into_the_code() {
        let mut window = Window::open(REPLY, RECORD);
        window.click("personal/zeta");
        window.pick("map");
        window.wait("a project without code", |w| w.shows("there is no code here in any of them"));

        let alpha = window.home.path().join("Projects/playground/alpha");
        let write = |name: &str, text: &str| fs::write(alpha.join(name), text).unwrap();
        let git = |args: &[&str]| {
            let identity =
                ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(identity).args(args).current_dir(&alpha).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-qb", "main"]);
        write("page.ts", "// Draws the page.\n\nimport './cart';\nimport './shop';\n");
        write("cart.ts", "import './shop';\nexport function add() {}\n");
        write("other.ts", "f();\n");
        for i in 0..3 {
            let deep = "if (a) { ".repeat(4) + &format!("x({i}); ") + &"} ".repeat(4);
            write("shop.ts", &format!("export function sell() {{ {deep} }}\n"));
            git(&["add", "."]);
            git(&["commit", "-qm", "Sell more"]);
        }
        write("other.ts", "g();\n");
        window.click("playground/alpha");
        window.rt.state.scan();
        window.until("the repository", |s| s.project().is_some_and(|facts| facts.git.is_some()));
        window.click("tab-map");
        window.wait("the picture", |w| w.rt.find("map-module/shop.ts").is_some());
        assert!(window.shows("4 modules with 6 lines of code.") && window.shows("Draws the page."));
        assert!(window.shows("1 link is left out") && window.shows("Without a link to the others"));
        let top = |window: &Window, key: &str| window.rt.find(key).unwrap().1;
        assert!(top(&window, "map-module/page.ts") < top(&window, "map-module/cart.ts"));
        assert!(top(&window, "map-module/cart.ts") < top(&window, "map-module/shop.ts"));

        let pointed = |window: &Window| window.rt.state.insights.as_ref().unwrap().map.pointed.is_some();
        let (x, y) = window.rt.find("map-module/cart.ts").unwrap();
        window.rt.pointer_move(x, y);
        window.rt.frame(1.0 / 60.0);
        assert!(pointed(&window));
        window.rt.pointer_move(1.0, 1.0);
        window.rt.frame(1.0 / 60.0);
        assert!(!pointed(&window));

        window.click("map-hotspots");
        assert!(window.shows("Work on code that is hard to follow piles up in shop.ts."));
        window.click("map-module/shop.ts");
        window.settle();
        assert!(window.rt.find("map-module/other.ts").is_none() && window.shows("Work on code"));
        window.click("map-parts");
        assert!(window.shows("1 line of code. 2 others use it, and it uses nothing."));
        // A new scan leaves it as it is. The box of the module itself opens it.
        let before = window.rt.state.now;
        window.rt.state.scan();
        window.until("the scan", |s| s.now != before);
        let folder = || "Projects/playground/alpha".to_owned();
        let opened = window.opens("the module", |window| window.click("map-module/shop.ts"));
        assert_eq!(opened, (folder(), Some("nvim -- 'shop.ts'".into())));
        window.click("tab-map");
        window.settle();
        let opened = window.opens("a function", |window| window.scroll_and_click("map-functions-0"));
        assert_eq!(opened, (folder(), Some("nvim +1 -- 'shop.ts'".into())));

        // When it is gone, the whole project is shown.
        window.click("tab-map");
        fs::remove_file(alpha.join("shop.ts")).unwrap();
        window.rt.state.scan();
        window.wait("the others", |w| w.rt.find("map-module/other.ts").is_some());
        window.click("map-module/cart.ts");
        window.settle();
        window.click("map-step-0");
        window.settle();
        assert!(window.shows("3 modules with"));
    }

    #[test]
    fn a_flow_goes_from_box_to_box_and_a_trace_along_the_code() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        let write = |name: &str, text: &str| {
            fs::create_dir_all(alpha.join(name).parent().unwrap()).unwrap();
            fs::write(alpha.join(name), text).unwrap();
        };
        write("go.mod", "module x.org/shop\n");
        write(
            "main.go",
            "package main\n\nimport \"x.org/shop/order\"\n\nfunc main() {\n\tswitch os.Args[1] {\n\tcase \"buy\":\n\t\torder.Buy()\n\tcase \"list\":\n\t\torder.List()\n\t}\n}\n",
        );
        write(
            "order/order.go",
            "// Package order sells.\npackage order\n\nimport \"x.org/shop/store\"\n\n// Buy takes an order.\nfunc Buy() {\n\tcheck()\n\tstore.Save()\n}\n\nfunc check() {}\n\nfunc List() {}\n",
        );
        write("store/store.go", "package store\n\nfunc Save() {\n\tos.WriteFile(\"x\", nil, 0)\n}\n");
        write("other/other.go", "package other\n\nfunc Rest() {}\n");
        window.click("playground/alpha");
        window.pick("map");
        window.wait("the picture", |w| w.rt.find("map-module/order").is_some());

        window.click("map-flows");
        window.settle();
        assert!(window.shows("2 commands found.") && window.shows("Commands of shop"));
        assert!(window.shows("Takes an order."));
        window.click("map-way-0");
        window.settle();
        assert!(window.shows("3 steps through 3 of the 4 parts. 1 more call stays inside of a part."));
        // At first, there are only files. Each one is further down, and in the lane of its part.
        let place = |window: &Window, key: &str| window.rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        let below = |window: &Window, what: &str| {
            let all = [0, 1, 2].map(|step| place(window, &format!("map-{what}-{step}")));
            assert!(all.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1), "{what}: {all:?}");
            all
        };
        for (lane, file) in below(&window, "file").iter().enumerate() {
            assert!((place(&window, &format!("map-lane-{lane}")).0 - file.0).abs() < 1.0);
        }
        assert!(window.shows("Each column is a part of the code, with boxes for its files."));
        assert!(window.shows("order.go") && window.rt.find("map-card-1").is_none());
        // A click opens one, and moves those below it.
        let before = place(&window, "map-file-2").1;
        window.click("map-file-1");
        window.settle();
        assert!(window.rt.find("map-card-1").is_some() && window.rt.find("map-card-2").is_none());
        assert!(place(&window, "map-file-2").1 > before);
        window.click("map-file-1");
        window.settle();
        assert!(window.rt.find("map-card-1").is_none() && place(&window, "map-file-2").1 == before);
        window.click("map-file-1");
        window.settle();
        window.click("map-open-all");
        window.settle();
        let steps = below(&window, "card");
        assert!(place(&window, "map-outside-2").0 >= steps[2].0 && window.rt.find("map-outside-1").is_none());
        window.click("map-by-file");
        window.settle();
        assert!(window.shows("3 steps through 3 files. 1 more call stays inside of a file."));
        assert!(window.rt.find("map-lane-0").is_none() && window.shows("Each box is a file"));
        below(&window, "card");
        let opened = window.opens("a file", |window| {
            window.rt.physical_input(rune::PhysicalInput::Modifiers(Mods::CMD));
            window.click("map-file-1");
            window.rt.physical_input(rune::PhysicalInput::Modifiers(Mods::default()));
        });
        assert_eq!(opened.1, Some("nvim -- 'order/order.go'".into()));
        window.click("tab-map");
        window.settle();
        window.click("map-by-part");
        window.settle();
        window.click("map-card-2");
        window.settle();
        assert!(window.shows("os.WriteFile("), "a click on a step shows its code");
        window.click("map-flows");
        window.settle();
        window.click("map-list");
        window.settle();
        assert!(window.shows("Save · writes files") && window.shows("+1 inside"));
        let opened = window.opens("a step", |window| window.scroll_and_click("map-step-row-2"));
        assert_eq!(opened.1, Some("nvim +3 -- 'store/store.go'".into()));
        window.click("tab-map");
        window.settle();
        assert!(window.shows("Step by step"), "it is still there on the way back");
        window.click("map-ways");
        window.settle();
        assert!(window.shows("Commands of shop"));

        window.click("map-trace");
        window.settle();
        window.click("map-trace-all");
        window.settle();
        // The whole project, from its commands to what they do. A click on a box lists what goes through it.
        assert!(window.shows("2 commands, from where they begin on the left to what they do on the right."));
        assert!(window.shows("1 of 6 functions isn't in it") && window.shows("Called from the most places"));
        let ways = ["shop buy", "shop", "order", "store", "Writes files"];
        let ways = ways.map(|name| place(&window, &format!("map-stop-0/{name}")));
        assert!(ways.is_sorted_by(|a, b| a.0 < b.0), "from left to right: {ways:?}");
        window.click("map-stop-0/Writes files");
        window.settle();
        assert!(window.shows("Writes files: 1 of 2") && window.shows("Functions that do it"));
        window.click("map-by-file");
        window.settle();
        assert!(window.rt.find("map-stop-0/order.go").is_some() && !window.shows("Functions that do it"));
        window.click("map-stop-0/store.go");
        window.settle();
        window.click("map-inside-0");
        window.settle();
        assert!(window.shows("Save begins with 1 command."), "a function leads to its trace");
        window.click("map-trace-all");
        window.settle();
        assert!(window.shows("store.go: 1 of 2"), "it is still there on the way back");
        window.click("map-by-part");
        window.settle();
        window.click("map-search");
        window.write("sav");
        window.settle();
        window.click("map-start-0");
        window.settle();
        assert!(window.shows("No other function can run because of it, and 2 functions can lead to it."));
        assert!(window.shows("os.WriteFile("));
        // From end to end at first. A click on a box marks what is on the way through it, and shows what is in there.
        assert!(window.shows("Save begins with 1 command. In the end, it writes files."));
        let ways = ["-1/shop buy", "-1/order.go", "middle", "1/Writes files"];
        let ways = ways.map(|key| place(&window, &format!("map-stop-{key}")));
        assert!(ways.is_sorted_by(|a, b| a.0 < b.0), "from left to right: {ways:?}");
        window.click("map-stop--1/order.go");
        window.settle();
        assert!(window.shows("store.Save()") && !window.shows("os.WriteFile("));
        window.click("map-zoom-in");
        window.settle();
        let middle = window.rt.find("map-stop-middle");
        assert!(middle.is_none_or(|middle| middle != ways[2]), "it is larger, or out of view");
        window.click("map-zoom-back");
        window.settle();
        assert_eq!(place(&window, "map-stop-middle"), ways[2]);
        window.click("map-boxes-by-function");
        window.settle();
        assert!(window.rt.find("map-stop--1/order.go:Buy").is_some() && window.shows("os.WriteFile("));
        window.click("map-stop--1/shop buy");
        window.settle();
        assert!(!window.shows("os.WriteFile("));
        window.click("map-behind-0");
        window.settle();
        assert!(window.shows("3 steps through 3 of the 4 parts."), "a command leads to its flow");
        window.click("map-trace");
        window.settle();
        window.click("map-stop--1/shop buy");
        window.settle();

        // The caller, with what was shown before opened in there.
        window.click("map-around");
        window.settle();
        assert!(window.shows("os.WriteFile("));
        window.click("map-caller-0");
        window.settle();
        assert!(window.shows("store.Save()") && window.shows("os.WriteFile("));
        let call =
            window.rt.state.insights.as_ref().unwrap().map.trace.as_ref().unwrap().found.roots[0].open.len();
        assert_eq!(call, 1);
        window.click("map-trace-back");
        window.settle();
        assert!(!window.shows("store.Save()"));

        window.click("map-up");
        window.settle();
        assert!(window.shows("1 function where it all begins.") && window.shows("order.Buy()"));
        window.click("map-trace-text");
        window.write("nowhere");
        window.settle();
        assert!(window.shows("There are no functions with “nowhere” that lead to it."));

        // Next to each other: a click on a box opens the code in it, with boxes for what that calls.
        window.click("map-around");
        window.settle();
        window.click("map-caller-0");
        window.settle();
        window.click("map-caller-0");
        window.settle();
        window.click("map-drawing");
        window.settle();
        let map = window.rt.state.insights.as_ref().unwrap().map.read.as_ref().unwrap().as_ref().unwrap();
        let symbol =
            |name: &str| map.calls.code.symbols.iter().position(|symbol| symbol.name == name).unwrap();
        let (buy, save, check) = (symbol("Buy"), symbol("Save"), symbol("check"));
        let (shown, below) =
            (format!("0-7.{buy}"), |line: usize, to: usize| format!("0-7.{buy}-{line}.{to}"));
        let card = place(&window, &format!("map-card-{shown}"));
        let (first, second) = (format!("map-box-{}", below(7, check)), format!("map-box-{}", below(8, save)));
        let boxes = [place(&window, &first), place(&window, &second)];
        assert!(place(&window, "map-card-0-").0 < card.0 && card.0 < boxes[0].0, "from left to right");
        assert!(boxes[0].0 == boxes[1].0 && boxes[0].1 < boxes[1].1, "in the order of the code");
        window.scroll_and_click(&second);
        assert!(window.rt.find(&second).is_none() && window.shows("os.WriteFile("));
        window.scroll_and_click(&format!("map-close-{shown}"));
        assert!(window.rt.find(&format!("map-box-{shown}")).is_some() && !window.shows("os.WriteFile("));
        for _ in 0..2 {
            window.click("map-trace-back");
            window.settle();
        }

        // It stays when the code changes, also in another place of the file.
        write(
            "store/store.go",
            "package store\n\n// New.\nfunc First() {}\n\nfunc Save() {\n\tremove()\n}\n",
        );
        window.rt.state.scan();
        window.wait("the new code", |w| w.shows("remove()"));
        fs::remove_file(alpha.join("store/store.go")).unwrap();
        window.rt.state.scan();
        window.wait("where else it is named", |w| w.rt.find("map-line-0").is_some());
    }

    #[test]
    fn a_plan_shows_what_is_left_and_follows_the_file() {
        let mut window = Window::open(REPLY, RECORD);
        let alpha = window.home.path().join("Projects/playground/alpha");
        window.click("playground/alpha");
        window.click("tab-plan");
        // Without a scan, as when an agent changes the file while the user watches.
        let change = |window: &mut Window, file: &str, text: &str, done: &dyn Fn(&App) -> bool| {
            fs::write(alpha.join(file), text).unwrap();
            window.until("the last look to end", |s| !s.is_looking());
            window.rt.state.look();
            window.until(file, |s| done(s));
        };
        let plan = "# Plan\n\n## Build\n\n- [x] frame\n\n## Launch\n\n- [x] name\n- [ ] ship it\n";
        change(&mut window, "TODO.md", plan, &|s| s.project().is_some_and(|f| f.plans[0].done == 2));
        assert!(window.shows("Launch") && window.shows("1 of 2 done") && window.shows("ship it"));
        assert!(!window.shows("Build") && !window.shows("frame"), "it is finished");
        window.click("whole-TODO.md");
        assert!(window.shows("Build") && window.shows("frame"));
        window.click("personal/zeta");
        window.click("playground/alpha");
        window.click("tab-plan");
        assert!(!window.shows("frame"), "each project starts with what is left");

        let done = plan.replace("[ ]", "[x]");
        change(&mut window, "TODO.md", &done, &|s| s.project().is_some_and(|f| f.plans[0].open == 0));
        assert!(window.shows("Nothing is left to do.") && !window.shows("Launch"));
        // One without checkboxes can't tell what is left.
        let next = "---\ntype: Idea\n---\nThink of a name";
        change(&mut window, "NEXT.md", next, &|s| s.project().is_some_and(|f| f.plans.len() == 2));
        assert!(window.shows("Think of a name") && window.rt.find("whole-NEXT.md").is_none());
        assert!(!window.shows("type: Idea"), "it is data for other programs");
    }

    #[test]
    fn tickets_are_added_sorted_and_ticked_in_the_file() {
        let mut window = Window::open(REPLY, RECORD);
        let file = window.home.path().join("Projects/personal/zeta/TODO.md");
        let text = || fs::read_to_string(&file).unwrap();
        window.click("personal/zeta");
        window.click("tab-plan");
        assert!(!file.exists() && window.rt.find("start-ticket").is_none());
        window.click("new-ticket");
        for title in ["one", "two", "three"] {
            window.write(title);
            window.press(Key::Enter);
        }
        let start = "# To do\n\n## Next\n\n";
        assert_eq!(text(), format!("{start}- [ ] one\n- [ ] two\n- [ ] three\n\n## New\n"));
        assert!(window.rt.state.planning.ticket.text.is_empty() && window.shows("TODO.md, 3 open."));

        let (x, y) = window.rt.find("tickets-item-one").unwrap();
        window.drag_to("tickets-item-three", (x, y - 8.0));
        assert_eq!(text(), format!("{start}- [ ] three\n- [ ] one\n- [ ] two\n\n## New\n"));
        window.drag("tickets-item-one", "tickets-header-New");
        assert_eq!(text(), format!("{start}- [ ] three\n- [ ] two\n\n## New\n\n- [ ] one\n"));
        window.click("accept-one");
        assert_eq!(text(), format!("{start}- [ ] three\n- [ ] two\n- [ ] one\n\n## New\n"));

        window.click("tick-three");
        assert!(text().contains("- [x] three\n- [ ] two") && window.shows("1 of 3 done"));
        window.click("tick-three");
        assert!(text().contains("- [ ] three"), "a slip can be taken back");
        window.click("tick-three");
        window.click("tab-readme");
        window.click("tab-plan");
        assert!(window.rt.find("tick-three").is_none() && window.rt.find("tick-two").is_some());

        // An agent was faster, and nobody has looked since.
        fs::write(&file, text().replace("two", "two, but better")).unwrap();
        let before = text();
        window.click("tick-two");
        assert_eq!(text(), before);
        assert!(window.rt.find("error").is_some() && window.shows("two, but better"));
        window.click("tick-two, but better");
        assert!(text().contains("- [x] two, but better") && window.rt.find("error").is_none());
    }

    #[test]
    fn a_deleted_ticket_can_be_put_back_until_the_plan_is_left() {
        let mut window = Window::open(REPLY, RECORD);
        let file = window.home.path().join("Projects/playground/alpha/TODO.md");
        let text = || fs::read_to_string(&file).unwrap();
        let all = "Mine.\n\n## Next\n\n- [ ] one\n- [x] old\n- [ ] two\n  in full\n- [ ] same\n- [ ] same\n\
                   - [ ] end\n\n## New\n\n- [ ] idea\n- [ ] last\n";
        fs::write(&file, all).unwrap();
        window.rt.state.scan();
        window.click("playground/alpha");
        window.until("the tickets", |s| s.next_ticket().is_some());
        window.click("tab-plan");
        let delete = |window: &mut Window, id: &str| {
            window.settle();
            window.click(&format!("delete-{id}"));
            window.settle();
        };
        let two = "- [ ] two\n  in full\n";
        // From the middle, one of two alike, and from the end of a list that another one follows.
        for (id, lines) in [("two", two), ("same #2", "- [ ] same\n"), ("end", "- [ ] end\n")] {
            delete(&mut window, id);
            assert_eq!(text(), all.replacen(lines, "", 1), "{id}");
            assert!(window.shows("Deleted “"));
            window.click("undo-delete");
            window.settle();
            assert_eq!(text(), all, "{id}");
            assert!(!window.shows("Deleted “"));
        }

        // What says so is no ticket when others are sorted around it.
        delete(&mut window, "two");
        let find = |window: &Window, key: &str| window.rt.find(key).unwrap();
        let (one, note) = (find(&window, "tickets-item-one"), find(&window, "tickets-item-two"));
        assert!(
            one.1 < note.1 && note.1 < find(&window, "tickets-item-same").1,
            "it is where the ticket was"
        );
        window.drag_to("tickets-item-idea", (note.0, note.1 - 8.0));
        let sorted = "- [ ] one\n- [x] old\n- [ ] idea\n- [ ] same\n- [ ] same\n- [ ] end\n\n## New\n\n";
        assert!(text().ends_with(&format!("{sorted}- [ ] last\n")), "{}", text());
        window.click("undo-delete");
        window.settle();
        assert!(text().contains(&format!("- [ ] idea\n{two}- [ ] same\n")), "{}", text());

        // The only one in its list.
        let before = text();
        delete(&mut window, "last");
        assert!(text().ends_with("- [ ] end\n\n## New\n"), "{}", text());
        window.click("undo-delete");
        assert_eq!(text(), before);

        // An agent was faster, and nobody has looked since.
        fs::write(&file, before.replace("in full", "in short")).unwrap();
        delete(&mut window, "two");
        assert!(text().contains("in short") && window.rt.find("error").is_some());
        assert!(window.rt.find("undo-delete").is_none(), "nothing was deleted");
        delete(&mut window, "two");
        assert!(!text().contains("two") && window.rt.find("error").is_none());
        window.click("tab-readme");
        window.click("tab-plan");
        assert!(window.rt.find("undo-delete").is_none() && !text().contains("two"));
    }

    #[test]
    fn ideas_are_noted_sorted_reworded_and_become_projects() {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        let file = home.join("data/ideas.md");
        let text = || fs::read_to_string(&file).unwrap();
        window.click("playground/alpha");
        window.choose("add", "new-idea");
        assert!(window.rt.state.project().is_none() && !file.exists());
        // The field has the keys already.
        for title in ["Tea's timer, with sounds that aren't annoying", "Map", "Chess"] {
            window.write(title);
            window.press(Key::Enter);
        }
        let timer = "- [ ] Tea's timer, with sounds that aren't annoying\n";
        assert_eq!(text(), format!("# Ideas\n\n{timer}- [ ] Map\n- [ ] Chess\n"));
        window.write("Radio");
        window.click("new-description");
        window.write("One station.");
        window.click("add-idea");
        window.settle();
        // The field has the keys again, and nothing is left in it.
        window.write("Go");
        window.press(Key::Enter);
        let radio = "- [ ] Radio\n  One station.\n";
        assert!(text().ends_with(&format!("- [ ] Chess\n{radio}- [ ] Go\n")), "{}", text());
        let all = text();
        window.click("delete-Radio");
        assert_eq!(text(), all.replace(radio, ""));
        window.settle();
        window.click("undo-delete");
        assert_eq!(text(), all);
        for id in ["delete-Radio", "delete-Go"] {
            window.settle();
            window.click(id);
        }
        window.settle();
        let (x, y) = window.rt.find("tickets-item-Tea's timer, with sounds that aren't annoying").unwrap();
        window.drag_to("tickets-item-Map", (x, y - 8.0));
        assert!(text().starts_with("# Ideas\n\n- [ ] Map\n"), "{}", text());

        // Without a description yet, that is where the keys go.
        window.click("edit-Map");
        window.write("Offline.");
        window.press(Key::Enter);
        window.write("Free.");
        window.click("idea-title");
        window.press(Key::End);
        window.write("s");
        window.click("save-idea");
        assert!(text().contains("- [ ] Maps\n  Offline.\n  Free.\n") && window.shows("Offline."));
        window.click("edit-Maps");
        window.write("Nothing");
        window.press(Key::Escape);
        assert!(window.rt.state.planning.editing.is_none() && text().contains("- [ ] Maps\n"));

        let nvim = Some("nvim ideas.md && exit".into());
        assert_eq!(window.click_and_open("edit-ideas"), ("data".into(), nvim));
        assert!(window.rt.find("tick-Chess").is_none(), "nvim takes the place of the list");
        window.click("edit-ideas");
        // A scan leaves the page as it is.
        window.rt.state.scan();
        window.until("the last look to end", |s| !s.is_looking());
        window.settle();
        assert!(window.rt.state.ideas_shown);
        window.click("tick-Chess");
        assert!(text().contains("- [x] Chess"));

        window.click("start-Tea's timer, with sounds that aren't annoying");
        assert_eq!(window.rt.state.new_project.as_ref().unwrap().name.text, "teas-timer-with-sounds");
        window.settle();
        window.click("create-project");
        let shown = |s: &App| s.project().is_some_and(|f| f.project.name == "teas-timer-with-sounds");
        window.until("the project", shown);
        assert!(home.join("Projects/personal/teas-timer-with-sounds").is_dir());
        assert!(text().contains(&timer.replace("[ ]", "[x]")) && !window.rt.state.ideas_shown);
        window.click("ideas");
        assert!(window.rt.find("tick-Maps").is_some() && window.rt.find("tick-Chess").is_none());
    }

    #[test]
    fn the_next_ticket_is_handed_to_an_agent_unless_one_is_working() {
        let mut window =
            Window::open(REPLY, Outside { tools: || vec![Tool::Claude, Tool::Hermes], ..RECORD });
        let alpha = window.home.path().join("Projects/playground/alpha");
        window.click("playground/alpha");
        window.click("tab-plan");
        assert!(window.shows("ship it") && window.rt.find("start-ticket").is_none(), "it isn't in a list");
        let list = "## Next\n\n- [x] old\n- [ ] parked\n  Question: how?\n- [ ] it's `first`\n  in full\n- [ ] second\n";
        fs::write(alpha.join("TODO.md"), list).unwrap();
        window.until("the last look to end", |s| !s.is_looking());
        window.rt.state.look();
        window.until("the tickets", |s| s.next_ticket().is_some());
        assert!(
            window.shows("does the first ticket that isn't waiting for you")
                && window.shows("Waiting for you.")
        );
        let (folder, command) = window.click_and_open("start-ticket");
        assert_eq!(folder, "Projects/playground/alpha");
        let command = command.unwrap();
        assert!(
            command.starts_with("claude 'Do this ticket from TODO.md: \"it'\\''s `first`\"."),
            "{command}"
        );
        assert!(
            command.ends_with(&window.with_rules("", "--append-system-prompt-file").unwrap()),
            "{command}"
        );
        fs::write(alpha.join("TODO.md"), list.replace("how?", "how?\n  Answer: so.")).unwrap();
        window.click("tab-plan");
        let (_, command) = window.click_and_open("start-ticket");
        assert!(command.unwrap().contains("\"parked\""), "it was answered");
        window.click("tab-plan");
        window.settle();
        assert!(window.shows("parked") && !window.shows("aiting for you"));
        let (_, command) = window.click_and_open("edit-TODO.md");
        assert_eq!(command.as_deref(), Some("nvim -- 'TODO.md'"));
        window.click("tab-plan");

        fs::create_dir_all(window.home.path().join("data")).unwrap();
        fs::write(window.home.path().join("data/agent"), "").unwrap();
        window.rt.state.scan();
        window.until("the agent", |s| !s.agents.is_empty());
        window.rt.update(|s, _| s.agents[0].state = State::Working);
        window.rt.frame(1.0 / 60.0);
        assert!(window.shows("Claude Code is still working in this project."));
        let before = window.opened().len();
        window.click("start-ticket");
        window.settle();
        assert_eq!(window.opened().len(), before);
    }

    #[test]
    fn agents_work_at_once_each_on_a_branch_of_its_own() {
        let mut window = Window::open(REPLY, Outside { tools: || vec![Tool::Claude], ..RECORD });
        let alpha = window.home.path().canonicalize().unwrap().join("Projects/playground/alpha");
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
            let out = Command::new("git").args(who).args(args).current_dir(&alpha).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        fs::write(alpha.join("TODO.md"), "## Next\n\n- [ ] Add login\n- [ ] Fix the menu\n").unwrap();
        git(&["init", "-qb", "main"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "First"]);
        let refresh = |window: &mut Window, trees: usize| {
            window.rt.state.scan();
            window.until("the scan", |s| s.worktrees().len() == trees && s.can_branch());
            window.click("tab-plan");
            window.settle();
        };
        window.click("playground/alpha");
        refresh(&mut window, 0);
        assert!(window.rt.find("branches").is_none());

        // One after the other, without waiting for the first agent to be seen.
        let (folder, command) = window.click_and_open("start-ticket");
        assert_eq!(folder, "Projects/playground/alpha/.worktrees/add-login");
        assert!(command.unwrap().starts_with("claude 'Do this ticket from TODO.md: \"Add login\"."));
        window.click("tab-plan");
        window.settle();
        assert!(window.shows("does the first ticket that nobody is at"));
        let (folder, _) = window.click_and_open("start-ticket");
        assert_eq!(folder, "Projects/playground/alpha/.worktrees/fix-the-menu");
        refresh(&mut window, 2);
        assert!(window.rt.find("start-ticket").is_none(), "nothing is left to start");
        let (folder, command) = window.pick_and_open("branch-claude");
        assert_eq!(folder, "Projects/playground/alpha/.worktrees/work-1");
        assert_eq!(command, window.with_rules("claude", "--append-system-prompt-file"));

        // The agents are seen where they work.
        let login = alpha.join(".worktrees/add-login");
        fs::write(login.join("login.txt"), "x").unwrap();
        refresh(&mut window, 3);
        window.until("the last look to end", |s| !s.is_looking());
        window.rt.update(|s, _| {
            s.agents = vec![Agent {
                project: "playground/alpha".into(),
                tool: Tool::Claude,
                state: State::Working,
                since: None,
                cwd: login.clone(),
                pid: 8,
                tty: "ttys008".into(),
            }];
        });
        window.settle();
        assert!(window.shows("On add-login. Claude Code is working."));
        assert!(window.shows("On fix-the-menu. No agent is open."));
        assert!(window.rt.find("remove-add-login").is_none(), "somebody works there");
        let went = window.click_and_open("go-on-add-login");
        assert_eq!(went.1.as_deref(), Some("go to"));
        window.click("tab-plan");
        window.settle();
        let went = window.click_and_open("go-on-fix-the-menu");
        assert_eq!(went, ("Projects/playground/alpha/.worktrees/fix-the-menu".into(), None));

        // Only what holds nothing new is deleted.
        window.rt.state.agents.clear();
        refresh(&mut window, 3);
        window.click("remove-add-login");
        window.wait("the refusal", |w| w.shows("Can't delete the folder add-login: there are changes in it"));
        window.click("remove-fix-the-menu");
        window.until("one less", |s| s.worktrees().len() == 2);
        assert!(!git(&["branch"]).contains("fix-the-menu") && login.join("login.txt").exists());
        assert_eq!(git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn agents_are_searched_for_only_when_asked_or_when_a_program_starts_in_tmux() {
        static SEARCHES: AtomicUsize = AtomicUsize::new(0);
        static PROGRAM: AtomicUsize = AtomicUsize::new(0);
        let outside = Outside {
            agents: |_| {
                SEARCHES.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            },
            programs: || vec![("main".into(), format!("%1 {}", PROGRAM.load(Ordering::SeqCst)))],
            ..RECORD
        };
        let mut window = Window::open(REPLY, outside);
        let searches = |window: &mut Window| {
            window.until("the last look to end", |s| !s.is_looking());
            window.rt.state.look();
            window.until("the look to end", |s| !s.is_looking());
            SEARCHES.load(Ordering::SeqCst)
        };
        let before = searches(&mut window);
        assert_eq!(searches(&mut window), before, "nothing started or ended");
        PROGRAM.store(1, Ordering::SeqCst);
        assert_eq!(searches(&mut window), before + 1);
        assert_eq!(searches(&mut window), before + 1);
        // Asked for during a look, as when the window comes to the front.
        window.rt.state.look();
        window.rt.state.scan();
        window.until("the search", |s| !s.is_looking() && SEARCHES.load(Ordering::SeqCst) == before + 2);
    }

    #[test]
    fn a_terminal_that_does_not_open_is_reported() {
        let mut window =
            Window::open(REPLY, Outside { open: |_, _, _| Err(anyhow::anyhow!("no such app")), ..RECORD });
        window.pick("open-terminal");
        window.until("the error", |s| s.error.is_some());
        assert!(window.shows("no such app"));
    }

    #[test]
    fn what_a_program_prints_is_drawn_without_the_rest_of_the_window() {
        // Prints each line it gets.
        let program = r#"stty -echo; printf ready; while IFS= read -r line; do printf "$line"; done"#;
        let mut window = Window::with_program(program);
        window.click("tab-terminal");
        let print = |window: &mut Window, text: &str| {
            assert!(window.rt.state.terminal_text(&format!("{text}\r")));
        };
        let caret = |window: &Window| window.rt.ime_area().map(|[x, y, ..]| (x.round(), y.round()));
        window.wait("the program", |w| w.prints("ready"));
        window.settle();

        let (views, start) = (window.rt.stats.rebuilds, caret(&window).unwrap());
        print(&mut window, r" one\r\ntwo");
        window.wait("both words", |w| w.prints("ready one") && w.prints("two"));
        let (x, y) = caret(&window).unwrap();
        assert!(x < start.0 && y > start.1, "input methods follow the cursor");
        assert_eq!(window.rt.stats.rebuilds, views, "{:?}", window.rt.retained_stats());

        // Something else changes at the same time.
        window.rt.update(|s, _| s.error = Some("no such app".into()));
        print(&mut window, "three");
        window.wait("the third word", |w| w.prints("three"));
        assert!(window.shows("no such app"));

        // Without a cursor, there is no place for input methods.
        print(&mut window, r"\033[?25l");
        window.wait("the cursor to go", |w| caret(w).is_none());
        print(&mut window, r"\033[?25h");
        window.wait("the cursor", |w| caret(w).is_some());

        window.rt.set_viewport((900.0, 500.0), 2.0);
        window.settle();
        let views = window.rt.stats.rebuilds;
        print(&mut window, r"\033[99;1Hlast line");
        window.wait("the last line", |w| w.prints("last line"));
        let (_, y) = caret(&window).unwrap();
        // Up to a row of 17 stays empty below it.
        assert!((450.0..500.0).contains(&y), "the terminal has its new size: {y}");
        assert_eq!(window.rt.stats.rebuilds, views, "{:?}", window.rt.retained_stats());
    }

    #[test]
    fn every_key_goes_to_the_terminal_whatever_was_clicked_last() {
        // Shows also the keys that aren't text.
        let program =
            r#"stty -echo; printf ready; while IFS= read -r line; do printf "[$line]" | cat -v; done"#;
        let mut window = Window::with_program(program);
        window.click("split-below");
        window.wait("the program", |w| w.prints("ready"));
        let write = |window: &mut Window, text: &str| {
            text.chars().for_each(|c| window.write(&c.to_string()));
            window.press(Key::Enter);
        };
        // A tab that was clicked has the focus, and would react to a space or an arrow.
        window.click("tab-plan");
        write(&mut window, "a b");
        window.wait("the space after a tab", |w| w.prints("[a b]"));
        window.press(Key::Left);
        write(&mut window, "");
        window.wait("the arrow after a tab", |w| w.prints("[^[[D]"));
        assert!(window.rt.state.tab == Tab::Plan, "the arrow stays out of the tabs");

        // So has the button of a menu, once the menu is closed.
        window.click("add-trigger");
        window.settle();
        window.press(Key::Escape);
        write(&mut window, "c d");
        window.wait("the space after a menu", |w| w.prints("[c d]"));
        assert!(window.rt.state.open_select.is_none());

        // A field keeps its keys.
        window.click("new-ticket");
        "e f".chars().for_each(|c| window.write(&c.to_string()));
        assert_eq!(window.rt.state.planning.ticket.text, "e f");
        // Until the terminal is clicked.
        window.click(terminal::KEY);
        write(&mut window, "g h");
        window.wait("the space after a field", |w| w.prints("[g h]"));
        assert_eq!(window.rt.state.planning.ticket.text, "e f");
    }

    /// The one pull request there, #12, with these threads. Its changes are in `PATCH`.
    fn pull_with(threads: &[Value]) -> Value {
        let nodes = |nodes: &[Value]| json!({"totalCount": nodes.len(), "nodes": nodes});
        json!({
            "number": 12, "title": "Add login", "url": "https://github.com/zoe/alpha/pull/12", "state": "OPEN",
            "is_draft": false, "updated": "2026-01-01T10:00:00Z", "added": 1, "removed": 1, "head": "login",
            "base": "main", "decision": null, "author": null, "open_threads": {"nodes": []}, "commit": "c0ffee",
            "base_commit": "decaf",
            "body": "Closes **#3**", "comments": nodes(&[said("Looks fine")]), "reviews": nodes(&[]),
            "threads": nodes(threads),
        })
    }

    const PATCH: &str =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n";

    fn said(body: &str) -> Value {
        let author = json!({"login": "mika", "__typename": "User"});
        json!({"id": "77", "author": author, "time": "2026-01-01T10:00:00Z", "body": body, "verdict": "SUBMITTED"})
    }

    /// One about `a.txt` that the user can resolve.
    fn talk(id: &str, line: u32, is_resolved: bool, bodies: &[&str]) -> Value {
        let comments: Vec<Value> = bodies.iter().map(|body| said(body)).collect();
        json!({"id": id, "path": "a.txt", "line": line, "original_line": 1, "side": "RIGHT", "is_outdated": false,
               "is_resolved": is_resolved, "can_resolve": true, "can_reopen": true,
               "comments": {"totalCount": comments.len(), "nodes": comments}})
    }

    fn answer_with(pull: &Value) -> String {
        json!({"data": {"repository": {"pull": pull, "pulls": {"totalCount": 1, "nodes": [pull]}}}})
            .to_string()
    }

    /// A stand-in for GitHub. Finds the answer to a request by a part of it, the first that fits. One that begins with
    /// `4` is refused.
    fn github(answers: &Arc<Mutex<Vec<(&'static str, String)>>>) -> Site {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = Site::at(&format!("http://{}", listener.local_addr().unwrap()));
        let answers = answers.clone();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(&stream);
                let (mut request, mut length) = (String::new(), 0);
                while !request.ends_with("\r\n\r\n") && reader.read_line(&mut request).unwrap() > 0 {
                    let field = request.lines().next_back().unwrap_or_default().to_lowercase();
                    let value = field.strip_prefix("content-length: ");
                    length = value.map_or(length, |value| value.parse().unwrap());
                }
                reader.take(length).read_to_string(&mut request).unwrap();
                let answers = answers.lock().unwrap();
                let answer = answers.iter().find(|(part, _)| request.contains(part));
                let (status, body) = match answer {
                    Some((_, refused)) if refused.starts_with('4') => {
                        ("422 Unprocessable Entity", &refused[1..])
                    }
                    Some((_, body)) => ("200 OK", &**body),
                    None => ("404 Not Found", "{}"),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
                let _ = stream.write_all(format!("{head}Connection: close\r\n\r\n{body}").as_bytes());
            }
        });
        site
    }

    /// A window on alpha, which is on GitHub at `site`. The user has connected that when `is_connected`.
    fn window_on_github(site: Site, is_connected: bool) -> Window {
        window_with(RECORD, site, is_connected)
    }

    fn window_with(outside: Outside, site: Site, is_connected: bool) -> Window {
        let mut window = Window::open(REPLY, RECORD);
        let home = window.home.path().to_owned();
        let alpha = home.join("Projects/playground/alpha");
        for args in [&["init", "-q"][..], &["remote", "add", "origin", "git@github.com:zoe/alpha.git"]] {
            assert!(Command::new("git").args(args).current_dir(&alpha).status().unwrap().success());
        }
        if is_connected {
            let app =
                json!({"id": 7, "slug": "zoe-agents", "client_id": "a", "client_secret": "b", "pem": "c"});
            let tokens = json!({"access": "d", "refresh": null, "until": null});
            let login = json!({"app": app, "port": 0, "user": {"name": "zoe", "tokens": tokens}});
            fs::create_dir_all(home.join("data")).unwrap();
            fs::write(home.join("data/github.json"), login.to_string()).unwrap();
        }
        let config = Config::load(&home.join(".config/sidestack/config.json")).unwrap();
        let mut sidestack = Sidestack::new(config, home.clone(), home.join("data"));
        sidestack.site = site;
        let env = Env { system_dark: true, scale: 2.0 };
        window.rt = app(App::new(Ok(sidestack), outside)).headless_runtime((1040.0, 680.0), env);
        window.until("the first scan", |s| s.projects.is_some());
        window.click("playground/alpha");
        window
    }

    #[test]
    fn github_is_connected_from_the_tab_for_pull_requests() {
        let mut window = window_on_github(Site::at("http://127.0.0.1:9"), false);
        window.click("tab-pulls");
        assert!(window.shows("They can't push or merge."));
        window.click("lets-push");
        window.settle();
        assert!(window.shows("protect your main branch") && window.rt.state.github.lets_push);
        window.click("connect-github");
        assert!(window.rt.find("connecting").is_some() && window.rt.find("connect-github").is_none());
        window.click("stop-connecting");
        assert!(window.rt.find("connecting").is_none() && window.rt.find("connect-github").is_some());
        // Its login leads to a port that something else has.
        let taken = TcpListener::bind("127.0.0.1:0").unwrap();
        let app = json!({"id": 7, "slug": "zoe-agents", "client_id": "a", "client_secret": "b", "pem": "c"});
        let login = json!({"app": app, "port": taken.local_addr().unwrap().port(), "user": null});
        fs::create_dir_all(window.home.path().join("data")).unwrap();
        fs::write(window.home.path().join("data/github.json"), login.to_string()).unwrap();
        window.click("connect-github");
        window.wait("why it doesn't work", |w| w.rt.find("github-problem").is_some());
        assert!(window.shows("GitHub wants you to sign in again."));
        // A project that is elsewhere has no such tab.
        window.click("personal/zeta");
        assert!(window.rt.find("tab-pulls").is_none());
        assert_eq!(window.offers("pulls"), None);
    }

    #[test]
    fn a_pull_request_gives_its_changes_the_whole_page_and_keeps_the_switch() {
        let file = |name: &str| {
            let lines: String = (0..80).map(|i| format!("+{name} {i}\n")).collect();
            format!(
                "diff --git a/{name} b/{name}\nnew file mode 100644\n--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,80 @@\n{lines}"
            )
        };
        let mut pull = pull_with(&[talk("one", 5, false, &["Why that?"])]);
        pull["body"] = "One line.\n\nAnother line.\n\nThe last line.".into();
        pull["comments"]["nodes"] = (0..30).map(|i| said(&format!("Comment {i}"))).collect();
        let answers = Arc::new(Mutex::new(vec![
            ("mutation", r#"{"errors": [{"message": "Not allowed"}]}"#.to_owned()),
            ("GET /api/repos/zoe/alpha/pulls/12 ", ["a.txt", "b.txt", "c.txt"].map(file).concat()),
            ("/api/graphql", answer_with(&pull)),
        ]));
        let mut window = window_on_github(github(&answers), true);
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the thread", |w| w.rt.find("resolve-one").is_some());
        window.settle();

        let bar = |w: &Window| w.rt.find("show-changes").unwrap().1;
        let first_row = |w: &Window| w.rt.state.diff.visible_rows().start;
        /// Moves two fingers by each of these in turn, without lifting them.
        fn swipe(window: &mut Window, (x, y): (f32, f32), moves: &[f32]) {
            let touch = |window: &mut Window, dy: f32, phase| {
                window.rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).precise(true).phase(phase));
                window.rt.frame(1.0 / 60.0);
            };
            touch(window, 0.0, GesturePhase::Began);
            for way in moves {
                (0..10).for_each(|_| touch(window, way / 10.0, GesturePhase::Moved));
            }
            touch(window, 0.0, GesturePhase::Ended);
            window.settle();
        }
        assert!(window.shows("1 open thread"), "the list says which file has it");
        let code = (800.0, 500.0);
        let (start, first) = (bar(&window), first_row(&window));
        assert!(
            start > 200.0 && window.shows("The last line."),
            "it is below what the author wrote: {start}"
        );
        swipe(&mut window, code, &[-60.0]);
        assert!((bar(&window) - (start - 60.0)).abs() < 2.0 && first_row(&window) == first, "the page moved");

        // One swipe goes on from the page to the code, and the other way round.
        swipe(&mut window, code, &[-800.0]);
        let top = bar(&window);
        assert!(top < 110.0 && first_row(&window) > 5, "{top}, {}", first_row(&window));
        swipe(&mut window, code, &[2000.0]);
        assert_eq!((bar(&window), first_row(&window)), (start, first));
        swipe(&mut window, code, &[-800.0, 2000.0, -60.0]);
        assert!((bar(&window) - (start - 60.0)).abs() < 2.0 && first_row(&window) == first);
        // So it does from the list of files, and from the bar.
        let list = window.rt.find("file-0").unwrap();
        swipe(&mut window, list, &[-2000.0]);
        assert_eq!((bar(&window), first_row(&window)), (top, first));
        swipe(&mut window, (code.0, top), &[-300.0]);
        assert!(bar(&window) == top && first_row(&window) > 5);

        // The keys and the list lead to a file, which has the whole page, too.
        for way in ["]", "file-1"] {
            swipe(&mut window, code, &[9000.0]);
            assert_eq!(bar(&window), start);
            if way == "]" {
                window.write(way)
            } else {
                window.click(way)
            }
            window.settle();
            assert_eq!((bar(&window), window.rt.state.diff.visible_file()), (top, 1), "{way}");
        }

        // Both parts have the whole page then, and what went wrong is seen.
        window.click("show-talk");
        window.settle();
        assert_eq!(bar(&window), top);
        swipe(&mut window, code, &[-400.0]);
        assert_eq!(bar(&window), top);
        window.click("show-changes");
        window.settle();
        assert_eq!(bar(&window), top);
        window.rt.update(|s, tx| s.choose_file(0, "", tx));
        window.settle();
        window.click("resolve-one");
        window.wait("the refusal", |w| w.rt.find("error").is_some());
        window.settle();
        let (_, y) = window.rt.find("error").unwrap();
        assert!(y > 50.0 && y < bar(&window), "{y}");

        // The tab leads back from anywhere on the page.
        window.click("tab-pulls");
        window.settle();
        window.click("pull-12");
        window.wait("the thread", |w| w.rt.find("resolve-one").is_some());
        window.settle();
        assert_eq!(bar(&window), start);
    }

    #[test]
    fn a_comment_stays_until_github_has_it() {
        const COMMENT: &str = "POST /api/repos/zoe/alpha/pulls/12/comments ";
        const REFUSED: &str = r#"4{"message": "Validation Failed"}"#;
        let answers = Arc::new(Mutex::new(vec![
            (COMMENT, REFUSED.to_owned()),
            ("GET /api/repos/zoe/alpha/pulls/12 ", PATCH.to_owned()),
            ("/api/graphql", answer_with(&pull_with(&[]))),
        ]));
        let mut window = window_on_github(github(&answers), true);
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the changes", |w| w.rt.find("plus").is_some());

        window.click("plus");
        window.settle();
        let id = window.rt.state.drafts()[0].id;
        window.write("Why j and k?");
        assert_eq!(window.rt.state.drafts()[0].text.text, "Why j and k?", "its field has the keys");
        window.settle();
        window.click(&format!("send-{id}"));
        window.wait("the refusal", |w| w.rt.find(&format!("problem-{id}")).is_some());
        assert!(window.shows("It wasn't sent: GitHub answered 422 Unprocessable Entity: Validation Failed"));

        // It outlives the page, and the code that it is about.
        window.scroll_and_click("back-from-pull");
        assert!(window.shows("1 comment not sent yet"));
        answers.lock().unwrap()[1].1 = PATCH.replace("a.txt", "b.txt");
        window.rt.state.refresh();
        window.click("pull-12");
        window.wait("the other changes", |w| w.rt.find("plus").is_some());
        assert!(!window.shows("Why j and k?"));
        window.click("show-talk");
        window.settle();
        assert!(window.shows("Why j and k?") && window.rt.find(&format!("send-{id}")).is_some());

        // Then GitHub takes it, and the page shows what it has.
        {
            let mut answers = answers.lock().unwrap();
            (answers[0].1, answers[1].1) = ("{}".into(), PATCH.into());
            answers[2].1 = answer_with(&pull_with(&[talk("new", 1, false, &["Why j and k?"])]));
        }
        window.click(&format!("send-{id}"));
        window.wait("the comment", |w| w.rt.state.drafts().is_empty());
        window.click("show-changes");
        window.settle();
        assert!(window.rt.find("thread-new").is_some() && window.shows("Why j and k?"));
    }

    #[test]
    fn a_comment_can_be_written_while_the_terminal_is_beside_it() {
        let answers = Arc::new(Mutex::new(vec![
            ("GET /api/repos/zoe/alpha/pulls/12 ", PATCH.to_owned()),
            ("/api/graphql", answer_with(&pull_with(&[]))),
        ]));
        let programs = || vec![("playground/alpha".into(), "%1 sh".into())];
        let mut window = window_with(Outside { programs, ..RECORD }, github(&answers), true);
        window.until("the session", |s| s.session().is_some());
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the changes", |w| w.rt.find("plus").is_some());
        window.rt.update(|s, _| s.toggle_split(s.split.side));
        let command = ["/bin/sh", "-c", "cat"].map(String::from);
        let (home, size) = (window.home.path().to_owned(), Screen::fitting(400.0, 300.0));
        let screen = Screen::run(&command, "playground/alpha", &home, size, true, Arc::new(|| {}));
        window.rt.state.screen = Some(screen.unwrap());
        window.settle();

        window.click("plus");
        window.settle();
        window.write("Why?");
        assert_eq!(window.rt.state.drafts()[0].text.text, "Why?");
        let id = window.rt.state.drafts()[0].id;
        let (_, send) = window.rt.find(&format!("send-{id}")).unwrap();
        assert!(send < window.rt.find("terminal-below").unwrap().1, "it is seen in the small page");
        // Without the field, the keys are the terminal's again.
        window.scroll_and_click(&format!("discard-{id}"));
        window.write("ls");
        window.wait("what is typed", |w| w.prints("ls"));
        assert!(window.rt.state.drafts().is_empty());
    }

    #[test]
    fn threads_are_answered_and_resolved_and_the_whole_is_commented_on() {
        let answers = Arc::new(Mutex::new(vec![
            ("mutation", r#"{"errors": [{"message": "Not allowed"}]}"#.to_owned()),
            ("POST /api/repos/zoe/alpha/pulls/12/comments/77/replies ", "{}".to_owned()),
            ("POST /api/repos/zoe/alpha/issues/12/comments ", "{}".to_owned()),
            ("GET /api/repos/zoe/alpha/pulls/12 ", PATCH.to_owned()),
            ("/api/graphql", answer_with(&pull_with(&[talk("one", 1, false, &["Why that?"])]))),
        ]));
        let mut window = window_on_github(github(&answers), true);
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the thread", |w| w.rt.find("answer-one").is_some());

        window.click("answer-one");
        window.settle();
        let id = window.rt.state.drafts()[0].id;
        assert!(window.rt.find("answer-one").is_none());
        window.click(&format!("send-{id}"));
        assert!(!window.rt.state.drafts()[0].is_sending, "there is nothing to send");
        window.click(&format!("write-{id}"));
        window.write("Because");
        window.settle();
        answers.lock().unwrap()[4].1 =
            answer_with(&pull_with(&[talk("one", 1, false, &["Why that?", "Because"])]));
        window.click(&format!("send-{id}"));
        window.wait("the answer", |w| w.rt.state.drafts().is_empty() && w.rt.find("said-one-1").is_some());

        window.click("resolve-one");
        window.wait("the refusal", |w| w.shows("Can't change the thread: GitHub answered: Not allowed"));
        answers.lock().unwrap()[0].1 = r#"{"data": {}}"#.into();
        answers.lock().unwrap()[4].1 =
            answer_with(&pull_with(&[talk("one", 1, true, &["Why that?", "Because"])]));
        window.click("resolve-one");
        window.wait("that it is resolved", |w| w.rt.find("resolved-one").is_some());
        assert!(!window.shows("Because"));

        window.click("show-talk");
        window.settle();
        window.scroll_and_click("comment-whole");
        window.write("Thanks");
        window.settle();
        let id = window.rt.state.drafts()[0].id;
        window.scroll_and_click(&format!("send-{id}"));
        window.wait("that it is sent", |w| w.rt.state.drafts().is_empty());

        // One that isn't wanted anymore goes at once.
        window.scroll_and_click("comment-whole");
        let id = window.rt.state.drafts()[0].id;
        window.scroll_and_click(&format!("discard-{id}"));
        assert!(window.rt.state.drafts().is_empty());
    }

    #[test]
    fn a_pull_request_is_merged_once_the_user_has_confirmed_it() {
        /// The answer about merging, with the approval of the user or without.
        fn standing(mergeable: &str, is_approved: bool) -> String {
            let review = json!({"state": "APPROVED", "commit": {"oid": "c0ffee"}});
            let reviews = if is_approved { vec![review] } else { Vec::new() };
            let pull = json!({
                "url": "", "state": "OPEN", "base": "main", "commit": "c0ffee", "is_draft": false,
                "mergeable": mergeable, "status": "CLEAN", "author": null, "reviews": {"nodes": reviews},
            });
            json!({"data": {"repository": {"merge": true, "squash": true, "pull": pull}}}).to_string()
        }
        const MERGE: usize = 0;
        const MERGING: usize = 2;
        const PULL: usize = 4;
        let mut pull = pull_with(&[]);
        pull["decision"] = json!("REVIEW_REQUIRED");
        let answers = Arc::new(Mutex::new(vec![
            ("PUT /api/repos/zoe/alpha/pulls/12/merge ", r#"4{"message": "Try again"}"#.to_owned()),
            ("POST /api/repos/zoe/alpha/pulls/12/reviews ", "{}".to_owned()),
            ("mergeCommitAllowed", standing("CONFLICTING", false)),
            ("GET /api/repos/zoe/alpha/pulls/12 ", PATCH.to_owned()),
            ("/api/graphql", answer_with(&pull)),
        ]));
        let mut window = window_on_github(github(&answers), true);
        let change = |i: usize, answer: String| answers.lock().unwrap()[i].1 = answer;
        let asks = |w: &Window| w.rt.find("merge-question").is_some();
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the buttons", |w| w.rt.find("ask-to-merge").is_some());
        assert!(window.shows("It conflicts with main, so it can't be merged."));
        window.click("ask-to-merge");
        window.settle();
        assert!(!asks(&window));

        // It is asked first, and not anymore once there are other commits.
        change(MERGING, standing("MERGEABLE", false));
        window.rt.state.refresh();
        window.wait("that it can be merged", |w| !w.shows("It conflicts"));
        window.click("ask-to-merge");
        window.settle();
        assert!(window.shows("This merges login into main on GitHub, in your name, and approves it."));
        window.click("cancel-merge");
        window.settle();
        assert!(!asks(&window));
        window.click("ask-to-merge");
        window.settle();
        pull["commit"] = json!("d00d");
        change(PULL, answer_with(&pull));
        window.rt.state.refresh();
        window.wait("the other commit", |w| !asks(w));
        pull["commit"] = json!("c0ffee");
        change(PULL, answer_with(&pull));
        window.rt.state.refresh();
        let is_back = |w: &Window| {
            let read = w.rt.state.shown_pull().and_then(|opened| opened.read.as_ref()?.as_ref().ok());
            read.is_some_and(|pull| pull.commit == "c0ffee")
        };
        window.wait("the first commit", is_back);

        // GitHub takes the approval, but doesn't merge.
        window.click("ask-to-merge");
        window.settle();
        pull["decision"] = json!("APPROVED");
        change(PULL, answer_with(&pull));
        change(MERGING, standing("MERGEABLE", true));
        window.click("merge-pull");
        window.wait("the refusal", |w| w.rt.find("error").is_some());
        assert!(window.shows("Can't merge #12: it is approved now, but not merged: GitHub answered 422"));
        window.wait("the approval", |w| w.shows("You approved it, so an agent can merge it"));
        assert!(window.rt.find("approve-pull").is_none() && !asks(&window));

        window.click("ask-to-merge");
        window.settle();
        assert!(window.shows("in your name.") && !window.shows("and approves it"));
        pull["state"] = json!("MERGED");
        change(MERGE, "{}".into());
        change(PULL, answer_with(&pull));
        window.click("merge-pull");
        window.wait("that it is merged", |w| w.shows("merged · approved"));
        assert!(window.rt.find("ask-to-merge").is_none() && window.rt.find("error").is_none());
    }

    /// Makes a folder for a branch with a commit. Returns what GitHub says about its pull request, by the app.
    fn pull_of(hub: &crate::hub::World, branch: &str) -> Value {
        let folder = hub.sidestack.branch_at(&hub.app(), branch).unwrap().path;
        fs::write(folder.join("b.txt"), branch).unwrap();
        crate::hub::git(&folder, &["add", "."]);
        crate::hub::git(&folder, &["commit", "-qm", branch]);
        let tip = crate::hub::git(&folder, &["rev-parse", "HEAD"]);
        let mut pull = pull_with(&[]);
        let more = json!({"branch": branch, "is_from_fork": false, "mergeable": "MERGEABLE", "status": "CLEAN",
                          "author": {"login": "zoe-agents", "kind": "Bot", "__typename": "Bot"},
                          "commits": {"nodes": [{"commit": {"oid": tip}}]}});
        pull.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        pull
    }

    /// Has GitHub say that these are merged.
    fn show_merged(github: &Mutex<crate::hub::GitHub>, pulls: &[&Value]) {
        let page = json!({"pulls": {"totalCount": pulls.len(), "nodes": pulls}});
        github.lock().unwrap().page = Some((page, PATCH.into()));
    }

    #[test]
    fn github_is_asked_what_is_merged_when_an_agent_turns_and_not_at_each_step() {
        let hub = crate::hub::World::new();
        hub.sign_in();
        pull_of(&hub, "work");
        show_merged(&hub.github, &[]);
        let note = hub.dir.path().join("data/agent");
        fs::write(&note, "works").unwrap();
        // Each step is a new message, and so another time.
        let agents = |sidestack: &Sidestack| {
            let is_working = fs::read_to_string(sidestack.data().join("agent")).unwrap() == "works";
            let state = if is_working { State::Working } else { State::Asked };
            let (project, tty) = ("code/app".into(), "ttys007".into());
            let (tool, since) = (Tool::Omp, Some(jiff::Timestamp::now()));
            Ok(vec![Agent { project, tool, state, since, cwd: sidestack.data().into(), pid: 7, tty }])
        };
        let github = hub.github.clone();
        let asked = || github.lock().unwrap().asked;
        let crate::hub::World { dir: home, sidestack, .. } = hub;
        let env = Env { system_dark: true, scale: 2.0 };
        let state = App::new(Ok(sidestack), Outside { agents, ..RECORD });
        let mut window = Window { home, rt: app(state).headless_runtime((1040.0, 680.0), env) };
        window.until("the agent", |s| s.projects.is_some() && !s.agents.is_empty());
        window.until("the first question", |_| asked() > 0);
        // What is asked in the background needs a moment.
        let steps = |window: &mut Window| {
            for _ in 0..5 {
                let before = window.rt.state.agents[0].since;
                window.rt.state.scan();
                window.until("the next step", |s| s.agents[0].since != before);
            }
            thread::sleep(Duration::from_millis(300));
            asked()
        };
        let before = steps(&mut window);
        assert_eq!(steps(&mut window), before);
        fs::write(&note, "asks").unwrap();
        window.rt.state.scan();
        window.until("another question", |_| asked() > before);
    }

    #[test]
    fn a_project_that_cant_be_read_keeps_no_other_from_being_cleaned_up() {
        let hub = crate::hub::World::new();
        hub.sign_in();
        let login = pull_of(&hub, "login");
        show_merged(&hub.github, &[]);
        // It is changed last, so it comes first. Git's times have no parts of seconds.
        thread::sleep(Duration::from_millis(1100));
        let broken = hub.app().with_file_name("a-broken");
        fs::create_dir(&broken).unwrap();
        fs::write(broken.join("a.txt"), "x").unwrap();
        for args in [
            &["init", "-qb", "main"][..],
            &["remote", "add", "origin", "git@github.com:zoe/broken.git"],
            &["add", "."],
            &["commit", "-qm", "First"],
        ] {
            crate::hub::git(&broken, args);
        }
        let github = hub.github.clone();
        let crate::hub::World { dir: home, sidestack, .. } = hub;
        let env = Env { system_dark: true, scale: 2.0 };
        let state = App::new(Ok(sidestack), RECORD);
        let mut window = Window { home, rt: app(state).headless_runtime((1040.0, 680.0), env) };
        window.until("the first scan", |s| s.projects.is_some());
        window.click("code/app");
        window.until("the folder", |s| s.worktrees().len() == 1);
        assert_eq!(window.rt.state.projects.as_ref().unwrap()[0].project.name, "a-broken");
        // Or the one at the start would find it.
        window.until("the first question", |_| github.lock().unwrap().asked > 0);
        fs::remove_dir_all(broken.join(".git")).unwrap();
        show_merged(&github, &[&login]);
        assert!(window.rt.state.outbox().send(News::Focused));
        window.until("that it is gone", |s| s.worktrees().is_empty());
        window.until("why the other isn't", |s| s.error.is_some());
        let error = window.rt.state.error.clone().unwrap();
        assert!(error.contains("Can't clean up after a merge in a-broken: "), "{error}");
    }

    #[test]
    fn a_merge_leaves_no_folder_behind_once_its_agent_has_left() {
        let hub = crate::hub::World::new();
        hub.sign_in();
        // By name, the one with the agent comes first.
        let (mut busy, login) = (pull_of(&hub, "busy"), pull_of(&hub, "login"));
        busy["number"] = json!(11);
        let github = hub.github.clone();
        let show = |merged: &[&Value]| {
            let pulls = json!({"totalCount": merged.len(), "nodes": merged});
            let page = json!({"merge": true, "squash": true, "pull": login, "pulls": pulls});
            github.lock().unwrap().page = Some((page, PATCH.into()));
        };
        let mut open = login.clone();
        open["commits"] = json!({"nodes": []});
        show(&[&open]);
        let note = hub.dir.path().join("data/agent");
        fs::write(&note, hub.app().join(".worktrees/busy").to_str().unwrap()).unwrap();
        let agents = |sidestack: &Sidestack| {
            let Ok(cwd) = fs::read_to_string(sidestack.data().join("agent")) else { return Ok(Vec::new()) };
            let (project, tty) = ("code/app".into(), "ttys007".into());
            let (tool, state) = (Tool::Omp, State::Idle);
            Ok(vec![Agent { project, tool, state, since: None, cwd: cwd.into(), pid: 7, tty }])
        };
        let crate::hub::World { dir: home, sidestack, .. } = hub;
        let start = || {
            let env = Env { system_dark: true, scale: 2.0 };
            let state = App::new(Ok(sidestack.clone()), Outside { agents, ..RECORD });
            app(state).headless_runtime((1040.0, 680.0), env)
        };
        let mut window = Window { home, rt: start() };
        window.until("the first scan", |s| s.projects.is_some());
        window.click("code/app");
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the button", |w| w.rt.find("ask-to-merge").is_some());
        window.until("the agent", |s| !s.agents.is_empty());
        let names = |s: &App| s.worktrees().iter().map(|tree| tree.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&window.rt.state), ["busy", "login"]);

        window.click("ask-to-merge");
        window.settle();
        show(&[&busy, &login]);
        window.click("merge-pull");
        window.until("that one is gone", |s| names(s) == ["busy"]);
        fs::remove_file(note).unwrap();
        window.rt.state.scan();
        window.until("that the other is gone, too", |s| s.worktrees().is_empty());
        assert!(window.rt.find("error").is_none());
        let project = window.home.path().join("code/app");
        let git = |args: &[&str]| crate::hub::git(&project, args);
        assert_eq!(git(&["branch", "--format=%(refname:short)"]), "main");

        // One that was merged elsewhere is seen when the user comes back, and when the app starts.
        let tip = login["commits"]["nodes"][0]["commit"]["oid"].as_str().unwrap();
        let add = || git(&["worktree", "add", "-qb", "login", ".worktrees/login", tip]);
        add();
        window.rt.state.scan();
        window.until("the folder", |s| names(s) == ["login"]);
        assert!(window.rt.state.outbox().send(News::Focused));
        window.until("that it is gone", |s| s.worktrees().is_empty());
        add();
        window.rt = start();
        window.until("that it is gone again", |_| !project.join(".worktrees/login").exists());
    }

    #[test]
    fn an_agent_reviews_a_pull_request_while_its_page_stays() {
        let hub = crate::hub::World::new();
        hub.sign_in();
        hub.git(&["switch", "-qc", "work"]);
        hub.commit("Work", "two");
        hub.make_pull();
        hub.git(&["switch", "-q", "main"]);
        let mut pull = pull_with(&[]);
        // For the question how it can be merged, too.
        pull["mergeable"] = json!("MERGEABLE");
        pull["status"] = json!("CLEAN");
        let github = hub.github.clone();
        let show = |pull: &Value| {
            let page = json!({"merge": true, "squash": true, "pull": pull, "pulls": {"totalCount": 1, "nodes": [pull]}});
            github.lock().unwrap().page = Some((page, PATCH.into()));
        };
        show(&pull);
        // An agent is there while the data folder has a file `agent`, which says what it does and where.
        let agents = |sidestack: &Sidestack| {
            let Ok(note) = fs::read_to_string(sidestack.data().join("agent")) else { return Ok(Vec::new()) };
            let (state, cwd) = note.split_once(' ').unwrap();
            let state = if state == "works" { State::Working } else { State::Asked };
            let (project, tty) = ("code/app".into(), "ttys007".into());
            let since = Some(jiff::Timestamp::now());
            Ok(vec![Agent { project, tool: Tool::Omp, state, since, cwd: cwd.into(), pid: 7, tty }])
        };
        let crate::hub::World { dir: home, sidestack, .. } = hub;
        let env = Env { system_dark: true, scale: 2.0 };
        let state = App::new(Ok(sidestack), Outside { agents, ..RECORD });
        let mut window = Window { home, rt: app(state).headless_runtime((1040.0, 680.0), env) };
        window.until("the first scan", |s| s.projects.is_some());
        window.click("code/app");
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the button", |w| w.shows("Agent review"));

        // It starts one, however often it is clicked.
        window.click("agent-review");
        window.click("agent-review");
        assert!(window.shows("Starting…"));
        window.wait("the agent", |w| !w.opened().is_empty());
        window.until("the scan", |s| !s.worktrees().is_empty());
        let opened = window.opened();
        let (_, folder, command) = &opened[0];
        assert_eq!((opened.len(), &**folder), (1, "code/app/.worktrees/review-12"));
        let (command, rules) = (command.clone().unwrap(), window.home.path().canonicalize().unwrap());
        let rules = rules.join("data/review-rules.md");
        assert!(command.starts_with("omp 'Review pull request #12. "), "{command}");
        assert!(command.ends_with(&format!("--append-system-prompt '{}'", rules.display())), "{command}");
        assert!(fs::read_to_string(rules).unwrap().starts_with("# How to review a pull request"));
        assert!(window.rt.state.tab == Tab::Pulls && window.shows("Starting…"), "the page stays");

        let agent = window.home.path().join("data/agent");
        let does = |window: &mut Window, what: &str| {
            let folder = window.home.path().canonicalize().unwrap().join("code/app/.worktrees/review-12");
            fs::write(&agent, format!("{what} {}", folder.display())).unwrap();
            window.rt.state.scan();
        };
        does(&mut window, "works");
        window.wait("the agent", |w| w.shows("Code review: omp is working."));
        let went = window.click_and_open("agent-review");
        assert_eq!(went, ("code/app/.worktrees/review-12".into(), Some("go to".into())));
        window.click("tab-plan");
        window.settle();
        assert!(window.shows("Review of pull request #12"));
        window.pick("pulls");
        window.settle();
        window.click("pull-12");
        window.wait("the button", |w| w.shows("Go to omp"));
        window.settle();

        // Once it is done, what it has written is there.
        pull["threads"] =
            json!({"totalCount": 1, "nodes": [talk("one", 1, false, &["**Bug:** It is lost"])]});
        show(&pull);
        assert!(!window.shows("It is lost"));
        does(&mut window, "asks");
        window.wait("what it found", |w| w.shows("It is lost"));
        assert!(window.shows("Code review: omp is waiting for you.") && window.shows("Agent review"));

        // Another one can't look at what is closed, and none at a stranger's code.
        github.lock().unwrap().known["state"] = json!("closed");
        window.click("agent-review");
        window.wait("the refusal", |w| w.shows("Can't start the review of #12: #12 isn't open anymore"));
        assert!(window.shows("Agent review"));
        pull["is_from_fork"] = json!(true);
        show(&pull);
        window.rt.state.refresh();
        window.until("the fork", |s| s.shown_pull().is_some_and(|opened| opened.about.is_from_fork));
        window.click("agent-review");
        assert!(!window.shows("Starting…") && window.opened().len() == 2);
    }

    #[test]
    fn a_pull_request_shows_what_it_does_to_the_insights_and_leads_to_the_change() {
        let hub = crate::hub::World::new();
        hub.sign_in();
        let function = |name: &str, lines: usize| {
            let body: String = (2..lines).map(|i| format!("    {name}({i});\n")).collect();
            format!("fn {name}() {{\n{body}}}\n")
        };
        let write = |name: &str, text: &str| fs::write(hub.app().join(name), text).unwrap();
        write("a.rs", &function("first", 60));
        write("b.rs", &[function("above", 40), function("grows", 20)].concat());
        hub.commit("Code", "one");
        hub.push_main();
        let base = hub.git(&["rev-parse", "HEAD"]);
        hub.git(&["switch", "-qc", "work"]);
        write("a.rs", &function("first", 59));
        write("b.rs", &[function("above", 40), function("grows", 35)].concat());
        hub.commit("Work", "one");
        hub.make_pull();
        let patch = hub.git(&["diff", &base, "HEAD"]) + "\n";
        let mut pull = pull_with(&[]);
        (pull["commit"], pull["base_commit"]) = (hub.git(&["rev-parse", "HEAD"]).into(), base.clone().into());
        hub.git(&["switch", "-q", "main"]);
        let github = hub.github.clone();
        let show = |pull: &Value| {
            let page = json!({"pull": pull, "pulls": {"totalCount": 1, "nodes": [pull]}});
            github.lock().unwrap().page = Some((page, patch.clone()));
        };
        show(&pull);
        let crate::hub::World { dir: home, sidestack, .. } = hub;
        let env = Env { system_dark: true, scale: 2.0 };
        let state = App::new(Ok(sidestack), RECORD);
        let mut window = Window { home, rt: app(state).headless_runtime((1040.0, 680.0), env) };
        window.until("the first scan", |s| s.projects.is_some());
        window.click("code/app");
        window.pick("pulls");
        window.wait("the list", |w| w.rt.find("pull-12").is_some());
        window.click("pull-12");
        window.wait("the changes", |w| {
            w.rt.find("show-effect").is_some() && !w.rt.state.diff.files().is_empty()
        });

        window.click("show-effect");
        window.wait("the comparison", |w| w.rt.find("effect").is_some());
        window.settle();
        assert!(window.shows("+14 lines of code, and as many of tests as before."));
        assert!(window.shows("Worse: 1 function with more than 30 lines is new or gets longer."));
        assert!(window.shows("20 → 35") && window.shows("As before: Complexity, "));
        // The first line that changed in there, not the top of the file.
        window.click("effect-length-0");
        window.settle();
        let shown = &window.rt.state;
        assert!(shown.shown_pull().unwrap().part == state::PullPart::Changes && shown.marked_file() == 1);
        assert!(window.shows("grows(20);") && window.opened().is_empty());

        // New commits are compared, too, once the page has them. Until then, it stays.
        window.click("show-effect");
        pull["commit"] = base.into();
        show(&pull);
        window.rt.state.refresh();
        window.wait("the other commits", |w| w.shows("It changes nothing that the insights measure."));
    }

    #[test]
    fn a_pull_request_shows_its_threads_below_their_lines() {
        let threads = [
            talk("one", 1, false, &["Why that?"]),
            talk("two", 2, true, &["Settled here"]),
            // This line isn't among the changes.
            talk("far", 90, false, &["Elsewhere"]),
        ];
        let answers = Arc::new(Mutex::new(vec![
            ("GET /api/repos/zoe/alpha/pulls/12 ", PATCH.to_owned()),
            ("/api/graphql", answer_with(&pull_with(&threads))),
        ]));

        let mut window = window_on_github(github(&answers), true);
        window.pick("pulls");
        window.wait("the list", |w| w.shows("1 pull request is open."));
        window.click("pull-12");
        window.wait("the changes", |w| w.rt.find("thread-one").is_some());
        assert!(window.shows("Why that?") && window.rt.find("message").is_some());
        assert!(window.rt.find("thread-far").is_none() && !window.shows("Settled here"));
        window.click("resolved-two");
        window.settle();
        assert!(window.shows("Settled here"));
        window.click("show-talk");
        window.settle();
        assert!(window.shows("Looks fine") && window.shows("Elsewhere") && !window.shows("Why that?"));
        window.click("show-changes");

        // Somebody answers. The page only asks again when the user comes back to it, or wants to.
        let answered = [talk("one", 1, false, &["Why that?", "Because"])];
        answers.lock().unwrap()[1].1 = answer_with(&pull_with(&answered));
        window.rt.state.scan();
        window.until("the scan", |s| !s.is_looking());
        window.settle();
        assert!(!window.shows("Because"));
        window.rt.state.refresh();
        window.wait("the answer", |w| w.shows("Because") && !w.shows("Settled here"));

        // What is there stays when GitHub can't be asked, and it can be left.
        answers.lock().unwrap().clear();
        window.rt.state.refresh();
        window.until("the scan", |s| matches!(&s.pulls.as_ref().unwrap().list, Some(Err(_))));
        assert!(window.shows("Because"));
        window.click("back-from-pull");
        window.settle();
        assert!(window.shows("Can't read the pull requests: GitHub answered 404"));

        // Without the login, nothing of it is left.
        window.rt.update(|s, _| s.disconnect_github());
        window.settle();
        assert!(window.rt.find("connect-github").is_some());
        assert!(!window.home.path().join("data/github.json").exists());
    }

    static SENT: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    /// So high that all settings are in sight.
    const SETTINGS: (f32, f32) = (520.0, 1200.0);

    /// The settings window, with notifications going to [`SENT`].
    fn settings_window() -> Window {
        let outside = Outside {
            notify: Some(|m| SENT.lock().unwrap().push((m.title.clone(), m.body.clone()))),
            ..RECORD
        };
        let mut window = Window::with(outside, REPLY, SETTINGS, |state| {
            let spec = AppSpec {
                setup: Some(App::start),
                poll: Some(|s, _, _| s.receive()),
                ..AppSpec::new("Settings", SETTINGS, || unreachable!(), settings::view)
            };
            spec.with_state(state)
        });
        // The part about commits comes with that, and moves what is below it away from a click.
        window.until("what git says", |s| s.checking.is_on().is_some());
        window
    }

    fn saved(window: &Window) -> Value {
        let file = window.home.path().join(".config/sidestack/config.json");
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    }

    #[test]
    fn settings_are_saved_and_applied_at_once() {
        let mut window = settings_window();
        window.click(&format!("{}-trigger", settings::DAY));
        window.click(&format!("{}-option-monday", settings::DAY));
        let reminder = |w: &Window| w.rt.state.config().unwrap().reminder;
        assert_eq!(reminder(&window).day, Day::Monday);
        window.click("reminder");
        assert!(!reminder(&window).enabled && window.rt.find("reminder-day-trigger").is_none());
        assert_eq!(saved(&window)["reminder"], json!({"day": "monday", "enabled": false}));

        window.click(&format!("{}-trigger", settings::WRITER));
        window.click(&format!("{}-option-local", settings::WRITER));
        let llm = &window.rt.state.config().unwrap().llm;
        assert_eq!((llm.provider, llm.allow_remote), (Provider::Openai, false));
        window.click(&format!("{}-trigger", settings::WRITER));
        window.click(&format!("{}-option-nobody", settings::WRITER));
        assert!(!window.rt.state.has_llm());
        window.click(&format!("{}-trigger", settings::WRITER));
        window.click(&format!("{}-option-claude", settings::WRITER));
        let llm = &window.rt.state.config().unwrap().llm;
        assert_eq!((llm.provider, llm.allow_remote), (Provider::ClaudeCode, true));
        assert!(llm.command.ends_with("/claude"), "unrelated settings are kept");

        window.click("package-folders");
        assert_eq!(
            (&saved(&window)["package_folders"], &saved(&window)["known_holes"]),
            (&json!(true), &Value::Null)
        );
        window.click("package-folders");
        window.click("known-holes");
        assert_eq!(
            (&saved(&window)["package_folders"], &saved(&window)["known_holes"]),
            (&json!(false), &json!(true))
        );
    }

    #[test]
    fn the_user_chooses_in_whose_name_agents_approve() {
        let mut window = settings_window();
        let trigger = format!("{}-trigger", settings::APPROVALS);
        assert!(window.rt.find(&trigger).is_none(), "there is nothing to approve without GitHub");
        window.rt.update(|s, _| {
            s.github.connection = Some(Connection {
                user: Some("zoe".into()),
                app: "zoe-agents".into(),
                repositories: String::new(),
                settings: String::new(),
            });
        });
        window.settle();
        assert!(window.shows("Only you approve them"));
        for (choice, approvals, about) in [
            ("user", Approvals::User, "GitHub then shows it as approved by you"),
            ("app", Approvals::App, "Agents still merge only what you have approved yourself"),
            ("never", Approvals::Never, "Only you approve them"),
        ] {
            window.click(&trigger);
            window.click(&format!("{}-option-{choice}", settings::APPROVALS));
            assert_eq!(saved(&window)["agent_approvals"], choice);
            assert_eq!(window.rt.state.config().unwrap().agent_approvals, approvals);
            assert!(window.shows(about), "{about}");
        }
    }

    #[test]
    fn folders_with_projects_are_added_and_removed() {
        let mut window = settings_window();
        let home = window.home.path().to_owned();
        fs::create_dir_all(home.join("code/one")).unwrap();
        fs::create_dir_all(home.join("tool")).unwrap();
        let keys = |s: &App| -> Vec<String> {
            let mut keys: Vec<_> = s.projects.iter().flatten().map(|f| f.project.key()).collect();
            keys.sort();
            keys
        };
        let add = |window: &mut Window, button: &str, path: &str| {
            window.click(button);
            window.rt.resolve_file_dialog_files(Some(vec![home.join(path)])).unwrap();
            window.settle();
        };
        add(&mut window, "add-folder", "code");
        assert_eq!(saved(&window)["folders"].as_array().unwrap().last(), Some(&json!("~/code")));
        add(&mut window, "add-project", "tool");
        assert_eq!(saved(&window)["projects"], json!(["~/tool"]));
        window.until("the new projects", |s| keys(s).len() == 4);
        let tool = format!("{}/tool", window.home.path().file_name().unwrap().to_str().unwrap());
        assert!(
            keys(&window.rt.state).contains(&"code/one".to_owned()) && keys(&window.rt.state).contains(&tool)
        );

        add(&mut window, "add-project", "code/one");
        assert!(window.shows("~/code/one is inside ~/code"));
        assert_eq!(saved(&window)["projects"], json!(["~/tool"]));

        window.click("remove-~/code");
        window.until("the folder to go", |s| keys(s).len() == 3);
        assert!(window.home.path().join("code/one").exists());
        assert!(window.rt.find("settings-problem").is_none());
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_reported() {
        let mut window = settings_window();
        fs::write(window.home.path().join(".config/sidestack/config.json"), "{ not json").unwrap();
        window.click("reminder");
        assert!(window.rt.find("settings-problem").is_some());
        assert!(window.rt.state.config().unwrap().reminder.enabled);
    }

    #[test]
    fn a_due_reminder_is_sent_once() {
        let mut window = settings_window();
        for file in ["personal/zeta/README.md", "playground/alpha/TODO.md"] {
            let then = std::time::SystemTime::now() - Duration::from_secs(10 * 86_400);
            let file = fs::File::options().write(true).open(window.home.path().join("Projects").join(file));
            file.unwrap().set_modified(then).unwrap();
        }
        let next_week = jiff::ZonedDateTime::now().checked_add(jiff::Span::new().days(7)).unwrap();
        window.rt.state.tick(&next_week);
        window.until("the reminder", |_| !SENT.lock().unwrap().is_empty());
        {
            let sent = SENT.lock().unwrap();
            assert_eq!((sent.len(), sent[0].0.as_str()), (1, "2 projects left hanging"));
            assert!(sent[0].1.contains("zeta: 10 days ago, no git"), "{}", sent[0].1);
        }
        assert!(window.home.path().join("data/reminder.json").exists());

        window.click("remind-now");
        window.until("the one asked for", |s| s.reminder_answer.is_some());
        assert_eq!(SENT.lock().unwrap().len(), 2);
    }
}
