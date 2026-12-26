//! The dialog that creates a folder for a new project.

use std::path::PathBuf;

use rune::{El, FileDialogOptions, TextEdit, Tx, col, row};
use rune_kit::{
    Button, ButtonVariant, Dialog, Field, Kit, Select, SelectAppearance, SelectOption, TextInput,
};
use sidestack_core::todo::Ticket;

use crate::state::App;

pub const PLACE: &str = "new-project-place";
const OTHER: &str = "other";
const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;

pub struct NewProject {
    pub name: TextEdit,
    /// The folder it will be in.
    pub place: PathBuf,
    /// What it comes from. Ticked once the project is there.
    pub idea: Option<Ticket>,
    pub problem: Option<String>,
}

pub fn dialog(s: &App, k: &Kit, layer: &mut Vec<El>) {
    let (Some(new), Some(config)) = (&s.new_project, s.config()) else { return };
    // Shown on top of the dialog.
    let mut above = Vec::new();
    let place = place_field(s, new, &config.folders, k, &mut above);
    let body = col().w_full().padding(PADDING).gap(18.0);
    Dialog::new("new-project-dialog", "New project")
        .description(match new.idea {
            Some(_) => "Creates an empty folder and ticks the idea.",
            None => "Creates an empty folder.",
        })
        .width(WIDTH)
        .fit()
        .open(true)
        .on_close(|s: &mut App| s.new_project = None)
        .child(body.child(name_field(new, k)).child(place).child(buttons(new, k)))
        .build(k, layer);
    layer.extend(above);
}

fn name_field(new: &NewProject, k: &Kit) -> El {
    let name = TextInput::new(&new.name)
        .label("Name")
        .width(None)
        .on_edit_opt(|s: &mut App| s.new_project.as_mut().map(|new| &mut new.name))
        .on_change(|s: &mut App, _: &mut Tx| change(s, |new| new.problem = None))
        .on_submit(|s: &mut App, _: &mut Tx| s.create_project())
        .build(k)
        .key("new-project-name");
    Field::new().label("Name").control(name).error_opt(new.problem.as_deref()).build(k)
}

/// Lets the user choose one of `folders` or another place. The menu goes into `above`.
fn place_field(s: &App, new: &NewProject, folders: &[String], k: &Kit, above: &mut Vec<El>) -> El {
    let mut places: Vec<PathBuf> = folders.iter().map(|folder| s.expand(folder)).collect();
    if !places.contains(&new.place) {
        places.push(new.place.clone());
    }
    let id = |place: &PathBuf| place.to_string_lossy().into_owned();
    let mut options: Vec<SelectOption> =
        places.iter().map(|place| SelectOption::new(id(place), s.shorten(place))).collect();
    options.push(SelectOption::new(OTHER, "Other folder…"));
    let place = Select::options(PLACE, options)
        .label("Where")
        .appearance(SelectAppearance::Field)
        .width(WIDTH - 2.0 * PADDING)
        .current(Some(&id(&new.place)))
        .open(s.open_select == Some(PLACE))
        .on_toggle(|s: &mut App| s.open_select = if s.open_select.is_none() { Some(PLACE) } else { None })
        .on_close(|s: &mut App| s.open_select = None)
        .on_choose(|s: &mut App, id: &str, tx: &mut Tx| {
            s.open_select = None;
            if id == OTHER {
                pick(tx);
            } else {
                change(s, |new| (new.place, new.problem) = (id.into(), None));
            }
        })
        .build(k, above);
    Field::new().label("Where").control(place).build(k)
}

fn buttons(new: &NewProject, k: &Kit) -> El {
    let cancel =
        Button::new("Cancel").variant(ButtonVariant::Ghost).on_press(|s: &mut App| s.new_project = None);
    let create = Button::new("Create")
        .variant(ButtonVariant::Contrast)
        .disabled(new.name.text.trim().is_empty())
        .on_press(|s: &mut App| s.create_project());
    row()
        .w_full()
        .justify_end()
        .gap(8.0)
        .child(cancel.build(k).key("cancel-project"))
        .child(create.build(k).key("create-project"))
}

fn change(s: &mut App, change: impl FnOnce(&mut NewProject)) {
    if let Some(new) = &mut s.new_project {
        change(new);
    }
}

/// Asks for a place that isn't in the list.
fn pick(tx: &mut Tx) {
    let options =
        FileDialogOptions::new().message("The project's folder will be in here.").confirm_label("Choose");
    tx.open_folder(options, |s: &mut App, picked, _| {
        change(s, |new| match picked {
            Ok(Some(place)) => (new.place, new.problem) = (place, None),
            Ok(None) => {}
            Err(e) => new.problem = Some(format!("Can't choose a folder: {}", e.0)),
        });
    });
}
