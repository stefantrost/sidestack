//! What the files of a project take from each other and from outside, and what of that is off limits.

use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};

use crate::file::File;
use crate::modules::{Modules, Taken};
use crate::resolve::{Family, Manifest, Resolver, above, is_in, name, parent};
use crate::uses::Use;

pub struct Links<'a> {
    resolver: Resolver<'a>,
    all: Vec<Found<'a>>,
}

struct Found<'a> {
    /// By its place in the list.
    file: usize,
    what: &'a Use,
    /// The file that it means. `None` outside of the project.
    to: Option<usize>,
}

/// What must not use what. Both are a file, a folder or, on the right, the name of something outside as it is
/// written in the code. A file in Rust can also be named without its ending, which includes what is inside of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub from: String,
    pub to: String,
}

/// A place that uses something that is off limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breach {
    pub file: String,
    /// From 1.
    pub line: usize,
    /// What it uses, as it is written there.
    pub what: String,
    pub against: Against,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Against {
    /// By its place in the list.
    Rule(usize),
    /// It reaches past this file, which has what a folder means for others, or into this folder for something that
    /// is marked as its own.
    Boundary(String),
}

/// Finds out what each use in `files` means. `manifests` say how packages are called.
pub fn links<'a, F: Borrow<File>, M: Borrow<Manifest>>(files: &'a [F], manifests: &'a [M]) -> Links<'a> {
    let manifests: Vec<&Manifest> = manifests.iter().map(Borrow::borrow).collect();
    let resolver = Resolver::new(files.iter().map(Borrow::borrow).collect(), &manifests);
    let uses = resolver.files.iter().enumerate();
    let uses = uses.flat_map(|(file, code)| code.uses.iter().flatten().map(move |what| (file, what)));
    let all = uses.map(|(file, what)| Found { file, what, to: resolver.find(file, &what.path) }).collect();
    Links { resolver, all }
}

