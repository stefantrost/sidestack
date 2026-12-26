//! The modules of a project, and which of them use which.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::circles::circles;
use crate::resolve::{Family, Resolver, name, parent};

/// What belongs together in the eyes of the language: in Rust a module right below its crate with all inside of
/// it, in Go a folder, and in other languages a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    /// Where it is: a file, or in Go a folder.
    pub path: String,
    /// The file to begin with.
    pub file: String,
    /// How many files it has, without tests.
    pub files: usize,
    /// The package it is in, by its place in [`Modules::packages`].
    pub package: usize,
    /// Others in the same package, by their places in [`Modules::all`].
    pub uses: Vec<usize>,
    pub used_by: Vec<usize>,
    /// How many modules of the package a change to it can reach, over any number of steps. With itself.
    pub reach: usize,
}

/// A crate, a Go module, or what a manifest of another language stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// Its folder. Empty for the top one.
    pub folder: String,
    pub modules: usize,
}

/// That one module uses another one, also in another package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Both by their places in [`Modules::all`].
    pub from: usize,
    pub to: usize,
    /// Where the first use is, from line 1.
    pub file: String,
    pub line: usize,
    /// How many different things it takes from there, as far as the code says. Of a whole module, only Rust does.
    pub things: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Modules {
    /// The one with the most modules first.
    pub packages: Vec<Package>,
    pub all: Vec<Module>,
    pub links: Vec<Link>,
    /// Modules of a package that need each other, by their places in `all`. The largest group first.
    pub loops: Vec<Vec<usize>>,
    /// The module of each file, in the order of the files. `None` for tests, for languages where it isn't known
    /// what uses what, and for files that only begin a crate.
    pub of_files: Vec<Option<usize>>,
}

/// Something that a file takes from another one.
pub(crate) struct Taken<'a> {
    /// Both by their places in the list.
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) line: usize,
    pub(crate) path: &'a str,
}

