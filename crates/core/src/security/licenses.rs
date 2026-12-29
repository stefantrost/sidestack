//! The licenses of packages. Those of npm and Python are in the project's folder, see `downloaded.rs` for the others.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::downloaded::{Downloaded, text};
use super::lockfiles::{GO_ITSELF, python_name};
use super::packages::{Ecosystem, Packages};

/// A longer one is the text of the license itself.
const LONGEST: usize = 80;
/// Go comes with it, and isn't where its modules are.
const OF_GO: &str = "BSD-3-Clause";
/// Where Python packages of a project are usually installed.
const ENVIRONMENTS: [&str; 2] = [".venv", "venv"];

/// Names from the list of SPDX that packages have most often.
const STANDARD: &str = "\
    0BSD AFL-2.1 AGPL-3.0 AGPL-3.0-only AGPL-3.0-or-later Apache-2.0 Artistic-2.0 BSD-2-Clause BSD-3-Clause \
    BSL-1.0 BlueOak-1.0.0 CC-BY-3.0 CC-BY-4.0 CC0-1.0 CDLA-Permissive-2.0 Classpath-exception-2.0 EPL-2.0 \
    EUPL-1.2 GPL-2.0 GPL-2.0-only GPL-2.0-or-later GPL-3.0 GPL-3.0-only GPL-3.0-or-later HPND ISC LGPL-2.1 \
    LGPL-2.1-only LGPL-2.1-or-later LGPL-3.0 LGPL-3.0-only LGPL-3.0-or-later LLVM-exception MIT MIT-0 MIT-CMU \
    MPL-2.0 NCSA OFL-1.1 PSF-2.0 Python-2.0 Unicode-3.0 Unicode-DFS-2016 Unlicense WTFPL Zlib";

/// By name and version.
type Installed = HashMap<(String, String), String>;

/// Adds the licenses that the lockfiles don't have. `home` is the user's folder, if they have allowed to read what was
/// downloaded there.
pub(crate) fn add(project: &Path, home: Option<&Path>, packages: &mut Packages) {
    let mut python: HashMap<PathBuf, Installed> = HashMap::new();
    let mut downloaded = home.map(Downloaded::new);
    for package in packages.all.iter_mut().filter(|package| package.license.is_none()) {
        let folders = package.files.iter().filter_map(|file| project.join(file).parent().map(Path::to_owned));
        let folders: Vec<PathBuf> = folders.collect();
        package.license = folders.iter().find_map(|folder| match package.ecosystem {
            Ecosystem::Npm => of_npm(project, folder, &package.name, &package.version),
            Ecosystem::Python => {
                let installed = python.entry(folder.clone()).or_insert_with(|| of_python(project, folder));
                installed.get(&(package.name.clone(), package.version.clone())).cloned()
            }
            Ecosystem::Go if package.name == GO_ITSELF => Some(OF_GO.into()),
            Ecosystem::Rust | Ecosystem::Go => None,
        });
        if package.license.is_none() {
            package.license = downloaded.as_mut().and_then(|downloaded| downloaded.license(package));
        }
    }
    for license in packages.all.iter_mut().filter_map(|package| package.license.as_mut()) {
        *license = spelled(license);
    }
}

fn of_npm(project: &Path, folder: &Path, name: &str, version: &str) -> Option<String> {
    let file = folder.join("node_modules").join(name).join("package.json");
    let package: Value = serde_json::from_str(&text(project, &file)?).ok()?;
    let license = package.get("license").filter(|_| package["version"] == version)?;
    // Old ones have an object there.
    license.as_str().or(license["type"].as_str()).map(str::to_owned)
}

fn of_python(project: &Path, folder: &Path) -> Installed {
    let list = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let versions = ENVIRONMENTS.iter().flat_map(|name| list(&folder.join(name).join("lib")));
    let packages = versions.flat_map(|version| list(&version.join("site-packages")).collect::<Vec<_>>());
    let about = packages.filter(|path| path.extension().is_some_and(|end| end == "dist-info"));
    let read = about.filter_map(|path| {
        let text = text(project, &path.join("METADATA"))?;
        let head = text.split("\n\n").next()?;
        let value = |name: &str| head.lines().find_map(|line| line.strip_prefix(name)).map(str::trim);
        Some(((python_name(value("Name: ")?), value("Version: ")?.to_owned()), license(head)?))
    });
    read.collect()
}

