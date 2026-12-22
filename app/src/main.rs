mod terminal;

use std::io;
use std::path::Path;

use rune::{AppSpec, Chrome, Cx, El, KeyEvent, ScrollSpec, Tx, col, text};
use rune_kit::shell::{
    self, PaneState, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Markdown, MissingImage};
use sidestack_core::{Project, Sidestack, docs};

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
    fn new(projects: anyhow::Result<Vec<Project>>, open_terminal: Launch) -> App {
        let (projects, error) = match projects {
            Ok(projects) => (projects, None),
            Err(e) => (Vec::new(), Some(format!("Can't list projects: {e:#}"))),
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
        (self.doc, self.error) = match docs::main_doc(&self.projects[index].path) {
            Ok(doc) => (doc.map(|d| d.text), None),
            Err(e) => (None, Some(format!("Can't read this project's docs: {e:#}"))),
        };
    }

    fn launch_terminal(&mut self) {
        self.error = (self.open_terminal)(&self.projects[self.selected].path)
            .err()
            .map(|e| format!("Can't open a terminal: {e}"));
    }
}

fn init() -> App {
    App::new(Sidestack::load().and_then(|s| s.projects()), terminal::open)
}

fn sidebar(s: &App, k: &Kit) -> El {
    let mut sidebar = Sidebar::new().label("Projects");
    let mut index = 0;
    for group in s.projects.chunk_by(|a, b| a.group == b.group) {
        let rows = group.iter().map(|p| {
            let i = index;
            index += 1;
            SidebarRow::new(p.name.clone())
                .selected(i == s.selected)
                .on_select(move |s: &mut App, _| s.select(i))
                .build(k)
                .key(p.key())
        });
        sidebar = sidebar.section(SidebarSection::new(group[0].group.clone()).rows(rows));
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
    body = body.child(line(project.path.display().to_string(), k.c.text_faint).selectable(true).key("path"));
    body = match &s.doc {
        Some(doc) => body.child(
            Markdown::new(doc.as_str())
                .selectable(true)
                .missing_image(MissingImage::AltText)
                .build(k)
                .key("doc"),
        ),
        None => body.child(line("No README or agent instructions in this project.".into(), k.c.text_muted)),
    };
    // Keyed by project, so each page starts at the top.
    let viewport = col()
        .key(format!("page/{}", project.key()))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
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
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 17.0)), drag_regions: true };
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
    use std::path::PathBuf;

    use rune::{Env, Runtime};
    use sidestack_core::project;
    use tempfile::TempDir;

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

    fn runtime(open_terminal: Launch) -> (TempDir, Runtime<App>) {
        let root = tempfile::tempdir().unwrap();
        for dir in ["personal/zeta", "personal/Alpha", "playground/empty"] {
            fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        fs::write(root.path().join("personal/zeta/README.md"), "# Zeta").unwrap();
        fs::write(root.path().join("personal/Alpha/CLAUDE.md"), "claude").unwrap();
        let projects = project::discover(root.path(), &["personal".into(), "playground".into()]);
        let env = Env { system_dark: true, scale: 2.0 };
        let mut rt = Runtime::new(App::new(projects, open_terminal), view, (1040.0, 680.0), env);
        rt.frame(0.0);
        (root, rt)
    }

    fn click(rt: &mut Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is not on screen"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn clicking_a_project_shows_its_doc_and_opens_its_terminal() {
        let (root, mut rt) = runtime(record);
        assert_eq!(rt.state.doc.as_deref(), Some("claude"));
        click(&mut rt, "personal/zeta");
        assert_eq!(rt.state.doc.as_deref(), Some("# Zeta"));
        click(&mut rt, "open-terminal");
        assert_eq!(OPENED.take(), [root.path().join("personal/zeta")]);
        click(&mut rt, "playground/empty");
        assert_eq!(rt.state.doc, None);
    }

    #[test]
    fn failures_are_shown_on_the_page() {
        let (root, mut rt) = runtime(refuse);
        click(&mut rt, "open-terminal");
        assert!(rt.find("error").is_some());
        root.close().unwrap();
        click(&mut rt, "personal/zeta");
        assert!(rt.find("error").is_some());
        assert_eq!(rt.state.doc, None);
    }
}