impl Modules {
    pub(crate) fn new<'a>(resolver: &Resolver, taken: impl Iterator<Item = Taken<'a>>) -> Modules {
        let mut modules = Modules::default();
        modules.place(resolver);
        modules.connect(resolver, taken);
        let next: Vec<Vec<usize>> = modules.all.iter().map(|module| module.uses.clone()).collect();
        modules.loops = circles(&next);
        modules.loops.retain(|group| group.len() > 1);
        modules.loops.iter_mut().for_each(|group| group.sort_by_key(|at| &modules.all[*at].path));
        modules.loops.sort_by_key(|group| (Reverse(group.len()), group[0]));
        for at in 0..modules.all.len() {
            modules.all[at].reach = modules.reached(at);
        }
        modules
    }

    /// How much of a package a change to one of its modules can reach, on average. Also called propagation cost.
    pub fn cost(&self, package: usize) -> f32 {
        let reached: usize = self.all.iter().filter(|m| m.package == package).map(|m| m.reach).sum();
        reached as f32 / self.packages[package].modules.pow(2).max(1) as f32
    }

    /// Few links without which the modules of a loop wouldn't need each other anymore, those that take the least
    /// first. There can be other choices, but none of these could stay.
    pub fn closing(&self, group: &[usize]) -> Vec<&Link> {
        let group: HashSet<usize> = group.iter().copied().collect();
        let is_inside = |link: &&Link| group.contains(&link.from) && group.contains(&link.to);
        let links: Vec<&Link> = self.links.iter().filter(is_inside).collect();
        let places = in_order(&links);
        let (mut closing, onward): (Vec<&Link>, Vec<&Link>) =
            links.into_iter().partition(|link| places[&link.from] > places[&link.to]);
        let mut kept: HashMap<usize, Vec<usize>> = HashMap::new();
        onward.iter().for_each(|link| kept.entry(link.from).or_default().push(link.to));
        // Some of those that lead back in this order don't close anything. The strongest stay.
        closing.sort_by_key(|link| Reverse(link.things));
        closing.retain(|link| {
            let next = |at: usize| kept.get(&at).map(Vec::as_slice).unwrap_or_default();
            let closes = follow(link.to, next).contains(&link.from);
            if !closes {
                kept.entry(link.from).or_default().push(link.to);
            }
            closes
        });
        closing.reverse();
        closing
    }

    /// Finds the modules and packages, and which files belong to them.
    fn place(&mut self, resolver: &Resolver) {
        let mut packages: HashMap<(Family, &str), usize> = HashMap::new();
        let mut known: HashMap<(usize, String), usize> = HashMap::new();
        for (at, file) in resolver.files.iter().enumerate() {
            // One without code of its own has nothing but tests or comments.
            let family = Family::of(file).filter(|_| file.lines > 0);
            let found =
                family.and_then(|family| Some((family, resolver.package(at)?, unit(resolver, family, at)?)));
            let Some((family, folder, (name, path))) = found else {
                self.of_files.push(None);
                continue;
            };
            let package = *packages.entry((family, folder)).or_insert_with(|| self.add_package(folder));
            // In Rust, the files of a module have only its name in common.
            let key = if family == Family::Rust { name.clone() } else { path.clone() };
            let module = *known
                .entry((package, key))
                .or_insert_with(|| self.add_module(package, name, path.clone(), file.path.clone()));
            self.all[module].files += 1;
            if resolver.rust_path(at).is_some_and(|names| names.len() == 2) {
                (self.all[module].path, self.all[module].file) = (path, file.path.clone());
            }
            self.of_files.push(Some(module));
        }
        self.sort_packages();
    }

    /// Adds one without modules, and tells its place.
    fn add_package(&mut self, folder: &str) -> usize {
        self.packages.push(Package { folder: folder.into(), modules: 0 });
        self.packages.len() - 1
    }

    /// Adds one without files to a package, and tells its place.
    fn add_module(&mut self, package: usize, name: String, path: String, file: String) -> usize {
        self.packages[package].modules += 1;
        let (uses, used_by) = (Vec::new(), Vec::new());
        self.all.push(Module { name, path, file, files: 0, package, uses, used_by, reach: 0 });
        self.all.len() - 1
    }

    fn sort_packages(&mut self) {
        let mut order: Vec<usize> = (0..self.packages.len()).collect();
        order.sort_by_key(|at| Reverse(self.packages[*at].modules));
        self.packages = order.iter().map(|at| self.packages[*at].clone()).collect();
        for module in &mut self.all {
            module.package = order.iter().position(|at| *at == module.package).unwrap_or_default();
        }
    }

    /// Finds the links, and with them which modules of a package use each other.
    fn connect<'a>(&mut self, resolver: &Resolver, taken: impl Iterator<Item = Taken<'a>>) {
        let mut known: HashMap<(usize, usize), usize> = HashMap::new();
        // What each link takes, in the order of the links.
        let mut things: Vec<Vec<&str>> = Vec::new();
        for Taken { from: own, to, line, path } in taken {
            let (Some(from), Some(to)) = (self.of_files[own], self.of_files[to]) else { continue };
            if from == to {
                continue;
            }
            let link = *known.entry((from, to)).or_insert_with(|| {
                let file = resolver.files[own].path.clone();
                self.links.push(Link { from, to, file, line, things: 0 });
                things.push(Vec::new());
                if self.all[from].package == self.all[to].package {
                    self.all[from].uses.push(to);
                    self.all[to].used_by.push(from);
                }
                self.links.len() - 1
            });
            things[link].push(path);
        }
        for (link, things) in self.links.iter_mut().zip(things) {
            link.things = count_different(things);
        }
    }

    fn reached(&self, module: usize) -> usize {
        follow(module, |at| &self.all[at].used_by).len()
    }
}

/// How many different things these paths take. A module is only there for what is taken out of it.
fn count_different(mut paths: Vec<&str>) -> usize {
    paths.sort_unstable();
    paths.dedup_by(|next, path| {
        let is_inside =
            next.strip_prefix(*path).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
        if is_inside {
            *path = *next;
        }
        is_inside
    });
    paths.len()
}

/// The modules that have no place in the order yet.
struct Unplaced<'a> {
    links: &'a [&'a Link],
    /// How much each of them uses of the others, and how much of it they use.
    weights: BTreeMap<usize, (usize, usize)>,
}

impl<'a> Unplaced<'a> {
    fn new(links: &'a [&'a Link]) -> Self {
        let mut weights: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        for link in links {
            weights.entry(link.from).or_default().0 += link.things;
            weights.entry(link.to).or_default().1 += link.things;
        }
        Unplaced { links, weights }
    }

    /// One that uses none of the others.
    fn using_nothing(&self) -> Option<usize> {
        self.weights.iter().find(|(_, (uses, _))| *uses == 0).map(|(at, _)| *at)
    }

    /// One that nothing uses, or else the one that uses most for how much it is used.
    fn using_most(&self) -> Option<usize> {
        let lead = |(uses, used): (usize, usize)| {
            if used == 0 { isize::MAX } else { uses as isize - used as isize }
        };
        self.weights.iter().max_by_key(|(_, both)| lead(**both)).map(|(at, _)| *at)
    }

    /// Takes one out, so that its links don't count for the others anymore.
    fn remove(&mut self, at: usize) {
        self.weights.remove(&at);
        for link in self.links {
            if let Some(user) = self.weights.get_mut(&link.from).filter(|_| link.to == at) {
                user.0 -= link.things;
            } else if let Some(used) = self.weights.get_mut(&link.to).filter(|_| link.from == at) {
                used.1 -= link.things;
            }
        }
    }
}

