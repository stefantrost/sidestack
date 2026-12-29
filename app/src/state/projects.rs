//! Where the projects are, new ones, and how the list of them is arranged.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use rune::{PointerPress, TextEdit};
use serde_json::json;
use sidestack_core::Arrangement;
use sidestack_core::arrangement::Section;
use sidestack_core::project::suggest_name;
use sidestack_core::todo::Ticket;

use super::App;

/// What the user is doing with the list of projects.
#[derive(Default)]
pub struct Arranging {
    /// The project whose menu is open, by key, and where.
    pub project_menu: Option<(String, PointerPress)>,
    /// The group whose menu is open.
    pub group_menu: Option<String>,
    /// What the name being typed is for.
    pub naming: Option<Naming>,
    pub name: TextEdit,
    /// The part of the list a project is dragged over.
    pub drop: Option<Section>,
    /// Key of a project just created, to show once it is found.
    pub(super) created: Option<String>,
    /// Key of a project to scroll to in the list, or of a file in the one beside changes.
    pub(super) reveal: Option<String>,
}

/// What the user has said so far about a project to create.
pub struct NewProject {
    pub name: TextEdit,
    /// The folder it will be in.
    pub place: PathBuf,
    /// What it comes from. Ticked once the project is there.
    pub idea: Option<Ticket>,
    pub problem: Option<String>,
}

/// Which group a name is typed for.
pub enum Naming {
    /// One to add, with this project in it.
    New {
        project: Option<String>,
    },
    Rename(String),
}

impl App {
    /// Adds `paths` to those where projects are looked for: as projects themselves, or as folders
    /// that hold them.
    pub fn add_folders(&mut self, paths: &[PathBuf], projects: bool) {
        let Some(sidestack) = &self.sidestack else { return };
        let (name, known) = match projects {
            true => ("projects", &sidestack.config.projects),
            false => ("folders", &sidestack.config.folders),
        };
        let new = paths.iter().map(|path| sidestack.shorten(path));
        let all: Vec<String> = known.iter().cloned().chain(new).collect();
        self.change_settings(json!({name: all}));
    }

    /// Stops looking for projects there. Nothing in the folder changes.
    pub fn remove_folder(&mut self, folder: &str) {
        let Some(config) = self.config() else { return };
        let without = |all: &[String]| all.iter().filter(|f| *f != folder).cloned().collect::<Vec<_>>();
        let changes = json!({"folders": without(&config.folders), "projects": without(&config.projects)});
        self.change_settings(changes);
    }

    /// Asks for the name and place of a new project.
    pub fn start_project(&mut self) {
        let Some(config) = self.config() else { return };
        let folders: Vec<PathBuf> = config.folders.iter().map(|folder| self.expand(folder)).collect();
        let shown = self.project().and_then(|facts| facts.project.path.parent());
        let place = shown.map(Path::to_owned).or(folders.into_iter().next());
        let mut name = TextEdit::default();
        name.focused = true;
        let place = place.unwrap_or(self.expand("~/"));
        self.new_project = Some(NewProject { name, place, idea: None, problem: None });
    }

    /// Asks for the name and place of a project that comes from an idea.
    pub fn start_idea(&mut self, idea: Ticket) {
        self.start_project();
        let Some(new) = &mut self.new_project else { return };
        new.name = TextEdit::new(suggest_name(&idea.title));
        (new.name.anchor, new.name.focus, new.name.focused) = (0, new.name.text.len(), true);
        new.idea = Some(idea);
    }

    pub fn create_project(&mut self) {
        let (Some(new), Some(sidestack)) = (&mut self.new_project, &self.sidestack) else { return };
        match sidestack.create_project(&new.place, &new.name.text) {
            Ok((changed, key)) => {
                self.sidestack = Some(Arc::new(changed));
                let idea = self.new_project.take().and_then(|new| new.idea);
                if let Some(idea) = idea {
                    self.tick_ticket(idea);
                }
                self.arranging.created = Some(key);
                self.look_at_commit_check();
                self.scan();
            }
            Err(e) => new.problem = Some(format!("{e:#}")),
        }
    }

    /// Changes how the project list is arranged, and remembers it.
    pub fn arrange(&mut self, change: impl FnOnce(&mut Arrangement)) {
        self.try_arrange(|arrangement| {
            change(arrangement);
            Ok(())
        });
    }

    fn try_arrange(&mut self, change: impl FnOnce(&mut Arrangement) -> Result<()>) {
        let (Some(arrangement), Some(sidestack)) = (&mut self.arrangement, &self.sidestack) else { return };
        let mut changed = arrangement.clone();
        match change(&mut changed).and_then(|()| changed.save(sidestack.data())) {
            Ok(()) => *arrangement = changed,
            Err(e) => self.error = Some(format!("Can't arrange your projects: {e:#}")),
        }
    }

    /// Shows a field for the name of a group.
    pub fn start_naming(&mut self, naming: Naming) {
        let name = match &naming {
            Naming::New { .. } => {
                // That's where the field is.
                self.arrange(|a| a.by_group = true);
                String::new()
            }
            Naming::Rename(name) => name.clone(),
        };
        self.arranging.name = TextEdit::new(name);
        (self.arranging.name.anchor, self.arranging.name.focus, self.arranging.name.focused) =
            (0, self.arranging.name.text.len(), true);
        self.arranging.naming = Some(naming);
    }

    /// Applies the name typed. Without one, nothing changes.
    pub fn finish_naming(&mut self) {
        let Some(naming) = self.arranging.naming.take() else { return };
        let name = self.arranging.name.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.try_arrange(|arrangement| {
            match naming {
                Naming::New { project: Some(project) } => arrangement.put(&project, Some(&name)),
                Naming::New { project: None } => drop(arrangement.add(&name)),
                Naming::Rename(old) => arrangement.rename(&old, &name)?,
            }
            Ok(())
        });
    }
}
