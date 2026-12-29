//! All packages that the project is built from, and the way to an SBOM. See decisions 72 and 73.

use rune::{El, FileDialogOptions, Tx, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::insights::number;
use sidestack_core::describe::{count, security as words};
use sidestack_core::security::packages::{Package, Packages};
use sidestack_core::security::updates::Update;

use super::entry;
use super::packages::weight;
use crate::insights::{Entry, Open, part};
use crate::state::{App, SecurityPage};
use crate::view::{button, paragraph, small};

const TITLE: &str = "All packages";
/// Lines before the user asks for all. Most projects ask for fewer packages, so that all of those are there at once.
const FIRST: usize = 30;

/// `None` until they were read, and without any. Then the part about updates says that no lockfile names them.
pub fn overview(s: &App, page: &SecurityPage, k: &Kit) -> Option<El> {
    let read = match page.packages.as_ref()? {
        Ok(read) => read,
        Err(why) => {
            let why = paragraph(&format!("Can't read the lockfiles: {why}"), k.c.danger.fg, k);
            return Some(part(TITLE, "", "", [why], k));
        }
    };
    let saved = page.saved.as_ref().map(|saved| match saved {
        Ok(file) => small(&format!("Saved as {file}."), k).key("sbom-saved"),
        Err(why) => paragraph(&format!("Can't save the SBOM: {why}"), k.c.danger.fg, k).key("sbom-problem"),
    });
    let is_allowed = s.config().is_some_and(|config| config.package_folders);
    let about = format!(
        "{}{} A click shows what a package brings along.{}",
        words::licenses(read),
        words::not_downloaded(read, is_allowed),
        words::unknown(read)
    );
    let question = (read.lacks_downloaded_licenses() && !is_allowed).then(|| question(k));
    let name = s.project().map_or("", |facts| &facts.project.name);
    let content = question.into_iter().chain(list(page, read, name, k)).chain(saved);
    (!read.all.is_empty()).then(|| part(TITLE, &words::packages(read), &about, content, k))
}

/// Whether Sidestack may look for licenses outside of the folders that the user has chosen.
fn question(k: &Kit) -> El {
    let allow = button("Allow reading the licenses", ButtonVariant::Outline, App::allow_package_folders, k);
    let why = paragraph(words::PACKAGE_FOLDERS, k.c.text_muted, k);
    let allow = row().child(allow.key("allow-package-folders"));
    col().w_full().gap(10.0).pb(6.0).child(why).child(allow).key("package-folders-question")
}

/// Those that the project asks for first, and the buttons below them.
fn list(page: &SecurityPage, read: &Packages, name: &str, k: &Kit) -> [El; 2] {
    let mut order: Vec<usize> = (0..read.all.len()).collect();
    order.sort_by_key(|at| !read.all[*at].is_asked);
    let asked = read.all.iter().filter(|package| package.is_asked).count();
    let first = if asked == 0 { FIRST } else { asked.min(FIRST) }.min(order.len());
    let shown = if page.shows_all_packages { order.len() } else { first };
    let rows = order[..shown].iter().flat_map(|at| {
        let key = key(&read.all[*at]);
        let list = page.open.contains(&key).then(|| brought(read, *at, &key, k));
        [Some(package(page, read, *at, &key, k).build(key, k)), list].into_iter().flatten()
    });
    let list = col().w_full().gap(2.0).children(rows);
    let more = (first < order.len()).then(|| all_button(page.shows_all_packages, order.len(), k));
    [list, row().gap(8.0).children(more).child(save_button(name, k))]
}

fn key(Package { ecosystem, name, version, .. }: &Package) -> String {
    format!("package-{}-{name}-{version}", ecosystem.label())
}

fn package(page: &SecurityPage, read: &Packages, at: usize, key: &str, k: &Kit) -> Entry {
    let package = &read.all[at];
    let is_it = |update: &&Update| {
        let other = &update.package;
        (other.ecosystem, &other.name, &other.version) == (package.ecosystem, &package.name, &package.version)
    };
    let update = page.updates.as_ref().and_then(|updates| updates.as_ref().ok()?.all.iter().find(is_it));
    let brings = (read.brings[at] > 0).then(|| format!("brings {}", number(read.brings[at])));
    let dev = package.is_dev.then(|| "for development".to_owned());
    let value: Vec<String> = [update.map(words::holes), brings, dev].into_iter().flatten().collect();
    // They are in the order of their languages.
    let has_several = read.all.first().map(|one| one.ecosystem) != read.all.last().map(|one| one.ecosystem);
    let kind = has_several.then(|| package.ecosystem.label().to_owned());
    let about =
        [kind, Some(words::about_package(read, at))].into_iter().flatten().filter(|words| !words.is_empty());
    let about = about.collect::<Vec<_>>().join(", ");
    let words = [words::package(package), about, value.join(" · ")];
    let (share, color) = update.map_or((0.0, k.c.icon_muted), |update| weight(update.urgency(), k));
    let entry = entry(words, Open::List(key.into()), color);
    Entry { share, about: format!("{}\nIn {}", entry.about, words::named_in(package)), ..entry }
}

/// Where to read about a package, and what it brings along.
fn brought(read: &Packages, at: usize, key: &str, k: &Kit) -> El {
    let page = words::package_page(&read.all[at]);
    let place = page.trim_start_matches("https://").to_owned();
    let brings = read.with_all_it_needs(at);
    let value = if brings.is_empty() { String::new() } else { count(brings.len(), "package") + " below" };
    let first = entry(["Read about it".into(), place, value], Open::Page(page), k.c.icon_muted);
    let rows = brings.into_iter().map(|at| {
        let package = &read.all[at];
        let words = [words::package(package), package.license.clone().unwrap_or_default(), String::new()];
        entry(words, Open::Page(words::package_page(package)), k.c.icon_muted)
    });
    let rows = [first].into_iter().chain(rows).enumerate();
    let rows = rows.map(|(i, entry)| entry.build(format!("{key}-{i}"), k));
    col().w_full().pl(20.0).pb(8.0).gap(2.0).children(rows).key(format!("{key}-list"))
}

fn all_button(shows_all: bool, all: usize, k: &Kit) -> El {
    let label = if shows_all { "Show less".into() } else { format!("Show all {}", number(all)) };
    let toggle = |s: &mut App| {
        if let Some(page) = &mut s.security {
            page.shows_all_packages = !page.shows_all_packages;
        }
    };
    let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    button.on_press(toggle).build(k).key("all-packages")
}

fn save_button(name: &str, k: &Kit) -> El {
    let file = format!("{name}.cdx.json");
    let press = move |_: &mut App, tx: &mut Tx| {
        let options = FileDialogOptions { file_name: Some(file.clone()), ..FileDialogOptions::new() };
        tx.save_file(options, |s: &mut App, picked, _| match picked {
            Ok(Some(file)) => s.save_sbom(file),
            Ok(None) => {}
            Err(e) => s.error = Some(format!("Can't choose a file: {}", e.0)),
        });
    };
    let button =
        Button::new("Save as SBOM…").variant(ButtonVariant::Outline).control_size(ControlSize::Small);
    let button = button.on_press(press).build(k).key("save-sbom");
    button.help("A list of all packages for other programs, in the format CycloneDX")
}
