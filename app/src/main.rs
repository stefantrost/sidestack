mod placement;
mod state;
mod terminal;
mod tray;
mod view;

use rune::{AppSpec, Chrome, KeyEvent, MenuItem, Shortcut, Tx};
use rune_kit::shell;
use sidestack_core::Sidestack;

use state::{App, News};

fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    if shell::is_sidebar_toggle(ev) {
        s.sidebar.toggle();
    } else if ev.is_command('r') {
        s.scan();
    } else {
        return false;
    }
    true
}

fn app(state: App) -> rune::App<App> {
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 17.0)), drag_regions: true };
    let outbox = state.outbox();
    let placement = state.placement;
    let mut refresh = MenuItem::new("Refresh", |s: &mut App, _| s.scan()).menu("View");
    if let Ok(shortcut) = "mod+r".parse::<Shortcut>() {
        refresh = refresh.key_equivalent(shortcut);
    }
    let spec = AppSpec {
        setup: Some(App::start),
        poll: Some(|s, _, _| s.receive()),
        on_key: Some(on_key),
        ..AppSpec::new("Sidestack", (1040.0, 680.0), || unreachable!("started with a state"), view::view)
    };
    let app = spec
        .with_state(state)
        .chrome(chrome)
        .menu_item(refresh)
        // The icon in the top bar stays when the window is closed.
        .keep_running()
        .release_gpu_when_closed()
        .on_placement(|s, placement, _| {
            s.placement = Some(placement);
            false
        })
        .on_quit(|s, _| s.quit())
        .on_window_focus(move |event| {
            if event.focused() {
                // Fails only when the window is gone. The focus change itself draws the next frame.
                let _ = outbox.send(News::Focused);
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
    let app = app(App::new(sidestack, terminal::open));
    // Debug builds can draw the window to a file. That needs no icon.
    if !std::env::args().any(|arg| arg == "--snap") {
        let handle = app.handle();
        match tray::new(handle.clone()) {
            Ok(tray) => app.handle().update(|s, _| s.attach(tray, handle)),
            Err(e) => eprintln!("sidestack: no icon in the top bar: {e}"),
        }
    }
    app.run();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use std::{fs, io, thread};

    use rune::{Env, Runtime, TrayItem};
    use sidestack_core::Config;
    use sidestack_core::config::Provider;
    use tempfile::TempDir;

    static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn record(dir: &Path) -> io::Result<()> {
        OPENED.lock().unwrap().push(dir.to_owned());
        Ok(())
    }

    fn refuse(_: &Path) -> io::Result<()> {
        Err(io::Error::other("no such app"))
    }

    struct Window {
        home: TempDir,
        rt: Runtime<App>,
    }

    impl Window {
        /// A window on two projects, whose summaries come from the shell script `claude`.
        fn open(claude: &str, launch: state::Launch) -> Window {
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
            let mut config = Config::default();
            config.llm.provider = Provider::ClaudeCode;
            config.llm.command = command.to_str().unwrap().into();
            config.llm.allow_remote = true;
            let sidestack = Sidestack::new(config, home.path().into(), home.path().join("data"));
            let env = Env { system_dark: true, scale: 2.0 };
            let rt = app(App::new(Ok(sidestack), launch)).headless_runtime((1040.0, 680.0), env);
            let mut window = Window { home, rt };
            window.until("the first scan", |s| s.projects.is_some());
            window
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

        fn shows(&self, text: &str) -> bool {
            self.rt.accessibility_json().to_string().contains(text)
        }
    }

    const REPLY: &str = concat!(
        r#"echo '{"structured_output": {"state": {"text": "Half done.", "sources": ["S1"]}, "#,
        r#""last": {"text": "Planned it.", "sources": ["S1"]}, "#,
        r#""next": [{"text": "Ship it soon", "source": "S1"}]}}'"#,
    );

    #[test]
    fn a_summary_is_written_on_request_and_marked_once_the_project_changes() {
        let mut window = Window::open(REPLY, record);
        window.click("playground/alpha");
        assert!(window.shows("No summary yet.") && window.rt.find("briefing").is_none());
        window.click("write-summary");
        assert!(window.rt.find("writing").is_some());
        window.until("the summary", |s| s.writing.is_empty());
        assert!(window.shows("Half done.") && window.shows("Ship it soon") && window.shows("from TODO.md"));
        assert!(window.rt.find("write-summary").is_none());

        fs::write(window.home.path().join("Projects/playground/alpha/TODO.md"), "- [ ] more").unwrap();
        window.rt.state.scan();
        window.until("the change", |s| s.stored.values().any(|b| !b.current));
        assert!(window.shows("The project changed since this summary.") && window.shows("Half done."));
    }

    #[test]
    fn the_top_bar_menu_lists_work_at_risk() {
        let mut window = Window::open(REPLY, record);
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
    fn a_failed_summary_says_why_and_can_be_retried() {
        let mut window =
            Window::open(r#"echo '{"is_error": true, "result": "Please log in"}'; exit 1"#, record);
        window.click("personal/zeta");
        window.click("write-summary");
        window.until("the failure", |s| s.writing.is_empty());
        assert!(window.shows("Please log in") && window.rt.find("write-summary").is_some());
        window.click("playground/alpha");
        assert!(!window.shows("Please log in"));
    }

    #[test]
    fn the_terminal_opens_in_the_selected_project() {
        let mut window = Window::open(REPLY, record);
        window.click("personal/zeta");
        window.click("open-terminal");
        window.until("the terminal", |_| !OPENED.lock().unwrap().is_empty());
        assert_eq!(*OPENED.lock().unwrap(), [window.home.path().join("Projects/personal/zeta")]);
    }

    #[test]
    fn a_terminal_that_does_not_open_is_reported() {
        let mut window = Window::open(REPLY, refuse);
        window.click("open-terminal");
        window.until("the error", |s| s.error.is_some());
        assert!(window.shows("no such app"));
    }
}
