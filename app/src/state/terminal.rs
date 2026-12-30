//! Agents, nvim and shells: starting them, and the tmux session that shows them in the window.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rune::{KeyEvent, Tx};
use sidestack_core::programs::quote;
use sidestack_core::sessions::Session;
use sidestack_core::tools::Tool;
use sidestack_core::{Agent, Status, agents, tmux, todo};

use super::{App, News, Tab};
use crate::outside::Outside;
use crate::split::Side;
use crate::terminal::{self, Screen};

/// Stands for the ideas where a terminal needs the key of a project.
const IDEAS: &str = "sidestack/ideas";

impl App {
    /// The running agent to go to from the project shown.
    pub fn agent(&self) -> Option<&Agent> {
        self.agents_here().next()
    }

    pub fn agents_here(&self) -> impl Iterator<Item = &Agent> {
        self.agents.iter().filter(|a| self.selected.as_ref() == Some(&a.project))
    }

    /// The agent that seems to be running this session of the project shown: continuing it would open
    /// it twice.
    pub fn agent_in(&self, session: &Session) -> Option<&Agent> {
        let mut open: Vec<&Session> = Vec::new();
        for agent in self.agents_here() {
            // An agent's newest session in its folder is most likely the one it has open.
            let sessions = self.project().into_iter().flat_map(|f| &f.sessions);
            let mut own = sessions.filter(|s| s.tool == agent.tool && s.cwd == agent.cwd);
            let Some(own) = own.find(|s| !open.iter().any(|o| std::ptr::eq(*o, *s))) else { continue };
            if std::ptr::eq(own, session) {
                return Some(agent);
            }
            open.push(own);
        }
        None
    }

    /// What [`App::resume`] does, in a few words. `None` when there is no agent for it.
    pub fn way_back(&self) -> Option<String> {
        if let Some(agent) = self.agent() {
            return Some(format!("Go to {}", agent.tool.label()));
        }
        let last = self.project()?.sessions.first().filter(|session| session.id.is_some());
        match last {
            Some(last) => Some(format!("Continue in {}", last.tool.label())),
            None => self.tools.first().map(|tool| format!("Start {}", tool.label())),
        }
    }

    /// Goes to the project's running agent, continues its last session or starts a new one.
    pub fn resume(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let start = self.tools.first().copied();
        let Outside { agents, go_to, open, .. } = self.outside;
        self.show_in_terminal("Can't continue", move |key| {
            // Looked up anew: with one that has just been started, this would open it twice.
            let mut running = agents(&sidestack)?;
            agents::settle(&mut running, std::slice::from_ref(&facts));
            if let Some(agent) = running.iter().find(|a| a.project == key) {
                return go_to(agent);
            }
            let last = facts.sessions.first().and_then(|s| Some((&s.cwd, s.tool, s.resume()?)));
            let start = || start.map(|tool| (&facts.project.path, tool, tool.command().into()));
            let (dir, tool, command) = last.or_else(start).context("no coding agent is installed")?;
            open(key, dir, Some(&tool.with_rules(&command, &sidestack.ticket_rules()?)))
        });
    }

    pub fn continue_session(&mut self, dir: PathBuf, tool: Tool, command: String) {
        self.open_agent("Can't continue the session", dir, move |rules| tool.with_rules(&command, rules));
    }

    pub fn start_agent(&mut self, tool: Tool) {
        let Some(facts) = self.project() else { return };
        self.open_agent("Can't start the agent", facts.project.path.clone(), move |rules| {
            tool.with_rules(tool.command(), rules)
        });
    }

    /// Runs an agent in `dir`. Its `command` is made from the file that tells it how to do tickets.
    pub(super) fn open_agent(
        &mut self,
        failure: &'static str,
        dir: PathBuf,
        command: impl FnOnce(&Path) -> String + Send + 'static,
    ) {
        let Some(sidestack) = self.sidestack.clone() else { return };
        let open = self.outside.open;
        self.show_in_terminal(failure, move |key| {
            open(key, &dir, Some(&command(&sidestack.ticket_rules()?)))
        });
    }

    pub fn edit(&mut self) {
        self.open(Some("nvim .".into()));
    }

    /// Edits a file of the project, by its path in there.
    pub fn edit_file(&mut self, path: &str) {
        // A name with a plus in front would be a command for nvim.
        self.open(Some(format!("nvim -- {}", quote(path))));
    }

