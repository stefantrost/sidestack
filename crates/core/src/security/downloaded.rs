//! The licenses of Rust and Go packages, where Cargo and Go keep what they download. That is outside of the folders that the
//! user has chosen, so it is only read once they have allowed it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::packages::{Ecosystem, Package};
use crate::docs::is_noise;

/// The folders with packages, in the one of the user.
const REGISTRIES: &str = ".cargo/registry/src";
const CHECKOUTS: &str = ".cargo/git/checkouts";
const MODULES: &str = "go/pkg/mod";

/// What only the text of one license says, and what it doesn't. Signs and line breaks are left out.
const TEXTS: [(&str, &[&str], &[&str]); 13] = [
    ("MIT", &["free of charge to any person obtaining a copy", "this permission notice shall be"], &[]),
    ("MIT-0", &["free of charge to any person obtaining a copy"], &["this permission notice shall be"]),
    ("Apache-2.0", &["apache license version 2 0"], &[]),
    ("BSD-3-Clause", &[BSD, "endorse or promote products"], &["all advertising materials"]),
    ("BSD-2-Clause", &[BSD], &["endorse or promote products", "all advertising materials"]),
    ("ISC", &[ISC, "provided that the above copyright notice"], &[]),
    ("0BSD", &[ISC], &["provided that the above copyright notice"]),
    ("MPL-2.0", &["mozilla public license version 2 0"], &[]),
    ("Unlicense", &["free and unencumbered software released into the public domain"], &[]),
    // The dates are only in the headings. Other licenses name these, too.
    ("GPL-2.0", &["gnu general public license version 2 june 1991"], &[]),
    ("GPL-3.0", &["gnu general public license version 3 29 june 2007"], &[]),
    ("LGPL-3.0", &["gnu lesser general public license version 3 29 june 2007"], &[]),
    ("AGPL-3.0", &["gnu affero general public license version 3 19 november 2007"], &[]),
];
const BSD: &str = "redistribution and use in source and binary forms";
const ISC: &str = "distribute this software for any purpose with or without fee is hereby granted";

/// The text of a file, unless it is outside of `folder`. A link can lead there, and so can a name in a lockfile.
pub(super) fn text(folder: &Path, file: &Path) -> Option<String> {
    let folder = folder.canonicalize().ok()?;
    let file = file.canonicalize().ok().filter(|file| file.starts_with(folder))?;
    fs::read_to_string(file).ok()
}

fn list(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path())
}

pub(super) struct Downloaded {
    home: PathBuf,
    /// The packages of crates.io, and those of others.
    registries: Vec<PathBuf>,
    /// Repositories, each at one commit.
    checkouts: Vec<PathBuf>,
    /// The licenses in those that were needed, by the names of the packages.
    crates: HashMap<PathBuf, HashMap<String, String>>,
}

impl Downloaded {
    pub(super) fn new(home: &Path) -> Downloaded {
        let checkouts =
            list(&home.join(CHECKOUTS)).flat_map(|repository| list(&repository).collect::<Vec<_>>());
        Downloaded {
            home: home.to_owned(),
            registries: list(&home.join(REGISTRIES)).collect(),
            checkouts: checkouts.collect(),
            crates: HashMap::new(),
        }
    }

    pub(super) fn license(&mut self, package: &Package) -> Option<String> {
        match package.ecosystem {
            Ecosystem::Rust => match package.from.as_ref().and_then(|from| from.strip_prefix("git+")) {
                Some(from) => self.of_repository(from, &package.name),
                None => self.of_crate(package),
            },
            Ecosystem::Go => self.of_module(package),
            Ecosystem::Npm | Ecosystem::Python => None,
        }
    }

    fn of_crate(&self, Package { name, version, .. }: &Package) -> Option<String> {
        let folder = self.home.join(REGISTRIES);
        let file = format!("{name}-{version}/Cargo.toml");
        let about = self.registries.iter().find_map(|registry| text(&folder, &registry.join(&file)))?;
        value(&about, "[package]", "license")
    }

    /// `from` ends with the commit. Cargo names the folder after its first signs.
    fn of_repository(&mut self, from: &str, name: &str) -> Option<String> {
        let (_, commit) = from.rsplit_once('#')?;
        let is_it = |folder: &&PathBuf| {
            folder.file_name().is_some_and(|start| commit.starts_with(&*start.to_string_lossy()))
        };
        let folder = self.checkouts.iter().find(is_it)?;
        let read = || crates(&self.home.join(CHECKOUTS), folder);
        self.crates.entry(folder.clone()).or_insert_with(read).get(name).cloned()
    }

    /// Modules only have the text of their license.
    fn of_module(&self, Package { name, version, .. }: &Package) -> Option<String> {
        let folder = self.home.join(MODULES);
        let module = folder.join(module_folder(&format!("{name}@v{version}")));
        // The names of the files in it are only looked at when it is where it should be.
        let module =
            module.canonicalize().ok().filter(|to| folder.canonicalize().is_ok_and(|f| to.starts_with(f)))?;
        let mut files: Vec<PathBuf> = list(&module).filter(|file| is_license(file)).collect();
        files.sort_unstable();
        files.iter().find_map(|file| named(&text(&folder, file)?))
    }
}

