//! Which file it means when code takes something from elsewhere.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use crate::file::File;
use crate::text::regex;

/// A file that names a package or says where imports lead, such as `Cargo.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub path: String,
    pub text: String,
}

/// Whether a file with this path is a [`Manifest`].
pub fn is_manifest(path: &str) -> bool {
    let name = name(path);
    PACKAGES.iter().any(|(_, names)| names.contains(&name)) || SETTINGS.contains(&name)
}

/// The files that make their folder a package, by language.
const PACKAGES: [(Family, &[&str]); 4] = [
    (Family::Rust, &["Cargo.toml"]),
    (Family::Go, &["go.mod"]),
    (Family::Python, &["pyproject.toml", "setup.py"]),
    (Family::Script, &["package.json"]),
];
/// These can give folders short names for imports.
const SETTINGS: [&str; 2] = ["tsconfig.json", "jsconfig.json"];
/// What imports of TypeScript and JavaScript can leave out at the end of a file's path, the first choice first.
const SCRIPT_ENDS: [&str; 14] = [
    "",
    ".ts",
    ".tsx",
    ".mts",
    ".cts",
    ".js",
    ".jsx",
    ".mjs",
    ".cjs",
    "/index.ts",
    "/index.tsx",
    "/index.js",
    "/index.jsx",
    "/index.mjs",
];

/// Languages that find each other's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Rust,
    Go,
    Python,
    /// TypeScript and JavaScript.
    Script,
}

impl Family {
    /// `None` when it isn't known what the file uses.
    pub(crate) fn of(file: &File) -> Option<Family> {
        file.uses.as_ref()?;
        match file.language {
            "Rust" => Some(Family::Rust),
            "Go" => Some(Family::Go),
            "Python" => Some(Family::Python),
            _ => Some(Family::Script),
        }
    }
}

/// Files are known by their place in the list, and the top folder has an empty path.
#[derive(Default)]
pub(crate) struct Resolver<'a> {
    pub(crate) files: Vec<&'a File>,
    by_path: HashMap<&'a str, usize>,
    /// Folders with a manifest.
    packages: HashSet<(Family, &'a str)>,
    /// The name and folder of each crate, with underscores as in code.
    crates: Vec<(String, &'a str)>,
    /// The path of a file's module: its crate's folder and the names below.
    rust_paths: HashMap<usize, Vec<&'a str>>,
    /// The other way round, with `::` between them.
    rust_files: HashMap<String, usize>,
    /// The name and folder of each module, the longest name first.
    go: Vec<(&'a str, &'a str)>,
    /// The first file of each folder with Go.
    go_folders: HashMap<&'a str, usize>,
    aliases: Vec<Alias<'a>>,
}

/// A short name for a folder in imports of TypeScript, such as `@/`.
struct Alias<'a> {
    /// Where it can be used.
    folder: &'a str,
    name: String,
    /// What it stands for, from the project's top folder on.
    to: String,
}