/// The place of each module in an order in which few links lead back. A perfect one would take too long to find,
/// so this is the way of Eades, Lin and Smyth (1993): what uses nothing comes last, what nothing uses comes first,
/// and then what uses most for how much it is used.
fn in_order(links: &[&Link]) -> HashMap<usize, usize> {
    let mut unplaced = Unplaced::new(links);
    let (mut first, mut last) = (Vec::new(), Vec::new());
    loop {
        if let Some(at) = unplaced.using_nothing() {
            unplaced.remove(at);
            last.push(at);
        } else if let Some(at) = unplaced.using_most() {
            unplaced.remove(at);
            first.push(at);
        } else {
            break;
        }
    }
    first.into_iter().chain(last.into_iter().rev()).enumerate().map(|(place, at)| (at, place)).collect()
}

/// All that can be reached from `start`, with itself.
fn follow<'a>(start: usize, next: impl Fn(usize) -> &'a [usize]) -> HashSet<usize> {
    let mut found = HashSet::from([start]);
    let mut open = vec![start];
    while let Some(at) = open.pop() {
        open.extend(next(at).iter().copied().filter(|next| found.insert(*next)));
    }
    found
}

/// The name and the path of the module that a file belongs to.
fn unit(resolver: &Resolver, family: Family, file: usize) -> Option<(String, String)> {
    let path = &*resolver.files[file].path;
    Some(match family {
        // The file that a crate begins with only puts it together. As a module, it would be in nearly every loop.
        Family::Rust => ((*resolver.rust_path(file)?.get(1)?).into(), path.into()),
        Family::Go => match parent(path) {
            "" => (name(resolver.go_name("").unwrap_or(".")).into(), ".".into()),
            folder => (name(folder).into(), folder.into()),
        },
        Family::Python | Family::Script => {
            let own = name(path);
            // There are many with these names.
            let is_common = own == "__init__.py" || own.starts_with("index.");
            let folder = Some(name(parent(path))).filter(|folder| is_common && !folder.is_empty());
            (folder.map_or(own.into(), |folder| format!("{folder}/{own}")), path.into())
        }
    })
}

#[cfg(test)]
mod tests {
    use crate::file::File;
    use crate::{Manifest, Modules, links};

    fn measured(files: &[(&str, &str)], manifests: &[(&str, &str)]) -> Modules {
        let files: Vec<File> =
            files.iter().map(|(path, text)| crate::read(path, text).unwrap().unwrap()).collect();
        let manifest = |(path, text): &(&str, &str)| Manifest { path: (*path).into(), text: (*text).into() };
        links(&files, &manifests.iter().map(manifest).collect::<Vec<_>>()).modules()
    }

    /// Each module with how many files it has, those it uses, and how many a change to it can reach.
    fn shape(modules: &Modules) -> Vec<String> {
        let names =
            |all: &[usize]| all.iter().map(|at| &*modules.all[*at].name).collect::<Vec<_>>().join(" ");
        let shape = modules.all.iter();
        shape
            .map(|m| {
                format!("{} {} > {} < {}, {}", m.name, m.files, names(&m.uses), names(&m.used_by), m.reach)
            })
            .collect()
    }

    const CRATES: [(&str, &str); 2] = [
        ("Cargo.toml", "[package]\nname = \"app\"\n"),
        ("core/Cargo.toml", "[package]\nname = \"my-core\"\n"),
    ];