impl Links<'_> {
    pub fn modules(&self) -> Modules {
        let taken = self.all.iter().filter_map(|Found { file, what, to }| {
            Some(Taken { from: *file, to: (*to)?, line: what.line, path: &what.path })
        });
        Modules::new(&self.resolver, taken)
    }

    /// How many different things one file takes from another one, by the places of both.
    pub fn between(&self) -> BTreeMap<(usize, usize), usize> {
        let mut between = BTreeMap::new();
        for Found { file, to, .. } in &self.all {
            if let Some(to) = to.filter(|to| to != file) {
                *between.entry((*file, to)).or_default() += 1;
            }
        }
        between
    }

    /// The folder of the package that a file is in. `None` when it isn't known what the file uses.
    pub fn package(&self, file: usize) -> Option<&str> {
        self.resolver.package(file)
    }

    /// Whether there is code whose uses are known in this file or folder.
    pub fn has(&self, name: &str) -> bool {
        self.resolver.files.iter().any(|file| file.uses.is_some() && names(name, &file.path))
    }

    /// Where a rule is broken or a boundary passed, in the order of the files.
    pub fn breaches(&self, rules: &[Rule]) -> Vec<Breach> {
        let mut found: Vec<Breach> = Vec::new();
        let faces = self.faces();
        for link in &self.all {
            let broken = rules.iter().enumerate().filter(|(_, rule)| self.breaks(link, rule));
            let broken = broken.map(|(at, _)| Against::Rule(at));
            let passed = self.passes(link, &faces).map(|boundary| Against::Boundary(boundary.into()));
            for against in broken.chain(passed) {
                let (file, line) = (self.path(link.file).to_owned(), link.what.line);
                // Several things in one line are one place to go to, and what is taken out of a module belongs to
                // the line that takes the module.
                let is_inside = |one: &Breach| link.what.path.starts_with(&format!("{}::", one.what));
                let is_known = |one: &Breach| one.against == against && (one.line == line || is_inside(one));
                if !found.iter().rev().take_while(|one| one.file == file).any(is_known) {
                    found.push(Breach { file, line, what: link.what.path.clone(), against });
                }
            }
        }
        found
    }

    fn path(&self, file: usize) -> &str {
        &self.resolver.files[file].path
    }

    fn breaks(&self, Found { file, what, to }: &Found, rule: &Rule) -> bool {
        let own = self.path(*file);
        let leads_there =
            || to.is_some_and(|to| names(&rule.to, self.path(to))) || begins(&what.path, &rule.to);
        names(&rule.from, own) && !names(&rule.to, own) && leads_there()
    }

    /// The boundary that a use passes. The compilers of Rust and Go leave none to pass.
    fn passes(&self, Found { file, what, to }: &Found, faces: &HashMap<&str, usize>) -> Option<&str> {
        let (own, to) = (self.path(*file), (*to)?);
        match Family::of(self.resolver.files[*file])? {
            Family::Python => self.private(to, &what.path).filter(|folder| !is_in(own, folder)),
            Family::Script => {
                // The outermost one, as the others are its own.
                let passed = above(self.path(to)).filter(|folder| !is_in(own, folder));
                let face = passed.filter_map(|folder| faces.get(folder)).last()?;
                (*face != to).then(|| self.path(*face))
            }
            Family::Rust | Family::Go => None,
        }
    }

    /// The folder that has something for itself, by an underscore in front of the name.
    fn private(&self, file: usize, what: &str) -> Option<&str> {
        let is_private = |name: &str| name.starts_with('_') && !name.starts_with("__");
        let path = self.path(file);
        let whole = std::iter::once(path).chain(above(path));
        let marked = whole.filter(|part| is_private(name(part))).last().map(parent);
        marked.or_else(|| what.rsplit('.').next().filter(|name| is_private(name)).map(|_| parent(path)))
    }

    /// By folder, the file with what it means for others: an index that passes on what is in there. Not that of a
    /// whole package, because its own scripts can use everything.
    fn faces(&self) -> HashMap<&str, usize> {
        let mut faces = HashMap::new();
        for Found { file, to, .. } in self.all.iter().filter(|link| link.what.passes_on.is_some()) {
            let path = self.path(*file);
            let (folder, package) = (parent(path), self.resolver.package(*file).unwrap_or_default());
            let is_whole =
                folder.strip_prefix(package).is_some_and(|rest| ["", "src", "/src"].contains(&rest));
            let is_own = to.is_some_and(|to| is_in(self.path(to), folder));
            if name(path).starts_with("index.") && is_own && !is_whole {
                faces.insert(folder, *file);
            }
        }
        faces
    }
}

/// Whether `name` means this file or a folder that it is in.
fn names(name: &str, path: &str) -> bool {
    let name = name.trim_start_matches("./").trim_end_matches('/');
    is_in(path, name) || path.rsplit_once('.').is_some_and(|(path, _)| path == name)
}