impl<'a> Resolver<'a> {
    pub(crate) fn new(files: Vec<&'a File>, manifests: &[&'a Manifest]) -> Self {
        let by_path = files.iter().enumerate().map(|(i, file)| (&*file.path, i)).collect();
        let mut resolver = Resolver { files, by_path, ..Resolver::default() };
        for manifest in manifests {
            resolver.read(manifest);
        }
        resolver.go.sort_by_key(|(name, _)| Reverse(name.len()));
        resolver.place();
        resolver
    }

    /// Notes the package that a manifest names, or the short names it gives to folders.
    fn read(&mut self, Manifest { path, text }: &'a Manifest) {
        let (folder, own) = (parent(path), name(path));
        let family = PACKAGES.iter().find(|(_, names)| names.contains(&own)).map(|(family, _)| *family);
        match family {
            Some(Family::Rust) => {
                let package = regex!(r#"(?ms)^\[package\].*?^\s*name\s*=\s*"([^"]+)""#).captures(text);
                // One that only holds others is no package.
                let Some(package) = package else { return };
                self.crates.push((package[1].replace('-', "_"), folder));
            }
            Some(Family::Go) => {
                let module = regex!(r#"(?m)^module\s+"?([^\s"]+)"#).captures(text);
                self.go.extend(module.and_then(|module| module.get(1)).map(|name| (name.as_str(), folder)));
            }
            // SvelteKit has it without any settings.
            Some(Family::Script) => {
                self.aliases.push(Alias { folder, name: "$lib/".into(), to: below(folder, "src/lib/") });
            }
            Some(Family::Python) => {}
            None => self.aliases.extend(short_names(folder, text)),
        }
        self.packages.extend(family.map(|family| (family, folder)));
    }

    /// Notes which module each file in Rust and each folder in Go is.
    fn place(&mut self) {
        for (at, file) in self.files.iter().enumerate() {
            let path = &*file.path;
            match Family::of(file) {
                Some(Family::Go) => _ = self.go_folders.entry(parent(path)).or_insert(at),
                Some(Family::Rust) => {
                    let Some(folder) = self.package(at) else { continue };
                    let module = rust_module(folder, path);
                    let key = module.join("::");
                    // A crate can have both `lib.rs` and `main.rs`. Others see the first one.
                    if !self.rust_files.contains_key(&key) || name(path) == "lib.rs" {
                        self.rust_files.insert(key, at);
                    }
                    self.rust_paths.insert(at, module);
                }
                _ => {}
            }
        }
    }

    /// The folder of the package that a file is in. `None` when that can't be told, or doesn't matter.
    pub(crate) fn package(&self, file: usize) -> Option<&'a str> {
        let file = self.files[file];
        let family = Family::of(file)?;
        let found = above(&file.path).find(|folder| self.packages.contains(&(family, *folder)));
        // Without a manifest, everything is one package. Code in Rust can't be used without a crate.
        found.or((family != Family::Rust).then_some(""))
    }

    /// The path of a file's module in Rust. A file that a program begins with has only one name.
    pub(crate) fn rust_path(&self, file: usize) -> Option<&[&'a str]> {
        self.rust_paths.get(&file).map(Vec::as_slice)
    }

    /// The name of the Go module in this folder.
    pub(crate) fn go_name(&self, folder: &str) -> Option<&'a str> {
        self.go.iter().find(|(_, other)| *other == folder).map(|(name, _)| *name)
    }

    /// The file that `path` means in `file`. In Go, that is the first one of a folder. `None` when it leads out of
    /// the project.
    pub(crate) fn find(&self, file: usize, path: &str) -> Option<usize> {
        match Family::of(self.files[file])? {
            Family::Rust => self.rust(file, path, 0),
            Family::Go => self.go(file, path),
            Family::Python => self.python(file, path),
            Family::Script => self.script(file, path),
        }
    }

    fn rust(&self, file: usize, path: &str, depth: usize) -> Option<usize> {
        /// Names can be passed on in a circle.
        const DEEPEST: usize = 8;
        let at = self.spelled_out(self.rust_path(file)?, path)?;
        // The rest of it is something in that file.
        let found = |n: usize| Some((n, *self.rust_files.get(&at[..n].join("::"))?));
        let (n, found) = (1..=at.len()).rev().find_map(found)?;
        // The file that a crate begins with often only passes on what is in others.
        let passed_on = || {
            let name = at.get(1).filter(|_| n == 1 && depth < DEEPEST)?;
            let mut uses = self.files[found].uses.iter().flatten();
            let one = uses.find(|one| one.passes_on.as_deref() == Some(*name))?;
            self.rust(found, &one.path, depth + 1)
        };
        Some(passed_on().unwrap_or(found))
    }

    /// What `path` means in the module `own`, as a crate's folder and the names below.
    fn spelled_out<'p>(&self, own: &[&'a str], path: &'p str) -> Option<Vec<&'p str>>
    where
        'a: 'p,
    {
        let mut names = path.split("::").filter(|name| !name.is_empty());
        let mut at = match names.next()? {
            "crate" => own[..1].to_vec(),
            "self" => own.to_vec(),
            "super" => own[..own.len() - 1].to_vec(),
            first => {
                // A module inside of this one comes before a crate with that name.
                let inner = [own, &[first]].concat();
                let is_inner = self.rust_files.contains_key(&inner.join("::"));
                if is_inner { inner } else { vec![self.crates.iter().find(|(name, _)| name == first)?.1] }
            }
        };
        for name in names.filter(|name| *name != "self") {
            // There is nothing above the crate.
            at.last()?;
            if name == "super" {
                at.pop();
            } else {
                at.push(name);
            }
        }
        Some(at)
    }

    fn go(&self, file: usize, path: &str) -> Option<usize> {
        let own = &self.files[file].path;
        let found = |&(name, folder): &(&str, &str)| {
            let rest = path.strip_prefix(name).filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
            let folder_of = below(folder, rest.trim_start_matches('/'));
            let found = *self.go_folders.get(folder_of.trim_end_matches('/'))?;
            Some((name.len(), is_in(own, folder), found))
        };
        // Copies of a module have the same name. Then it means its own.
        self.go
            .iter()
            .filter_map(found)
            .max_by_key(|(length, is_own, _)| (*length, *is_own))
            .map(|(.., at)| at)
    }

    fn python(&self, file: usize, path: &str) -> Option<usize> {
        let own = &*self.files[file].path;
        let name = path.trim_start_matches('.');
        let dots = path.len() - name.len();
        let names: Vec<&str> = name.split('.').filter(|name| !name.is_empty()).collect();
        let at = |folder: &str, n: usize| {
            let base = below(folder, &names[..n].join("/"));
            let base = base.trim_end_matches('/');
            let package = below(base, "__init__.py");
            self.by_path.get(&*format!("{base}.py")).or_else(|| self.by_path.get(&*package)).copied()
        };
        // The last name can be something in the file.
        let within = |folder: &str, least: usize| {
            (names.len().saturating_sub(1).max(least)..=names.len()).rev().find_map(|n| at(folder, n))
        };
        if dots > 0 {
            return within(above(own).nth(dots - 1)?, 0);
        }
        // Python looks in the folder that a program was started in, which is never one inside of a package.
        let is_package = |folder: &str| self.by_path.contains_key(&*below(folder, "__init__.py"));
        let mut roots = above(own).filter(|folder| !is_package(folder));
        roots.find_map(|root| within(root, 1).or_else(|| within(&below(root, "src"), 1)))
    }

    fn script(&self, file: usize, path: &str) -> Option<usize> {
        let own = &*self.files[file].path;
        let find = |path: &str| {
            // Code can import `./x.js` and mean `x.ts`.
            let without = regex!(r"\.[cm]?jsx?$").replace(path, "");
            let mut paths =
                [path, &*without].into_iter().flat_map(|path| SCRIPT_ENDS.map(|end| format!("{path}{end}")));
            paths.find_map(|path| self.by_path.get(path.trim_start_matches('/')).copied())
        };
        if path.starts_with('.') {
            return find(&join(parent(own), path)?);
        }
        let aliases = self.aliases.iter().filter(|alias| is_in(own, alias.folder));
        aliases
            .filter_map(|alias| join(&alias.to, path.strip_prefix(&*alias.name)?))
            .find_map(|path| find(&path))
    }
}