    /// Edits a file of the project from this line on.
    pub fn edit_line(&mut self, path: &str, line: usize) {
        self.open(Some(format!("nvim +{line} -- {}", quote(path))));
    }

    /// Edits two files of the project side by side.
    pub fn edit_both(&mut self, paths: &[String; 2]) {
        let [one, other] = paths.each_ref().map(|path| quote(path));
        self.open(Some(format!("nvim -O -- {one} {other}")));
    }

    /// Edits two places side by side, each by its file and line. They can be in the same file.
    pub fn edit_places(&mut self, places: &[(String, usize); 2]) {
        let [(one, line), (other, other_line)] = places.each_ref().map(|(path, line)| (quote(path), line));
        let lines = format!("-c {line} -c 'wincmd l' -c {other_line}");
        self.open(Some(format!("nvim -O {lines} -- {one} {other}")));
    }

    pub fn open_terminal(&mut self) {
        self.open(None);
    }

    fn open(&mut self, command: Option<String>) {
        let Some(facts) = self.project().cloned() else { return };
        let open = self.outside.open;
        self.show_in_terminal("Can't open a terminal", move |key| {
            open(key, &facts.project.path, command.as_deref())
        });
    }

    /// What a terminal opens for: the project shown, by key, or the ideas.
    fn place(&self) -> Option<&str> {
        if self.ideas_shown { Some(IDEAS) } else { self.selected.as_deref() }
    }

    /// Runs `work` with the key of what is shown, and shows the tmux session it returns.
    pub(super) fn show_in_terminal(
        &mut self,
        failure: &'static str,
        work: impl FnOnce(&str) -> Result<String> + Send + 'static,
    ) {
        let Some(project) = self.place().map(str::to_owned) else { return };
        self.error = None;
        self.background("run this", move || {
            Some(match work(&project) {
                Ok(session) => News::Session { project, session },
                Err(e) => News::Failed(format!("{failure}: {e:#}")),
            })
        });
    }

    pub(super) fn take_session(&mut self, project: &str, session: String) {
        if self.place() != Some(project) {
            return;
        }
        self.session = Some(session);
        if self.ideas_shown {
            // The field for a new one is gone, and can't tell that it lost the keys.
            self.planning.typing = false;
        } else if self.split.preferred {
            self.split.open = true;
        } else {
            self.tab = Tab::Terminal;
        }
        self.focus = Some(terminal::KEY.into());
        self.prepare_terminal();
    }

    /// The tmux session to show for the selected project: what was opened last, or its own.
    pub fn session(&self) -> Option<String> {
        let runs = |session: &String| self.programs.iter().any(|(open, _)| open == session);
        let own = || self.selected.as_deref().map(tmux::session).filter(runs);
        self.session.clone().or_else(own)
    }

    pub fn split_is_open(&self) -> bool {
        self.split.open && self.session().is_some() && self.project().is_some()
    }

    pub(super) fn terminal_is_shown(&self) -> bool {
        let tab = || self.project().is_some_and(|facts| self.shown_tab(facts) == Tab::Terminal);
        self.edits_ideas() || self.split_is_open() || tab()
    }

    /// Whether the file with the ideas is open here, in place of the list.
    pub fn edits_ideas(&self) -> bool {
        self.ideas_shown && self.session.is_some()
    }

    pub fn edit_ideas(&mut self) {
        let Some(sidestack) = &self.sidestack else { return };
        let Outside { open, programs, .. } = self.outside;
        let (dir, file) = (sidestack.data().to_owned(), todo::IDEAS.file);
        self.show_in_terminal("Can't open a terminal", move |key| {
            // It may be open since the page was left.
            let session = tmux::session(key);
            if programs().iter().any(|(open, _)| *open == session) {
                return Ok(session);
            }
            // The list is back when it ends.
            // Without nvim, the shell stays and says so.
            open(key, &dir, Some(&format!("nvim {file} && exit")))
        });
    }

    /// Shows the list again. The file stays open in tmux.
    pub fn list_ideas(&mut self) {
        self.leave_terminal();
        self.read_ideas();
    }

