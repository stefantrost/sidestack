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
        world.write(".config/sidestack/config.json", r#"{"folders": ["~/Projects/personal"]}"#);
        world.program("stubs/open", r#"echo "open $*" >> "$HOME/calls""#);
        // No agent of the computer the test runs on is looked at.
        world.program("stubs/ps", "exit 0");
        for program in ["omp", "claude", "opencode", "hermes", "nvim"] {
            let note = format!(r#"echo "{program}${{*:+ $*}} in $PWD" >> "$HOME/calls""#);
            world.program(&format!(".local/bin/{program}"), &note);
        }
        // For whichever shell tmux starts.
        for profile in [".zshrc", ".bash_profile"] {
            world.write(profile, "PATH=$HOME/.local/bin:$PATH");
        }
        world
    }

    /// Runs the script `claude` as Claude Code in a tmux session that Sidestack didn't start. Looking for
    /// agents takes `delay` seconds.
    fn claude_in_tmux(&self, claude: &str, delay: u32) {
        let claude = self.program(".local/bin/claude", claude);
        tmux(
            self,
            &["new-session", "-d", "-s", "elsewhere", "-x", "80", "-y", "24", "-c"]
                .into_iter()
                .chain([self.app().to_str().unwrap(), "/bin/sh", claude.to_str().unwrap()])
                .collect::<Vec<_>>(),
        );
        let pane = tmux(self, &["list-panes", "-a", "-F", "#{pane_pid} #{pane_tty}"]);
        let (pid, tty) = pane.trim().split_once(" /dev/").unwrap();
        self.program("stubs/ps", &format!("sleep {delay}; echo '{pid} 1 {tty} {}'", claude.display()));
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

    /// Starts the app and clicks `keys` in turn, each once it is on screen. What starts with `menu:` is an
    /// item of the menu bar.
    fn click(&self, keys: &[&str]) -> Running {
        let step = |(i, key): (usize, &&str)| {
            let time = 1.0 + i as f64 * 0.5;
            match key.strip_prefix("menu:") {
                Some(item) => json!({"t": time, "menu": item}),
                None => json!({"t": time, "key": key, "wait_s": 20}),
            }
        };
        self.play(keys.iter().enumerate().map(step).collect())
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

    /// What a stand-in notes when `command` runs in the project.
    fn in_app(&self, command: &str) -> String {
        format!("{command} in {}", self.app().display())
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

#[test]
fn an_old_session_of_another_agent_can_be_continued() {
    let world = World::new();
    let _server = Tmux(&world);
    for (id, day) in [("aa-1", 1), ("aa-2", 2), ("aa-3", 3), ("aa-4", 4)] {
        world.claude_session(id, day);
    }
    world.opencode_session("ses_1");
    let app = world.click(&["personal/app", "tab-history", "continue-ses_1"]);
    world.expect(app, &[world.in_app("opencode --session ses_1")]);
}

#[test]
fn the_main_button_continues_the_newest_session() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
    world.opencode_session("ses_1");
    let command = format!("claude --resume aa-1 --append-system-prompt-file {}", world.rules());
    world.expect(world.click(&["personal/app", "resume"]), &[world.in_app(&command)]);
}

#[test]
fn an_agent_never_used_in_the_project_can_be_started() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
    let app = world.click(&["personal/app", "menu:new-hermes"]);
    world.expect(app, &[world.in_app("hermes")]);
}

#[test]
fn a_running_agent_is_shown_instead_of_started_again() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
    // The click comes before the app knows about the agent.
    world.claude_in_tmux("read line", 4);
    let _app = world.click(&["personal/app", "resume"]);
    let start = Instant::now();
    while tmux(&world, &["list-clients", "-F", "#{session_name}"]) != "elsewhere\n" {
        assert!(start.elapsed() < LIMIT, "the agent isn't shown");
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(tmux(&world, &["list-sessions", "-F", "#{session_name}"]), "elsewhere\n");
}

#[test]
fn a_readme_is_written_and_the_repository_page_opens() {
    let world = World::new();
    let readme = world.app().join("README.md");
    fs::remove_file(&readme).unwrap();
    world.write("Projects/personal/app/main.py", "print('hi')");
    let git = |args: &[&str]| {
        let git = Command::new("/usr/bin/git").arg("-C").arg(world.app()).args(args).status().unwrap();
        assert!(git.success());
    };
    git(&["init", "--quiet"]);
    git(&["remote", "add", "origin", "git@github.com:someone/app.git"]);
    let reply = json!({"structured_output": {"readme": "# App\n\nSays hi."}});
    let claude = world.program("claude", &format!("grep -q main.py && printf '%s\\n' '{reply}'"));
    let llm = json!({"provider": "claude-code", "command": claude, "allow_remote": true});
    let config = json!({"folders": ["~/Projects/personal"], "llm": llm});
    world.write(".config/sidestack/config.json", &config.to_string());

    let app = world.click(&["personal/app", "tab-readme", "write-readme", "doc", "menu:browse"]);
    world.expect(app, &["open https://github.com/someone/app".into()]);
    assert_eq!(fs::read_to_string(readme).unwrap(), "# App\n\nSays hi.\n");
}

#[test]
fn links_in_the_readme_open_in_the_browser_and_in_nvim() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write(
        "Projects/personal/app/README.md",
        "See the [page](https://a.dev/x) and [a guide](docs/a.md).",
    );
    world.write("Projects/personal/app/docs/a.md", "");
    let app = world.click(&["personal/app", "tab-readme", "https://a.dev/x", "docs/a.md"]);
    world.expect(app, &["open https://a.dev/x".into(), world.in_app("nvim -- docs/a.md")]);
}

#[test]
fn an_agent_in_the_terminal_tab_outlives_the_app() {
    let world = World::new();
    let _server = Tmux(&world);
    world.claude_session("aa-1", 1);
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
        json!({"t": 5.0, "type": "drag", "x": 281, "y": 65, "dx": 33, "dy": 0}),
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
    let claude = r#"printf '\033[2J\033[Hword https://a.dev/x'; read line; echo "got $line" >> "$HOME/calls"; read line"#;
    world.claude_in_tmux(claude, 0);

    // The screen's first line is at y 65, a column is about 8 wide.
    let app = world.play(vec![
        json!({"t": 1.0, "key": "personal/app", "wait_s": 20}),
        json!({"t": 1.5, "key": "resume", "wait_s": 20}),
        json!({"t": 2.0, "type": "move", "key": "tab-terminal", "wait_s": 20}),
        json!({"t": 4.0, "hold": "cmd"}),
        json!({"t": 4.2, "type": "click", "x": 370, "y": 65}),
        json!({"t": 4.5, "hold": ""}),
        json!({"t": 5.0, "type": "drag", "x": 281, "y": 65, "dx": 25, "dy": 0}),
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
fn two_agents_get_a_branch_a_folder_and_a_tab_each() {
    let world = World::new();
    let _server = Tmux(&world);
    world.write("Projects/personal/app/TODO.md", "## Next\n\n- [ ] Add login\n- [ ] Fix the menu\n");
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let out = Command::new("git").args(who).args(args).current_dir(world.app()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-qb", "main"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "First"]);

    let app = world.click(&["personal/app", "tab-plan", "start-ticket", "tab-plan", "start-ticket"]);
    let call = |ticket: &str, name: &str| {
        let message = format!(
            "Do this ticket from TODO.md: \"{ticket}\". Do only this one, and keep to Sidestack's instructions for tickets."
        );
        let folder = world.app().join(".worktrees").join(name);
        format!("omp {message} --append-system-prompt {} in {}", world.rules(), folder.display())
    };
    world.expect(app, &[call("Add login", "add-login"), call("Fix the menu", "fix-the-menu")]);
    assert_eq!(tmux(&world, &["list-windows", "-a", "-F", "#{window_name}"]), "add-login\nfix-the-menu\n");
    assert_eq!(git(&["branch", "--format=%(refname:short)"]), "add-login\nfix-the-menu\nmain\n");
    assert_eq!(git(&["status", "--porcelain", "--branch"]), "## main\n");
}

#[test]
fn a_ticket_goes_from_the_field_to_the_file_to_an_agent() {
    let world = World::new();
    let _server = Tmux(&world);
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
    let click = |t: f64, key: &str| json!({"t": t, "key": key, "wait_s": 20});
    let press = |t: f64, name: &str| json!({"t": t, "type": "key", "name": name, "cmd": true});
    let write = |t: f64, text: &str| json!({"t": t, "type": "type", "text": text});
    let enter = |t: f64| json!({"t": t, "type": "key", "name": "Enter"});
    let (app, other) = (world.app().display().to_string(), world.path("Projects/personal/other"));

    let window = world.play(vec![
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
        click(12.5, "tab-readme"),
        write(13.0, "echo "),
        json!({"t": 13.5, "type": "triple-click", "key": "doc"}),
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
    let back = format!("back {app}");
    let calls = [app, other.display().to_string(), back, "App".into(), "same".into(), "new".into()];
    world.expect(window, &calls);
    let windows = tmux(&world, &["list-windows", "-a", "-F", "#{session_name}"]);
    let mut windows: Vec<_> = windows.lines().collect();
    windows.sort();
    assert_eq!(windows, ["personal/app", "personal/other"]);
}
