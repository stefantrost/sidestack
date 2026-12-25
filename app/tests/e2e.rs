//! The real app from click to command: its own process, without a screen, in a made-up home folder.
//! Stand-ins take the place of everything it would open, and note how they were called.
#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(40);

struct World {
    home: TempDir,
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // It may have ended already.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl World {
    /// A home folder with the project `personal/app`.
    fn new() -> World {
        let world = World { home: tempfile::tempdir().unwrap() };
        world.write("Projects/personal/app/README.md", "# App");
        world.program("Applications/Tern.app/Contents/MacOS/tern", TERN);
        world.program("stubs/open", r#"echo "open $*" >> "$HOME/calls""#);
        // Its first two arguments are the script.
        world.program("stubs/osascript", r#"shift 2; echo "ghostty $*" >> "$HOME/calls""#);
        // No agent of the computer the test runs on is looked at.
        world.program("stubs/ps", "exit 0");
        for agent in ["omp", "claude", "opencode", "hermes"] {
            world.program(&format!(".local/bin/{agent}"), "exit 1");
        }
        fs::create_dir_all(world.path("Applications/Ghostty.app")).unwrap();
        world
    }

    fn path(&self, path: &str) -> PathBuf {
        // Agents report their folder with links resolved.
        self.home.path().canonicalize().unwrap().join(path)
    }

    /// The file that tells agents how to do tickets.
    fn rules(&self) -> String {
        self.path("Library/Application Support/sidestack/ticket-rules.md").display().to_string()
    }

    fn app(&self) -> PathBuf {
        self.path("Projects/personal/app")
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let file = self.path(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        file
    }

    fn program(&self, path: &str, script: &str) -> PathBuf {
        let file = self.write(path, &format!("#!/bin/sh\n{script}\n"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    fn claude_session(&self, id: &str, day: u32) {
        let folder: String = self.app().to_str().unwrap().replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let line = |role: &str| {
            json!({"type": role, "timestamp": format!("2026-02-{day:02}T10:00:00Z"), "cwd": self.app(),
                   "message": {"role": role, "content": format!("Plan {id}")}})
        };
        let text = format!("{}\n{}\n", line("user"), line("assistant"));
        self.write(&format!(".claude/projects/{folder}/{id}.jsonl"), &text);
    }

    fn opencode_session(&self, id: &str) {
        let file = self.write(".local/share/opencode/opencode.db", "");
        let sql = format!(
            r#"CREATE TABLE session_v2 (id, directory, title, time_updated, parent_id, time_busy, time_idle);
               CREATE TABLE session_message (id, session_id, type, data, time_created, seq);
               CREATE TABLE session_part (message_id, ordinal, type, data);
               INSERT INTO session_v2 VALUES ('{id}', '{}', 'Old idea', 1767261600000, NULL, 1, 2);
               INSERT INTO session_message VALUES
                 (1, '{id}', 'user', '{{"text": "Try it"}}', 1767261600000, 1),
                 (2, '{id}', 'assistant', '{{"content": []}}', 1767261600000, 2);
               INSERT INTO session_part VALUES (2, 0, 'text', '{{"type": "text", "text": "Done"}}');"#,
            self.app().display()
        );
        assert!(Command::new("/usr/bin/sqlite3").arg(file).arg(sql).status().unwrap().success());
    }

    /// Starts the app and clicks `keys` in turn, each once it is on screen.
    fn click(&self, keys: &[&str]) -> Running {
        let steps = keys.iter().enumerate();
        let steps = steps.map(|(i, key)| json!({"t": 1.0 + i as f64 * 0.5, "key": key, "wait_s": 20}));
        self.play(steps.collect())
    }

    fn play(&self, steps: Vec<Value>) -> Running {
        let script = self.write("clicks.json", &Value::from(steps).to_string());
        let app = Command::new(env!("CARGO_BIN_EXE_sidestack-app"))
            .args(["--realtime", "--at", "60", "--size", "1040x860", "--snap"])
            .arg(self.path("window.png"))
            .arg("--script")
            .arg(script)
            .env_clear()
            .env("HOME", self.path(""))
            .env("PATH", format!("{}:/usr/bin:/bin", self.path("stubs").display()))
            // A tmux server of the test's own.
            .env("TMUX_TMPDIR", self.path(""))
            .stdout(Stdio::null())
            .stderr(fs::File::create(self.path("errors")).unwrap())
            .spawn();
        Running(app.unwrap())
    }

    /// Waits until the stand-ins were called like this, and in no other way.
    fn expect(&self, mut app: Running, calls: &[String]) {
        let read = |file: &str| fs::read_to_string(self.path(file)).unwrap_or_default();
        let start = Instant::now();
        while read("calls").lines().count() < calls.len() {
            let ended = app.0.try_wait().unwrap();
            assert!(
                ended.is_none() && start.elapsed() < LIMIT,
                "called only:\n{}\nended: {ended:?}\n{}",
                read("calls"),
                read("errors")
            );
            thread::sleep(Duration::from_millis(20));
        }
        // Time for a call too many.
        thread::sleep(Duration::from_millis(300));
        assert_eq!(read("calls").lines().collect::<Vec<_>>(), calls);
    }

    fn in_tern(&self, command: &str) -> Vec<String> {
        vec![
            "open -a Tern".into(),
            format!("tern new tab --json --cwd {}", self.app().display()),
            "tern focus 7".into(),
            format!("tern run 7 {command}"),
        ]
    }
}

/// Runs tmux with the server of `world`.
fn tmux(world: &World, args: &[&str]) -> String {
    let tmux = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux", "/usr/bin/tmux"];
    let tmux = tmux.into_iter().find(|path| Path::new(path).exists()).expect("this test needs tmux");
    let out = Command::new(tmux)
        .args(args)
        .env("TMUX_TMPDIR", world.path(""))
        .env("HOME", world.path(""))
        .env_remove("TMUX")
        .output();
    String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
}

struct Tmux<'a>(&'a World);

impl Drop for Tmux<'_> {
    fn drop(&mut self) {
        tmux(self.0, &["kill-server"]);
    }
}

const TERN: &str = r#"case "$1" in
    agents) sleep "$(cat "$HOME/delay" 2>/dev/null || echo 0)"
        cat "$HOME/agents.json" 2>/dev/null || echo '[]'
        exit ;;
    new) echo '{"block": 7}' ;;
esac
echo "tern $*" >> "$HOME/calls""#;

fn wait_for(file: &Path) -> String {
    let start = Instant::now();
    loop {
        match fs::read_to_string(file) {
            Ok(text) => return text,
            Err(e) => assert!(start.elapsed() < LIMIT, "{}: {e}", file.display()),
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_old_session_of_another_agent_can_be_continued() {
    let world = World::new();
    for (id, day) in [("aa-1", 1), ("aa-2", 2), ("aa-3", 3), ("aa-4", 4)] {
        world.claude_session(id, day);
    }
    world.opencode_session("ses_1");
    let app = world.click(&["personal/app", "tab-history", "continue-ses_1"]);
    world.expect(app, &world.in_tern("opencode --session ses_1"));
}

#[test]
fn the_main_button_continues_the_newest_session() {
    let world = World::new();
    world.claude_session("aa-1", 1);
    world.opencode_session("ses_1");
    let command = format!("claude --resume aa-1 --append-system-prompt-file '{}'", world.rules());
    world.expect(world.click(&["personal/app", "resume"]), &world.in_tern(&command));
}

#[test]
fn an_agent_never_used_in_the_project_can_be_started_in_the_other_terminal() {
    let world = World::new();
    world.claude_session("aa-1", 1);
    let choose = ["terminal-trigger", "terminal-option-Ghostty"];
    let start = ["new-session-trigger", "new-hermes"];
    let app = world.click(&[&["personal/app"][..], &choose, &start].concat());
    world.expect(app, &[format!("ghostty {} hermes", world.app().display())]);
    let config = fs::read_to_string(world.path(".config/sidestack/config.json")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&config).unwrap(), json!({"terminal": "ghostty"}));
}

#[test]
fn a_running_agent_is_shown_instead_of_started_again() {
    let world = World::new();
    world.claude_session("aa-1", 1);
    let agents = json!([{"pane": 9, "cwd": world.app(), "state": "waiting", "command": "claude"}]);
    world.write("agents.json", &agents.to_string());
    // The click comes before the app knows about the agent.
    world.write("delay", "4");
    let app = world.click(&["personal/app", "resume"]);
    world.expect(app, &["tern focus 9".into(), "open -a Tern".into()]);
}

#[test]
fn a_summary_is_written_and_the_repository_page_opens() {
    let world = World::new();
    let git = |args: &[&str]| {
        let git = Command::new("/usr/bin/git").arg("-C").arg(world.app()).args(args).status().unwrap();
        assert!(git.success());
    };
    git(&["init", "--quiet"]);
    git(&["remote", "add", "origin", "git@github.com:someone/app.git"]);
    let summary = json!({"structured_output": {
        "state": {"text": "Half done.", "sources": ["S1"]},
        "last": {"text": "Planned it.", "sources": ["S1"]},
        "next": []}});
    world.claude_session("aa-1", 1);
    let claude = world.program("claude", &format!("cat > /dev/null\necho '{summary}'"));
    let llm = json!({"llm": {"provider": "claude-code", "command": claude, "allow_remote": true}});
    world.write(".config/sidestack/config.json", &llm.to_string());

    let app =
        world.click(&["personal/app", "tab-README.md", "tab-summary", "write-summary", "briefing", "browse"]);
    world.expect(app, &["open https://github.com/someone/app".into()]);
    let briefings = world.path("Library/Application Support/sidestack/briefings");
    let file = fs::read_dir(&briefings).unwrap().next().unwrap().unwrap().path();
    let file = if file.is_dir() { fs::read_dir(file).unwrap().next().unwrap().unwrap().path() } else { file };
    assert!(wait_for(&file).contains("Half done."));
}

#[test]
fn links_in_the_readme_open_in_the_browser_and_in_nvim() {
    let world = World::new();
    world.write(
        "Projects/personal/app/README.md",
        "See the [page](https://a.dev/x) and [a guide](docs/a.md).",
    );
    world.write("Projects/personal/app/docs/a.md", "");
    let app = world.click(&["personal/app", "tab-README.md", "https://a.dev/x", "docs/a.md"]);
    let calls = [vec!["open https://a.dev/x".into()], world.in_tern("nvim -- 'docs/a.md'")].concat();
    world.expect(app, &calls);
}

#[test]
fn an_agent_in_the_terminal_tab_outlives_the_app() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
    world.write(".config/sidestack/config.json", r#"{"terminal": "sidestack"}"#);
    world.write(".zshrc", "PATH=$HOME/.local/bin:$PATH");
    world.write(".bash_profile", "PATH=$HOME/.local/bin:$PATH");
    // Goes on until it gets two lines, and notes them.
    let claude = r#"seq 200; printf '\033[2J\033[Hword'; echo "claude $*" >> "$HOME/calls"
                    for i in 1 2; do read line; echo "got $line" >> "$HOME/calls"; done; read line"#;
    world.program(".local/bin/claude", claude);
    let started = format!("claude --resume aa-1 --append-system-prompt-file {}", world.rules());
    world.expect(world.click(&["personal/app", "resume", "tab-terminal"]), std::slice::from_ref(&started));
    assert_eq!(tmux(&world, &["list-sessions", "-F", "#{session_name}"]), "personal/app\n");

    // The app was closed. Started again, it shows the same agent and passes on what is typed.
    let app = world.play(vec![
        json!({"t": 1.0, "key": "personal/app", "wait_s": 20}),
        json!({"t": 1.5, "key": "tab-terminal", "wait_s": 20}),
        json!({"t": 3.0, "type": "type", "text": "it's ünïcode"}),
        json!({"t": 4.0, "type": "key", "name": "Enter"}),
        // tmux has the mouse here, and copies what is selected.
        json!({"t": 5.0, "type": "drag", "x": 281, "y": 259, "dx": 33, "dy": 0}),
        json!({"t": 6.0, "type": "key", "name": "v", "cmd": true}),
        json!({"t": 6.5, "type": "key", "name": "Enter"}),
        json!({"t": 7.5, "type": "wheel", "x": 400, "y": 400, "dy": 100}),
    ]);
    let start = Instant::now();
    let scrolled = ["display-message", "-p", "-t", "personal/app", "#{scroll_position}"];
    while !tmux(&world, &scrolled).trim().parse().is_ok_and(|lines: u32| lines > 0) {
        assert!(start.elapsed() < LIMIT, "the wheel didn't scroll back");
        thread::sleep(Duration::from_millis(50));
    }
    world.expect(app, &[started, "got it's ünïcode".into(), "got word".into()]);
}

#[test]
fn an_agent_already_in_tmux_shows_in_the_tab_and_takes_the_mouse_and_clipboard() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
    world.write(".config/sidestack/config.json", r#"{"terminal": "sidestack"}"#);
    let claude = r#"printf '\033[2J\033[Hword https://a.dev/x'; read line; echo "got $line" >> "$HOME/calls"; read line"#;
    let claude = world.program(".local/bin/claude", claude);
    tmux(
        &world,
        &["new-session", "-d", "-s", "elsewhere", "-x", "80", "-y", "24", "-c"]
            .into_iter()
            .chain([world.app().to_str().unwrap(), "/bin/sh", claude.to_str().unwrap()])
            .collect::<Vec<_>>(),
    );
    let pane = tmux(&world, &["list-panes", "-a", "-F", "#{pane_pid} #{pane_tty}"]);
    let (pid, tty) = pane.trim().split_once(" /dev/").unwrap();
    world.program("stubs/ps", &format!("echo '{pid} 1 {tty} {}'", claude.display()));

    // The screen's first line is at y 259, a column is about 8 wide.
    let app = world.play(vec![
        json!({"t": 1.0, "key": "personal/app", "wait_s": 20}),
        json!({"t": 1.5, "key": "resume", "wait_s": 20}),
        json!({"t": 2.0, "type": "move", "key": "tab-terminal", "wait_s": 20}),
        json!({"t": 4.0, "hold": "cmd"}),
        json!({"t": 4.2, "type": "click", "x": 370, "y": 259}),
        json!({"t": 4.5, "hold": ""}),
        json!({"t": 5.0, "type": "drag", "x": 281, "y": 259, "dx": 25, "dy": 0}),
        json!({"t": 5.7, "type": "key", "name": "c", "cmd": true}),
        json!({"t": 6.0, "type": "key", "name": "v", "cmd": true}),
        json!({"t": 6.5, "type": "ime", "commit": "é"}),
        json!({"t": 7.0, "type": "key", "name": "Enter"}),
    ]);
    world.expect(app, &["open https://a.dev/x".into(), "got wordé".into()]);
    assert_eq!(
        tmux(&world, &["list-sessions", "-F", "#{session_name}"]),
        "elsewhere\n",
        "nothing was started"
    );
}

#[test]
fn a_groups_name_does_not_end_up_in_the_terminal() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write(".zshrc", "");
    world.write(".bash_profile", "");
    let window = world.play(vec![
        json!({"t": 1.0, "key": "personal/app", "wait_s": 20}),
        json!({"t": 1.5, "type": "key", "name": "j", "cmd": true}),
        json!({"t": 2.0, "type": "move", "key": "terminal-below", "wait_s": 20}),
        json!({"t": 4.0, "type": "type", "text": "echo "}),
        json!({"t": 5.0, "type": "secondary-click", "key": "personal/app"}),
        json!({"t": 5.5, "key": "to-new-group", "wait_s": 20}),
        json!({"t": 6.0, "type": "move", "key": "new-group-name", "wait_s": 20}),
        json!({"t": 6.5, "type": "type", "text": "Work"}),
        json!({"t": 7.5, "type": "key", "name": "Enter"}),
        json!({"t": 8.0, "type": "move", "key": "group-Work", "wait_s": 20}),
        // Without another click, the terminal has the keys again.
        json!({"t": 8.5, "type": "type", "text": "on >> ~/calls"}),
        json!({"t": 9.5, "type": "key", "name": "Enter"}),
    ]);
    world.expect(window, &["on".into()]);
    let file = world.path("Library/Application Support/sidestack/arrangement.json");
    let saved: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(saved["groups"], json!([{"name": "Work", "closed": false, "projects": ["personal/app"]}]));
}

#[test]
fn a_ticket_goes_from_the_field_to_the_file_to_an_agent() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write(".config/sidestack/config.json", r#"{"terminal": "sidestack"}"#);
    world.write(".zshrc", "PATH=$HOME/.local/bin:$PATH");
    world.write(".bash_profile", "PATH=$HOME/.local/bin:$PATH");
    world.program(".local/bin/omp", r#"echo "omp $*" >> "$HOME/calls""#);
    let window = world.play(vec![
        json!({"t": 1.0, "key": "personal/app", "wait_s": 20}),
        json!({"t": 1.5, "type": "key", "name": "j", "cmd": true}),
        json!({"t": 2.0, "type": "move", "key": "terminal-below", "wait_s": 20}),
        json!({"t": 3.5, "key": "tab-plan", "wait_s": 20}),
        json!({"t": 4.5, "key": "new-ticket", "wait_s": 20}),
        // The terminal next to it must not get this, and the shell must not change it later.
        json!({"t": 5.0, "type": "type", "text": "It's `rm x` for $HOME!"}),
        json!({"t": 6.5, "type": "key", "name": "Enter"}),
        json!({"t": 7.5, "key": "start-ticket", "wait_s": 20}),
    ]);
    let title = "It's `rm x` for $HOME!";
    let start = Instant::now();
    while !world.path("calls").exists() {
        assert!(start.elapsed() < LIMIT, "the agent wasn't started");
        thread::sleep(Duration::from_millis(20));
    }
    let list = fs::read_to_string(world.app().join("TODO.md")).unwrap();
    assert_eq!(list, format!("# To do\n\n## Next\n\n- [ ] {title}\n\n## New\n"));
    drop(window);
    let called = fs::read_to_string(world.path("calls")).unwrap();
    assert!(called.starts_with(&format!("omp Do this ticket from TODO.md: \"{title}\". Do")), "{called}");
    assert!(called.ends_with(&format!(" --append-system-prompt {}\n", world.rules())), "{called}");
    assert_eq!(called.lines().count(), 1);
    assert!(fs::read_to_string(world.rules()).unwrap().starts_with("# How to do tickets"));
}

#[test]
fn the_ideas_are_edited_in_nvim_and_the_list_is_back_when_it_ends() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write(".config/sidestack/config.json", r#"{"terminal": "sidestack"}"#);
    world.write(".zshrc", "PATH=$HOME/.local/bin:$PATH");
    world.write(".bash_profile", "PATH=$HOME/.local/bin:$PATH");
    // Adds an idea once it gets a line.
    let nvim = r#"echo "nvim $* in $PWD" >> "$HOME/calls"
                  read line; echo "- [ ] $line" >> "$1"; echo "got $line" >> "$HOME/calls""#;
    world.program(".local/bin/nvim", nvim);
    let click = |t: f64, key: &str| json!({"t": t, "key": key, "wait_s": 20});
    let window = world.play(vec![
        click(1.0, "ideas"),
        click(1.5, "new-ticket"),
        json!({"t": 2.0, "type": "type", "text": "Map"}),
        json!({"t": 2.8, "type": "key", "name": "Enter"}),
        click(3.5, "edit-ideas"),
        json!({"t": 4.0, "type": "move", "key": "ideas-file", "wait_s": 20}),
        // Shown again, it is the same one.
        click(6.0, "edit-ideas"),
        json!({"t": 6.5, "type": "move", "key": "tick-Map", "wait_s": 20}),
        click(7.0, "edit-ideas"),
        json!({"t": 7.5, "type": "move", "key": "ideas-file", "wait_s": 20}),
        json!({"t": 9.0, "type": "type", "text": "Timer"}),
        json!({"t": 10.0, "type": "key", "name": "Enter"}),
        click(11.0, "tick-Timer"),
    ]);
    let data = world.path("Library/Application Support/sidestack");
    let calls = [format!("nvim ideas.md in {}", data.display()), "got Timer".into()];
    let start = Instant::now();
    let done = "# Ideas\n\n- [ ] Map\n- [x] Timer\n";
    while fs::read_to_string(data.join("ideas.md")).unwrap_or_default() != done {
        assert!(start.elapsed() < LIMIT, "the list didn't come back");
        thread::sleep(Duration::from_millis(20));
    }
    world.expect(window, &calls);
    assert_eq!(tmux(&world, &["list-sessions", "-F", "#{session_name}"]), "", "nothing is left running");
}

#[test]
fn the_split_shows_each_projects_shell_next_to_its_page() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write("Projects/personal/other/README.md", "# Other");
    world.write(".zshrc", "");
    world.write(".bash_profile", "");
    let click = |t: f64, key: &str| json!({"t": t, "key": key, "wait_s": 20});
    let press = |t: f64, name: &str| json!({"t": t, "type": "key", "name": name, "cmd": true});
    let write = |t: f64, text: &str| json!({"t": t, "type": "type", "text": text});
    let enter = |t: f64| json!({"t": t, "type": "key", "name": "Enter"});
    let (app, other) = (world.app().display().to_string(), world.path("Projects/personal/other"));

    let window = world.play(vec![
        // The key opens a shell here, whichever terminal is chosen for the buttons.
        click(1.0, "personal/app"),
        press(1.5, "j"),
        json!({"t": 2.0, "type": "move", "key": "terminal-below", "wait_s": 20}),
        write(4.0, "pwd >> ~/calls"),
        enter(4.8),
        click(5.5, "personal/other"),
        press(6.0, "j"),
        write(8.0, "pwd >> ~/calls"),
        enter(8.8),
        // Back to the first one, in a split that didn't change its size.
        click(9.5, "personal/app"),
        write(11.0, "echo back $PWD >> ~/calls"),
        enter(12.0),
        // Text of the page can be copied while the terminal gets the keys.
        write(13.0, "echo "),
        json!({"t": 13.5, "type": "triple-click", "key": "path"}),
        press(14.5, "c"),
        press(15.0, "v"),
        write(15.5, " >> ~/calls"),
        enter(16.3),
        // Closed and opened, it is the same shell.
        write(17.0, "x=same"),
        enter(17.5),
        press(18.0, "j"),
        click(18.5, "tab-terminal"),
        click(19.5, "split-beside"),
        json!({"t": 20.0, "type": "move", "key": "terminal-beside", "wait_s": 20}),
        write(21.0, "echo $x >> ~/calls; exit"),
        enter(22.0),
        // The split closed with its shell. The other project still has one.
        click(23.5, "split-below"),
        write(25.5, "echo new$x >> ~/calls"),
        enter(26.5),
    ]);
    let calls =
        [app.clone(), other.display().to_string(), format!("back {app}"), app, "same".into(), "new".into()];
    world.expect(window, &calls);
    let windows = tmux(&world, &["list-windows", "-a", "-F", "#{session_name}"]);
    let mut windows: Vec<_> = windows.lines().collect();
    windows.sort();
    assert_eq!(windows, ["personal/app", "personal/other"]);
}