/// Go writes `A` as `!a`, for disks that don't tell the two apart.
fn module_folder(module: &str) -> String {
    let mut folder = String::with_capacity(module.len());
    for c in module.chars() {
        if c.is_ascii_uppercase() {
            folder.push('!');
        }
        folder.push(c.to_ascii_lowercase());
    }
    folder
}

/// Others are about parts of it, such as `LICENSE-3RD-PARTY.md`.
fn is_license(file: &Path) -> bool {
    let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    matches!(name.split('.').next(), Some("license" | "licence" | "copying" | "unlicense"))
}

/// The packages in a repository with their licenses. They can take that from the one at the top.
fn crates(within: &Path, top: &Path) -> HashMap<String, String> {
    let shared = text(within, &top.join("Cargo.toml"))
        .and_then(|about| value(&about, "[workspace.package]", "license"));
    let (mut found, mut folders) = (HashMap::new(), vec![top.to_owned()]);
    while let Some(folder) = folders.pop() {
        if let Some(about) = text(within, &folder.join("Cargo.toml"))
            && let Some(name) = value(&about, "[package]", "name")
            && let Some(license) = value(&about, "[package]", "license").or_else(|| shared.clone())
        {
            found.insert(name, license);
        }
        let is_folder = |entry: &fs::DirEntry| entry.file_type().is_ok_and(|kind| kind.is_dir());
        let inside = fs::read_dir(&folder).into_iter().flatten().flatten().filter(is_folder);
        let inside = inside.filter(|entry| !is_noise(&entry.file_name().to_string_lossy()));
        folders.extend(inside.map(|entry| entry.path()));
    }
    found
}

/// A text in a table of a `Cargo.toml`.
fn value(about: &str, table: &str, name: &str) -> Option<String> {
    let lines = about.lines().skip_while(|line| line.trim() != table).skip(1);
    let mut lines = lines.take_while(|line| !line.starts_with('['));
    let value = lines.find_map(|line| line.strip_prefix(name)?.trim_start().strip_prefix('='))?;
    value.trim_start().strip_prefix('"')?.split('"').next().map(str::to_owned)
}

/// Which licenses a text has. With several, it isn't known whether all of them count or one can choose.
fn named(text: &str) -> Option<String> {
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    let text = words.map(str::to_lowercase).collect::<Vec<_>>().join(" ");
    let has = |words: &&str| text.contains(words);
    let found =
        TEXTS.iter().filter(|(_, has_all, has_none)| has_all.iter().all(has) && !has_none.iter().any(has));
    let found: Vec<&str> = found.map(|(name, ..)| *name).collect();
    (!found.is_empty()).then(|| found.join(" and "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licenses_are_told_by_their_texts() {
        let mit = "Permission is hereby granted, free of charge, to any person obtaining\na copy of this software. The above \
                   copyright notice and this permission\n// notice shall be included in all copies.";
        let bsd = "Redistribution and use in source and binary\n  forms, with or without modification, are permitted.";
        let isc = "Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is \
                   hereby granted";
        let apache = "Apache License\n                 Version 2.0, January 2004";
        for (text, expected) in [
            (mit.to_owned(), Some("MIT")),
            (mit.replace("notice shall", "is"), Some("MIT-0")),
            (apache.to_owned(), Some("Apache-2.0")),
            (format!("{mit}\n\n{apache}"), Some("MIT and Apache-2.0")),
            (bsd.to_owned(), Some("BSD-2-Clause")),
            (
                format!("{bsd} Neither the name may be used to endorse or promote products"),
                Some("BSD-3-Clause"),
            ),
            (format!("{bsd} All advertising materials must say so."), None),
            (format!("{isc}, provided that the above copyright notice appears."), Some("ISC")),
            (format!("{isc}."), Some("0BSD")),
            (
                "Mozilla Public License, version 2.0\n\n“GNU General Public License, Version 2.0”".into(),
                Some("MPL-2.0"),
            ),
            ("GNU GENERAL PUBLIC LICENSE\n  Version 3, 29 June 2007".into(), Some("GPL-3.0")),
            ("GNU LESSER GENERAL PUBLIC LICENSE\n  Version 3, 29 June 2007".into(), Some("LGPL-3.0")),
            ("All rights reserved.".into(), None),
        ] {
            assert_eq!(named(&text).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn a_manifest_has_the_license_in_its_own_table() {
        let about = "[package]\nname = \"a\"\nlicense-file = \"X\"\nlicense = \"MIT\" # why\n\n[dependencies.b]\nlicense = \"no\"\n";
        assert_eq!(value(about, "[package]", "license").as_deref(), Some("MIT"));
        assert_eq!(value(about, "[workspace.package]", "license"), None);
        assert_eq!(value("[package]\nlicense.workspace = true\n", "[package]", "license"), None);
        assert_eq!(module_folder("github.com/BurntSushi/toml@v1.4.0"), "github.com/!burnt!sushi/toml@v1.4.0");
    }
}