/// The path of a module in a crate, whose folder comes first.
fn rust_module<'a>(folder: &'a str, path: &'a str) -> Vec<&'a str> {
    let rest = path[folder.len()..].trim_start_matches('/');
    let Some(rest) = rest.strip_prefix("src/").filter(|rest| !rest.starts_with("bin/")) else {
        // An example or another program is a crate of its own.
        return vec![path];
    };
    let mut module = vec![folder];
    module.extend(rest.strip_suffix(".rs").unwrap_or(rest).split('/'));
    if ["lib.rs", "main.rs"].contains(&rest) || module.last() == Some(&"mod") {
        module.pop();
    }
    module
}

/// The short names for folders in the settings of TypeScript. Those for single files are left out.
fn short_names<'a>(folder: &'a str, settings: &str) -> Vec<Alias<'a>> {
    let base = regex!(r#""baseUrl"\s*:\s*"([^"]*)""#).captures(settings);
    let base = base.and_then(|base| join(folder, &base[1])).unwrap_or_else(|| folder.into());
    let pairs = regex!(r#""([^"*]+)\*"\s*:\s*\[\s*"([^"*]*)\*""#).captures_iter(settings);
    let alias =
        |pair: regex::Captures| Some(Alias { folder, name: pair[1].into(), to: join(&base, &pair[2])? });
    pairs.filter_map(alias).collect()
}

/// Whether a path is the same as `other` or in that folder.
pub(crate) fn is_in(path: &str, other: &str) -> bool {
    path.strip_prefix(other).is_some_and(|rest| other.is_empty() || rest.is_empty() || rest.starts_with('/'))
}

/// The folder that a file or folder is in.
pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub(crate) fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// All folders that a file is in, the innermost first and the top folder last.
pub(crate) fn above(path: &str) -> impl Iterator<Item = &str> {
    let start = (!path.is_empty()).then(|| parent(path));
    std::iter::successors(start, |folder| (!folder.is_empty()).then(|| parent(folder)))
}

/// `path` from the top folder on, when it is in `folder`.
fn below(folder: &str, path: &str) -> String {
    if folder.is_empty() { path.into() } else { format!("{folder}/{path}") }
}

/// The same for a path that can have dots. `None` when it leads out of the project.
fn join(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file that `path` means in the first of `files`.
    fn find(files: &[(&str, &str)], manifests: &[(&str, &str)], path: &str) -> Option<String> {
        let files: Vec<File> =
            files.iter().map(|(path, text)| crate::read(path, text).unwrap().unwrap()).collect();
        let manifest = |(path, text): &(&str, &str)| Manifest { path: (*path).into(), text: (*text).into() };
        let manifests: Vec<_> = manifests.iter().map(manifest).collect();
        let resolver = Resolver::new(files.iter().collect(), &manifests.iter().collect::<Vec<_>>());
        resolver.find(0, path).map(|at| files[at].path.clone())
    }

    fn some(path: &str) -> Option<String> {
        Some(path.into())
    }

    #[test]
    fn rust_paths_lead_to_modules_and_through_what_a_crate_passes_on() {
        let manifests = [
            ("Cargo.toml", "[workspace]\nmembers = []\n[workspace.dependencies]\nname = \"no\"\n"),
            ("core/Cargo.toml", "[package]\nversion = \"1\"\nname = \"my-core\"\n[lib]\nname = \"x\"\n"),
            ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
        ];
        let core =
            "pub mod a;\npub use a::{B as C, Thing};\nuse crate::Round as Round;\npub use std::fs::File;\n";
        let files = |first: &'static str| {
            let mut files = vec![
                ("core/src/lib.rs", core),
                ("core/src/a/mod.rs", ""),
                ("core/src/a/b.rs", ""),
                ("core/src/c.rs", ""),
                ("app/src/main.rs", ""),
                ("app/src/bin/tool.rs", ""),
            ];
            let at = files.iter().position(|(path, _)| *path == first).unwrap();
            files.swap(0, at);
            files
        };
        let from = |file, path| find(&files(file), &manifests, path);
        assert_eq!(from("app/src/main.rs", "my_core::a::b::run"), some("core/src/a/b.rs"));
        assert_eq!(from("app/src/main.rs", "my_core::Thing"), some("core/src/a/mod.rs"));
        assert_eq!(from("core/src/c.rs", "crate::C"), some("core/src/a/mod.rs"));
        assert_eq!(from("core/src/c.rs", "super::a::b"), some("core/src/a/b.rs"));
        for own in ["crate::Round", "crate::File", "crate::unknown"] {
            assert_eq!(from("core/src/c.rs", own), some("core/src/lib.rs"), "{own}");
        }
        assert_eq!(from("core/src/a/b.rs", "super::super::c::x"), some("core/src/c.rs"));
        assert_eq!(from("core/src/a/b.rs", "self::inner::super::super::x"), some("core/src/a/mod.rs"));
        assert_eq!(from("core/src/lib.rs", "a::b"), some("core/src/a/b.rs"));
        for outside in ["std::fs", "a::b", "super::super::x"] {
            assert_eq!(from("core/src/c.rs", outside), None, "{outside}");
        }
        assert_eq!(from("app/src/bin/tool.rs", "crate::c"), some("app/src/bin/tool.rs"));
    }

    #[test]
    fn go_imports_lead_to_folders() {
        let manifests = [
            ("go.mod", "module x.org/app\n"),
            ("tool/go.mod", "module x.org/app/tool\n"),
            ("copy/go.mod", "module x.org/app\n"),
        ];
        let files = [("a/a.go", ""), ("main.go", ""), ("tool/b/b.go", ""), ("copy/a/a.go", "")];
        let find = |path| find(&files, &manifests, path);
        assert_eq!(find("x.org/app/tool/b"), some("tool/b/b.go"));
        assert_eq!(find("x.org/app"), some("main.go"));
        assert_eq!(find("x.org/app/a"), some("a/a.go"));
        assert_eq!((find("x.org/apple"), find("fmt")), (None, None));
    }

    #[test]
    fn python_imports_lead_to_files_and_packages() {
        let files = [
            ("src/pkg/sub/a.py", ""),
            ("src/pkg/sub/__init__.py", ""),
            ("src/pkg/sub/types.py", ""),
            ("src/pkg/b.py", ""),
            ("src/pkg/__init__.py", ""),
            ("tool.py", ""),
        ];
        let find = |path| find(&files, &[], path);
        assert_eq!(find("..b.f"), some("src/pkg/b.py"));
        assert_eq!(find("..b"), some("src/pkg/b.py"));
        assert_eq!(find(".f"), some("src/pkg/sub/__init__.py"));
        assert_eq!(find("pkg.b.f"), some("src/pkg/b.py"));
        assert_eq!(find("pkg.sub"), some("src/pkg/sub/__init__.py"));
        assert_eq!(find("tool.f"), some("tool.py"));
        // Not the file beside it, nor a package that only begins like it.
        assert_eq!((find("types"), find("pkg.gone.f"), find("......x")), (None, None, None));
    }

    #[test]
    fn script_imports_guess_the_ending_and_know_short_names() {
        let files = [
            ("web/src/a/main.ts", ""),
            ("web/src/a/x.ts", ""),
            ("web/src/b/index.tsx", ""),
            ("web/src/lib/c.js", ""),
            ("index.js", ""),
        ];
        let settings = "{ // Comment\n \"compilerOptions\": { \"baseUrl\": \"./src\", \"paths\": { \"@/*\": [\"./*\"] } } }";
        let manifests = [("web/tsconfig.json", settings), ("web/package.json", "{}")];
        let find = |path| find(&files, &manifests, path);
        assert_eq!(find("./x.js"), some("web/src/a/x.ts"));
        assert_eq!(find("../b"), some("web/src/b/index.tsx"));
        assert_eq!(find("@/b"), some("web/src/b/index.tsx"));
        assert_eq!(find("$lib/c"), some("web/src/lib/c.js"));
        assert_eq!(find("../../.."), some("index.js"));
        assert_eq!((find("react"), find("@/gone"), find("../../../../x")), (None, None, None));
    }
}