/// In newer packages, there is one field for it. Before that, it could be anything.
fn license(head: &str) -> Option<String> {
    let value = |name: &str| head.lines().find_map(|line| line.strip_prefix(name)).map(str::trim);
    let is_name = |text: &&str| !text.is_empty() && text.len() <= LONGEST && *text != "UNKNOWN";
    let free = value("License: ").filter(is_name);
    let kind = || value("Classifier: License :: OSI Approved :: ");
    value("License-Expression: ").or(free).or_else(kind).map(str::to_owned)
}

/// One spelling for the most common ones, so that they can be counted.
fn spelled(license: &str) -> String {
    let license = license.trim();
    let bare = license.strip_prefix('(').and_then(|rest| rest.strip_suffix(')'));
    let license = bare.filter(|bare| !bare.contains('(')).unwrap_or(license);
    let known = match license.to_lowercase().as_str() {
        "mit license" | "the mit license" | "mit license (mit)" => "MIT",
        "apache software license"
        | "apache license, version 2.0"
        | "apache license 2.0"
        | "apache 2.0"
        | "apache-2" => "Apache-2.0",
        "mozilla public license 2.0 (mpl 2.0)" | "mpl 2.0" => "MPL-2.0",
        "isc license" | "isc license (iscl)" => "ISC",
        "bsd 3-clause" | "3-clause bsd license" | "bsd-3" => "BSD-3-Clause",
        "bsd 2-clause" => "BSD-2-Clause",
        "bsd license" => "BSD",
        _ => return one_order(license),
    };
    known.to_owned()
}

/// Those that one can choose from, always in the same order. Old packages of Rust have a `/` between them.
fn one_order(license: &str) -> String {
    let is_choice = !license.contains(['(', ')']) && !license.contains(" AND ");
    let old = || license.split('/').map(str::trim).collect::<Vec<_>>();
    let mut choices: Vec<&str> = match license.split(" OR ").collect::<Vec<_>>() {
        // Other texts have a `/`, too, such as addresses.
        whole if whole.len() == 1 && old().iter().all(|name| is_standard(name)) => old(),
        choices => choices,
    };
    if is_choice {
        choices.sort_unstable();
        return choices.join(" OR ");
    }
    license.to_owned()
}

/// Whether other programs understand it: names from the list of SPDX, joined by `AND`, `OR` and `WITH`.
pub(super) fn is_standard(license: &str) -> bool {
    let words = license.split([' ', '(', ')']).filter(|word| !word.is_empty());
    let mut words = words.filter(|word| !matches!(*word, "AND" | "OR" | "WITH")).peekable();
    words.peek().is_some() && words.all(|word| STANDARD.split_whitespace().any(|known| known == word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_packages_say_their_license_in_three_ways() {
        let new = "Name: a\nLicense: whatever\nLicense-Expression: MIT OR Apache-2.0\nLicense-File: LICENSE";
        assert_eq!(license(new).as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(license("Name: a\nLicense: BSD\n").as_deref(), Some("BSD"));
        let kind = "Name: a\nLicense: UNKNOWN\nClassifier: Topic :: X\nClassifier: License :: OSI Approved :: MIT License";
        assert_eq!(license(kind).as_deref(), Some("MIT License"));
        assert_eq!(license(&format!("Name: a\nLicense: {}\n", "Permission is granted ".repeat(9))), None);
    }

    #[test]
    fn only_names_that_others_know_are_standard() {
        for (text, expected) in [
            ("MIT License", "MIT"),
            ("(MIT OR CC0-1.0)", "CC0-1.0 OR MIT"),
            ("MIT/Apache-2.0", "Apache-2.0 OR MIT"),
            ("Apache-2.0 / MIT", "Apache-2.0 OR MIT"),
            ("(MIT OR Apache-2.0) AND ISC", "(MIT OR Apache-2.0) AND ISC"),
            ("MIT AND ISC", "MIT AND ISC"),
            ("https://a.dev/license", "https://a.dev/license"),
            ("Apache 2.0", "Apache-2.0"),
            ("Own", "Own"),
        ] {
            assert_eq!(spelled(text), expected);
        }
        assert!(is_standard("MIT") && is_standard("(MIT OR Apache-2.0) AND Unicode-3.0"));
        assert!(is_standard("Apache-2.0 WITH LLVM-exception"));
        assert!(!is_standard("BSD") && !is_standard("SEE LICENSE IN LICENSE.md") && !is_standard(""));
    }
}