/// Whether what is written in the code begins with this name.
fn begins(path: &str, name: &str) -> bool {
    let begins = |name: &str| {
        path.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '.', ':']))
    };
    // Crates have hyphens in their name, but not in code.
    !name.is_empty() && (begins(name) || begins(&name.replace('-', "_")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each place with what it uses and what that is against.
    fn breaches(files: &[(&str, &str)], manifests: &[(&str, &str)], rules: &[(&str, &str)]) -> Vec<String> {
        let files: Vec<File> =
            files.iter().map(|(path, text)| crate::read(path, text).unwrap().unwrap()).collect();
        let manifest = |(path, text): &(&str, &str)| Manifest { path: (*path).into(), text: (*text).into() };
        let manifests: Vec<_> = manifests.iter().map(manifest).collect();
        let rules: Vec<_> =
            rules.iter().map(|(from, to)| Rule { from: (*from).into(), to: (*to).into() }).collect();
        let shown = |Breach { file, line, what, against }: Breach| match against {
            Against::Rule(at) => format!("{file}:{line} {what} {at}"),
            Against::Boundary(boundary) => format!("{file}:{line} {what} past {boundary}"),
        };
        links(&files, &manifests).breaches(&rules).into_iter().map(shown).collect()
    }

    #[test]
    fn a_rule_is_about_files_folders_and_names_from_outside() {
        let files = [
            ("core/src/a.rs", "use ui_kit::{Button, Row};\nuse crate::b::c;\nuse ui_kitten::x;\n"),
            ("core/src/b.rs", "fn f() { ui_kit::draw() }\n#[cfg(test)]\nmod tests { use ui_kit::Test; }\n"),
            ("core/src/b/c.rs", "use crate::a::A;\nuse super::d;\n"),
            ("app/src/main.rs", "use core_lib::a::A;\nuse ui_kit::x;\n"),
        ];
        let manifests = [
            ("core/Cargo.toml", "[package]\nname = \"core-lib\"\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
        ];
        let broken = |rules: &[(&str, &str)]| breaches(&files, &manifests, rules);
        let code = "use ui_kit as kit;\nfn f() { kit::draw() }\nfn g() { other::x() }\n";
        let whole = breaches(&[("core/src/a.rs", code)], &manifests, &[("core", "ui_kit")]);
        assert_eq!(whole, ["core/src/a.rs:1 ui_kit 0"]);
        // Two things in one line are one place.
        let kit = ["core/src/a.rs:1 ui_kit::Button 0", "core/src/b.rs:1 ui_kit::draw 0"];
        assert_eq!(broken(&[("core", "ui-kit")]), kit);
        assert_eq!(broken(&[("./core/", "ui_kit")]), kit);
        // A module with all that is inside of it, on either side.
        assert_eq!(broken(&[("core/src/a", "core/src/b")]), ["core/src/a.rs:2 crate::b::c 0"]);
        assert_eq!(broken(&[("core/src/b", "core/src/a.rs")]), ["core/src/b/c.rs:1 crate::a::A 0"]);
        for core in ["core", "core-lib", "core/src/a.rs"] {
            assert_eq!(
                broken(&[("x", "y"), ("app", core)]),
                ["app/src/main.rs:1 core_lib::a::A 1"],
                "{core}"
            );
        }
        assert_eq!(broken(&[("core", "core"), ("app", "std"), ("cor", "ui_kit")]), [""; 0]);
    }

    #[test]
    fn an_index_that_passes_things_on_is_the_boundary_of_its_folder() {
        let files = [
            ("src/index.ts", "export * from './shop';\n"),
            (
                "src/main.ts",
                "import './shop';\nimport './shop/cart';\nimport './shop/deep/x';\nimport './pages/a';\n",
            ),
            ("src/shop/index.ts", "export { a } from './cart';\n"),
            ("src/shop/cart.ts", "import './deep/x';\n"),
            ("src/shop/deep/index.ts", "export * from './x';\n"),
            ("src/shop/deep/x.ts", "import '../cart';\n"),
            // Only a page with that name.
            ("src/pages/index.tsx", "import './a';\n"),
            ("src/pages/a.ts", ""),
            ("scripts/seed.ts", "import '../src/main';\n"),
        ];
        let expected = [
            "src/main.ts:2 ./shop/cart past src/shop/index.ts",
            "src/main.ts:3 ./shop/deep/x past src/shop/index.ts",
            "src/shop/cart.ts:1 ./deep/x past src/shop/deep/index.ts",
        ];
        assert_eq!(breaches(&files, &[("package.json", "{}")], &[]), expected);
    }

    #[test]
    fn an_underscore_is_the_boundary_in_python() {
        let files = [
            (
                "app/main.py",
                "from db._impl.pool import Pool\nfrom db.api import _open, close\nfrom db import __version__\n",
            ),
            ("db/__init__.py", ""),
            ("db/api.py", "from ._impl.pool import Pool\nfrom .other import _own\n"),
            ("db/other.py", ""),
            ("db/_impl/pool.py", "from _thread import x\n"),
        ];
        let expected = ["app/main.py:1 db._impl.pool.Pool past db", "app/main.py:2 db.api._open past db"];
        assert_eq!(breaches(&files, &[], &[]), expected);
    }

    #[test]
    fn it_is_known_whether_a_name_has_code() {
        let files = ["core/src/a.rs", "web/a.css"].map(|path| crate::read(path, "").unwrap().unwrap());
        let links = links(&files, &[] as &[Manifest]);
        assert_eq!(
            ["core", "core/src/a", "cor", "web"].map(|name| links.has(name)),
            [true, true, false, false]
        );
    }
}