    #[test]
    fn a_module_in_rust_is_all_that_is_below_its_name() {
        let files = [
            ("src/main.rs", "mod a;\nmod b;\nmod c;\nuse a::A;\nfn main() { b::run() }\n"),
            ("src/a/inner.rs", "use super::A;\nuse crate::b::{B, C};\nuse my_core::x;\n"),
            ("src/a.rs", "mod inner;\npub struct A;\nfn f() { crate::b::run(); inner::go() }\n"),
            ("src/b.rs", "use crate::{A, c};\n#[cfg(test)]\nmod tests { use crate::d::D; }\n"),
            ("src/c.rs", "pub fn c() {}\n"),
            ("src/d.rs", "use crate::a::A;\n"),
            ("src/bin/tool.rs", "use app::c;\n"),
            ("tests/t.rs", "use app::d;\n"),
            ("core/src/lib.rs", "pub mod x;\n"),
            ("core/src/x.rs", "pub fn x() {}\n"),
        ];
        let modules = measured(&files, &CRATES);
        assert_eq!(
            shape(&modules),
            ["a 2 > b < b d, 3", "b 1 > a c < a, 3", "c 1 >  < b, 4", "d 1 > a < , 1", "x 1 >  < , 1"]
        );
        assert_eq!((&*modules.all[0].path, &*modules.all[0].file), ("src/a.rs", "src/a.rs"));
        let packages: Vec<_> = modules.packages.iter().map(|p| (&*p.folder, p.modules)).collect();
        assert_eq!(packages, [("", 4), ("core", 1)]);
        assert_eq!((modules.cost(0), modules.cost(1)), (11.0 / 16.0, 1.0));
        assert_eq!(modules.loops, [[0, 1]]);
        assert_eq!(modules.of_files[..3], [None, Some(0), Some(0)]);
        // `a` takes three things from `b`, and `b` only one from `a`.
        let [link] = modules.closing(&modules.loops[0])[..] else { panic!("{:?}", modules.links) };
        assert_eq!((link.from, link.to, &*link.file, link.line, link.things), (1, 0, "src/b.rs", 1, 1));
        let core = modules.links.iter().find(|link| link.to == 4).unwrap();
        assert_eq!((core.from, core.line), (0, 3), "also into another package");
    }

    #[test]
    fn a_module_is_a_folder_in_go_and_a_file_elsewhere() {
        let go = [
            ("main.go", "package main\nimport \"x.org/app/store\"\n"),
            ("store/a.go", "package store\nimport \"x.org/app/store/db\"\n"),
            ("store/b.go", "package store\nimport \"fmt\"\n"),
            ("store/a_test.go", "package store\nimport \"x.org/app\"\n"),
            ("store/db/db.go", "package db\n"),
        ];
        let modules = measured(&go, &[("go.mod", "module x.org/app\n")]);
        assert_eq!(shape(&modules), ["app 1 > store < , 1", "store 2 > db < app, 2", "db 1 >  < store, 3"]);
        let places: Vec<_> = modules.all.iter().map(|module| (&*module.path, &*module.file)).collect();
        assert_eq!(places, [(".", "main.go"), ("store", "store/a.go"), ("store/db", "store/db/db.go")]);

        let python = [
            ("app/__init__.py", "from .a import f\n"),
            ("app/a.py", "from app import g\nimport os\n"),
            ("app/empty/__init__.py", ""),
            ("app/b.py", "def f():\n    from . import a, empty\n"),
        ];
        let modules = measured(&python, &[]);
        assert_eq!(
            shape(&modules),
            [
                "app/__init__.py 1 > a.py < a.py, 3",
                "a.py 1 > app/__init__.py < app/__init__.py b.py, 3",
                "b.py 1 > a.py < , 1"
            ]
        );
        assert_eq!(modules.loops, [[0, 1]]);
    }

    #[test]
    fn without_the_closing_links_there_is_no_loop() {
        // Everything uses the next two, all the way round.
        let names = ["a", "b", "c", "d", "e"];
        let text =
            |i: usize| format!("import './{}';\nimport './{}';\n", names[(i + 1) % 5], names[(i + 2) % 5]);
        let files: Vec<_> = (0..5).map(|i| (format!("{}.ts", names[i]), text(i))).collect();
        let files: Vec<_> = files.iter().map(|(path, text)| (&**path, &**text)).collect();
        let modules = measured(&files, &[]);
        assert_eq!((modules.loops.len(), modules.loops[0].len(), modules.cost(0)), (1, 5, 1.0));
        let closing = modules.closing(&modules.loops[0]);
        let kept = |without: Option<usize>| {
            let cut = |link: &&crate::Link| {
                closing.iter().enumerate().all(|(i, cut)| Some(i) == without || *cut != *link)
            };
            let mut next = vec![Vec::new(); 5];
            modules.links.iter().filter(cut).for_each(|link| next[link.from].push(link.to));
            super::circles(&next).len()
        };
        assert_eq!(kept(None), 5, "each stands alone");
        assert!(!closing.is_empty() && (0..closing.len()).all(|one| kept(Some(one)) < 5), "none is too many");
        assert_eq!(measured(&[], &[]), Modules::default());
    }
}