    /// Shows the terminal on `side` of the page, or closes the split when it is there already.
    pub fn toggle_split(&mut self, side: Side) {
        if self.split_is_open() && self.split.side == side {
            self.split.open = false;
            return;
        }
        if self.project().is_none_or(|facts| facts.status == Status::Gone) {
            return;
        }
        (self.split.side, self.split.open, self.split.preferred) = (side, true, true);
        if self.tab == Tab::Terminal {
            self.open_first_tab();
        }
        if self.session().is_some() {
            self.focus = Some(terminal::KEY.into());
        } else {
            self.open(None);
        }
    }

    /// Shows the project's session in an area of this size.
    pub fn fit_terminal(&mut self, width: f32, height: f32) {
        self.terminal_size = Some(Screen::fitting(width, height));
        self.prepare_terminal();
    }

    fn prepare_terminal(&mut self) {
        let (Some(size), Some(waker), Some(session)) =
            (self.terminal_size, self.mail.outbox.waker.clone(), self.session())
        else {
            return;
        };
        if let Some(screen) = self.screen.as_mut().filter(|screen| screen.session == session) {
            screen.resize(size);
            screen.refresh();
            return;
        }
        let home = std::env::home_dir().unwrap_or("/".into());
        let command = (self.outside.attach)(&session);
        match Screen::run(&command, &session, &home, size, self.dark.get(), waker) {
            Ok(screen) => {
                self.screen = Some(screen);
                self.focus = Some(terminal::KEY.into());
            }
            Err(e) => self.error = Some(format!("Can't show the terminal: {e:#}")),
        }
    }

    /// Takes in what was printed. True when that changed more of the window than the terminal's rows.
    pub(super) fn refresh_terminal(&mut self) -> bool {
        let Some(screen) = &mut self.screen else { return false };
        screen.set_dark(self.dark.get());
        let had_caret = screen.has_caret();
        let changed = screen.refresh();
        let caret_changed = screen.has_caret() != had_caret;
        let over = screen.ended;
        if over {
            if self.ideas_shown {
                self.read_ideas();
            } else {
                // Its tab goes with it, unless the session goes on: then it is there to show again.
                self.split.open = false;
            }
            let ended = self.screen.take().map(|screen| screen.session);
            self.programs.retain(|(session, _)| Some(session) != ended.as_ref());
            self.session = None;
            if self.tab == Tab::Terminal {
                // Another tab takes its place, and what ran here may have changed the code.
                self.read_code();
            }
            self.find_agents();
        }
        // Output behind another tab changes nothing on screen.
        let shown = changed && self.terminal_is_shown();
        self.redraw_terminal |= shown;
        over || shown && caret_changed
    }

    /// Whether a menu or a field gets what is typed.
    fn keys_are_taken(&self) -> bool {
        let menu = self.open_select.is_some()
            || self.arranging.project_menu.is_some()
            || self.arranging.group_menu.is_some();
        let is_searching =
            self.tab == Tab::Security && self.security.as_ref().is_some_and(|page| page.is_typing);
        menu || self.arranging.naming.is_some()
            || self.new_project.is_some()
            || self.planning.typing
            || self.is_writing()
            || is_searching
    }

    /// Gives a key to the terminal while it is shown, whatever has the focus. Those with ⌘ stay with the app.
    pub fn terminal_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if !self.terminal_is_shown() || self.keys_are_taken() {
            return false;
        }
        let Some(screen) = &mut self.screen else { return false };
        if event.is_command('c') {
            if tx.text_selection().is_some() {
                // Text of the page, next to the terminal.
                return false;
            }
            if let Some(text) = screen.selected() {
                tx.copy(text);
            }
        } else if event.is_command('v') {
            tx.read_clipboard(|s: &mut App, content, _| {
                if let Some(screen) = &mut s.screen {
                    screen.paste(content.text());
                }
            });
        } else if event.mods.cmd {
            return false;
        } else {
            screen.key(event);
        }
        self.refresh_terminal();
        true
    }

    /// Text of an input method, such as an accented letter.
    pub fn terminal_text(&mut self, text: &str) -> bool {
        let shown = self.terminal_is_shown() && !self.keys_are_taken();
        let Some(screen) = self.screen.as_mut().filter(|_| shown) else { return false };
        screen.text(text);
        true
    }

    /// Shows the project's session in a split that is open already: its size won't change.
    pub(super) fn fill_split(&mut self) {
        if self.screen.is_none() && self.split_is_open() {
            self.prepare_terminal();
        }
    }

    /// Stops showing a session. It goes on in tmux.
    pub(super) fn leave_terminal(&mut self) {
        (self.session, self.screen) = (None, None);
    }
}
