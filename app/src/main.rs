mod projects;
mod terminal;

use std::io;
use std::path::{Path, PathBuf};

use projects::{GROUPS, Project};
use rune::{AppSpec, Chrome, Cx, El, KeyEvent, ScrollSpec, Tx, col, text};
use rune_kit::shell::{
    self, PaneState, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Markdown, MissingImage};

type Launch = fn(&Path) -> io::Result<()>;

struct App {
    sidebar: PaneState,
    projects: Vec<Project>,
    selected: usize,
    doc: Option<String>,
    error: Option<String>,
    open_terminal: Launch,
}

impl App {
    fn new(root: &Path, open_terminal: Launch) -> App {
        let (projects, error) = match projects::discover(root) {
            Ok(projects) => (projects, None),
            Err(e) => (
                Vec::new(),
                Some(format!("Can't read {}: {e}", root.display())),
            ),
        };
        let mut app = App {
            sidebar: PaneState::new(240.0).range(180.0, 400.0),
            projects,
            selected: 0,
            doc: None,
            error,
            open_terminal,
        };
        if !app.projects.is_empty() {
            app.select(0);
        }
        app
    }

    fn select(&mut self, index: usize) {
        self.selected = index;
        (self.doc, self.error) = match self.projects[index].read_doc() {
            Ok(doc) => (doc, None),
            Err(e) => (None, Some(format!("Can't read this project's docs: {e}"))),
        };
    }

    fn launch_terminal(&mut self) {
        self.error = (self.open_terminal)(&self.projects[self.selected].path)
            .err()
            .map(|e| format!("Can't open a terminal: {e}"));
    }
}

fn init() -> App {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    App::new(&home.join("Projects"), terminal::open)
}

fn sidebar(s: &App, k: &Kit) -> El {
    let mut sidebar = Sidebar::new().label("Projects");
    for group in GROUPS {
        let rows = s
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.group == group)
            .map(|(i, p)| {
                SidebarRow::new(p.name.clone())
                    .selected(i == s.selected)
                    .on_select(move |s: &mut App, _| s.select(i))
                    .build(k)
                    .key(p.key())
            });
        sidebar = sidebar.section(SidebarSection::new(group).rows(rows));
    }
    sidebar.build(k)
}

fn page(s: &App, k: &Kit) -> El {
    let line = |t: String, color| text(t).font(k.ty.body).color(color).wrap();
    let mut body = col().w_full().max_w(760.0).padding(24.0).gap(14.0);
    if let Some(error) = &s.error {
        body = body.child(line(error.clone(), k.c.danger.fg).key("error"));
    }
    let Some(project) = s.projects.get(s.selected) else {
        return body.child(line("No projects found.".into(), k.c.text_muted));
    };
    body = body.child(
        line(project.path.display().to_string(), k.c.text_faint)
            .selectable(true)
            .key("path"),
    );
    body = match &s.doc {
        Some(doc) => body.child(
            Markdown::new(doc.as_str())
                .selectable(true)
                .missing_image(MissingImage::AltText)
                .build(k)
                .key("doc"),
        ),
        None => body.child(line(
            "No README or agent instructions in this project.".into(),
            k.c.text_muted,
        )),
    };
    // Keyed by project, so each page starts at the top.
    let viewport = col()
        .key(format!("page/{}", project.key()))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    k.scroll_bar(viewport)
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let mut toolbar = Toolbar::new();
    if let Some(project) = s.projects.get(s.selected) {
        toolbar = toolbar.title(project.name.clone()).trailing(
            Button::new("Open terminal")
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .on_press(|s: &mut App| s.launch_terminal())
                .build(&k)
                .key("open-terminal"),
        );
    }
    SplitView::new(page(s, &k))
        .sidebar(&s.sidebar, |s: &mut App| &mut s.sidebar, sidebar(s, &k))
        .toolbar(toolbar)
        .titlebar_inset(cx.titlebar_inset())
        .sidebar_toggle(SidebarToggle::new())
        .reduced_motion(cx.is_reduced_motion())
        .build(&k)
}

fn on_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    let toggle = shell::is_sidebar_toggle(ev);
    if toggle {
        s.sidebar.toggle();
    }
    toggle
}

fn main() {
    let chrome = Chrome {
        full_size_content: true,
        traffic_lights: Some((16.0, 17.0)),
        drag_regions: true,
    };
    rune::App::new(AppSpec {
        on_key: Some(on_key),
        ..AppSpec::new("Sidestack", (1040.0, 680.0), init, view)
    })
    .chrome(chrome)
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::fs;

    use rune::{Env, Runtime};

    thread_local! {
        static OPENED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    fn record(dir: &Path) -> io::Result<()> {
        OPENED.with_borrow_mut(|o| o.push(dir.to_owned()));
        Ok(())
    }

    fn refuse(_: &Path) -> io::Result<()> {
        Err(io::Error::other("no such app"))
    }

    fn fixture(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("sidestack-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "personal/zeta",
            "personal/Alpha",
            "personal/.hidden",
            "playground/empty",
            "work/client",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("personal/notes.txt"), "not a project").unwrap();
        fs::write(root.join("personal/zeta/AGENTS.md"), "agents").unwrap();
        fs::write(root.join("personal/zeta/README.md"), "# Zeta").unwrap();
        fs::write(root.join("personal/Alpha/CLAUDE.md"), "claude").unwrap();
        root
    }

    fn runtime(app: App) -> Runtime<App> {
        let mut rt = Runtime::new(
            app,
            view,
            (1040.0, 680.0),
            Env {
                system_dark: true,
                scale: 2.0,
            },
        );
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn only_folders_in_side_project_groups_are_listed() {
        let root = fixture("discover");
        let keys: Vec<_> = projects::discover(&root)
            .unwrap()
            .iter()
            .map(Project::key)
            .collect();
        assert_eq!(
            keys,
            ["personal/Alpha", "personal/zeta", "playground/empty"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clicking_a_project_shows_its_best_doc_and_opens_its_terminal() {
        let root = fixture("click");
        let mut rt = runtime(App::new(&root, record));
        assert_eq!(rt.state.doc.as_deref(), Some("claude"));
        click(&mut rt, "personal/zeta");
        assert_eq!(rt.state.doc.as_deref(), Some("# Zeta"));
        click(&mut rt, "open-terminal");
        assert_eq!(OPENED.take(), [root.join("personal/zeta")]);
        click(&mut rt, "playground/empty");
        assert_eq!(rt.state.doc, None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failures_are_shown_on_the_page() {
        let root = fixture("fail");
        let mut rt = runtime(App::new(&root, refuse));
        click(&mut rt, "open-terminal");
        assert!(rt.find("error").is_some());
        fs::remove_dir_all(&root).unwrap();
        click(&mut rt, "personal/zeta");
        assert!(rt.find("error").is_some());
        assert_eq!(rt.state.doc, None);
    }
}
