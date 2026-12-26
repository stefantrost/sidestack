//! Which file or folder an import means.

use std::collections::{HashMap, HashSet};

use crate::facts::Import;
use crate::language::{Family, Grammar};
use crate::text::{dirname, join, regex};

/// Where an import leads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    /// A file, or in Go a folder.
    pub(crate) scope: String,
    /// Set when the import names one thing in the module.
    pub(crate) name: Option<String>,
}

/// go.mod or Cargo.toml.
#[derive(Debug)]
pub(crate) struct Manifest {
    pub(crate) path: String,
    pub(crate) text: String,
}

pub(crate) struct Modules<'a> {
    paths: &'a [&'a str],
    known: HashSet<&'a str>,
    /// Name and folder, longest name first.
    go: Vec<(String, &'a str)>,
    /// By file, its module path: crate, a, b.
    rust_path: HashMap<usize, Vec<String>>,
    /// The other way round, with `::` between the names.
    rust_file: HashMap<String, usize>,
}

/// What the manifests with this file name call their projects, each with its folder.
fn names_in<'a>(manifests: &'a [Manifest], file: &str, name: &regex::Regex) -> Vec<(String, &'a str)> {
    let manifests = manifests.iter().filter(|m| m.path.ends_with(file));
    manifests.filter_map(|m| Some((name.captures(&m.text)?[1].to_owned(), dirname(&m.path)))).collect()
}

/// The module path of a file in Rust: crate, a, b. `crates` are names and folders, the innermost first.
fn rust_module(path: &str, crates: &[(String, &str)]) -> Option<Vec<String>> {
    let (name, rest) = crates.iter().find_map(|(name, folder)| match *folder {
        "." => Some((name, path)),
        folder => Some((name, path.strip_prefix(folder)?.strip_prefix('/')?)),
    })?;
    let rest = rest.strip_prefix("src/").unwrap_or(rest);
    let inside = rest.strip_suffix(".rs").unwrap_or(rest).split('/').map(str::to_owned);
    let mut module: Vec<String> = std::iter::once(name.replace('-', "_")).chain(inside).collect();
    if matches!(module.last().map(String::as_str), Some("mod" | "lib" | "main")) {
        module.pop();
    }
    Some(module)
}

/// Folders where an import in Python can begin. `dots` are those in front of it.
fn python_roots(file: &str, dots: usize) -> Vec<String> {
    let mut folder = dirname(file);
    if dots > 0 {
        for _ in 1..dots {
            folder = dirname(folder);
        }
        return vec![folder.to_owned()];
    }
    // Absolute imports start at any folder above the file.
    let mut roots = Vec::new();
    loop {
        roots.extend([folder.to_owned(), join(folder, "src")]);
        if folder == "." {
            return roots;
        }
        folder = dirname(folder);
    }
}

impl<'a> Modules<'a> {
    pub(crate) fn new(paths: &'a [&'a str], manifests: &'a [Manifest]) -> Self {
        let mut go = names_in(manifests, "go.mod", regex!(r"(?m)^module\s+(\S+)"));
        go.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        let mut crates = names_in(manifests, "Cargo.toml", regex!(r#"(?m)^\s*name\s*=\s*"([^"]+)""#));
        crates.sort_by_key(|(_, folder)| std::cmp::Reverse(folder.len()));

        let mut rust_path = HashMap::new();
        let mut rust_file = HashMap::new();
        for (file, path) in paths.iter().enumerate().filter(|(_, p)| Grammar::of(p) == Some(Grammar::Rust)) {
            let Some(module) = rust_module(path, &crates) else { continue };
            let key = module.join("::");
            // A crate can have both lib.rs and main.rs; other crates see the lib.
            if !rust_file.contains_key(&key) || path.ends_with("lib.rs") {
                rust_file.insert(key, file);
            }
            rust_path.insert(file, module);
        }
        Self { paths, known: paths.iter().copied().collect(), go, rust_path, rust_file }
    }

    /// Where an import leads, or nothing when it leaves the project.
    pub(crate) fn resolve(&self, file: usize, import: &Import) -> Option<Target> {
        match Grammar::of(self.paths[file])?.family() {
            Family::Go => self.go(&import.path),
            Family::Rust => self.rust(file, &import.path.split("::").collect::<Vec<_>>()),
            Family::Python => self.python(file, import),
            Family::Script => self.script(file, import),
        }
    }

    /// Rust: a module usable without importing it, by its path from a file, as after `mod x;` or in `crate::x`.
    pub(crate) fn from(&self, file: usize, path: &[&str]) -> Option<Target> {
        self.rust(file, path)
    }

    /// The same from a file by its path.
    pub(crate) fn below(&self, file: &str, path: &[&str]) -> Option<Target> {
        self.rust(self.paths.iter().position(|other| *other == file)?, path)
    }

    fn go(&self, path: &str) -> Option<Target> {
        self.go.iter().find_map(|(name, folder)| {
            let rest =
                path.strip_prefix(name.as_str()).filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
            Some(Target { scope: join(folder, rest), name: None })
        })
    }

    fn rust(&self, file: usize, segments: &[&str]) -> Option<Target> {
        let own: Vec<&str> = self.rust_path.get(&file)?.iter().map(String::as_str).collect();
        let (first, rest) = segments.split_first()?;
        let path: Vec<&str> = match *first {
            "crate" => [&own[..1], rest].concat(),
            "self" => [&own, rest].concat(),
            "super" => {
                let more = rest.iter().take_while(|s| **s == "super").count();
                [&own[..own.len().saturating_sub(1 + more)], &rest[more..]].concat()
            }
            first if self.rust_file.contains_key(&[&own[..], &[first]].concat().join("::")) => {
                [&own, segments].concat()
            }
            _ => segments.to_vec(),
        };
        if !self.rust_file.contains_key(*path.first()?) {
            return None;
        }
        (1..=path.len()).rev().find_map(|n| {
            let hit = *self.rust_file.get(&path[..n].join("::"))?;
            let name = (n < path.len()).then(|| path[path.len() - 1].to_owned());
            Some(Target { scope: self.paths[hit].to_owned(), name })
        })
    }

    fn script(&self, file: usize, import: &Import) -> Option<Target> {
        if !import.path.starts_with('.') {
            return None;
        }
        const ENDINGS: [&str; 6] = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"];
        let bare = join(dirname(self.paths[file]), &import.path);
        // Code can import "./x.js" and mean x.ts.
        let stem = regex!(r"\.[cm]?jsx?$").replace(&bare, "").into_owned();
        let more = [&stem, &bare].into_iter().flat_map(|s| {
            ENDINGS.iter().flat_map(move |end| [format!("{s}{end}"), format!("{s}/index{end}")])
        });
        let scope =
            std::iter::once(bare.clone()).chain(more).find(|path| self.known.contains(path.as_str()))?;
        Some(Target { scope, name: import.name.clone() })
    }

    fn python(&self, file: usize, import: &Import) -> Option<Target> {
        let path = import.path.trim_start_matches('.');
        let dots = import.path.len() - path.len();
        let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
        let at = |root: &str, parts: &[&str]| self.python_file(&join(root, &parts.join("/")));
        python_roots(self.paths[file], dots).iter().find_map(|root| {
            if let Some(name) = import.name.as_deref()
                && let Some(scope) = at(root, &[&segments, &[name][..]].concat())
            {
                return Some(Target { scope, name: None });
            }
            let scope = (!segments.is_empty()).then(|| at(root, &segments)).flatten()?;
            Some(Target { scope, name: import.name.clone() })
        })
    }

    /// The file of a module or package, without its ending.
    fn python_file(&self, base: &str) -> Option<String> {
        let files = [format!("{base}.py"), format!("{base}/__init__.py")];
        files.into_iter().find(|p| self.known.contains(p.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(
        paths: &[&str],
        manifests: &[(&str, &str)],
        from: usize,
        path: &str,
        name: Option<&str>,
    ) -> Option<(String, Option<String>)> {
        let manifests: Vec<_> = manifests
            .iter()
            .map(|(path, text)| Manifest { path: (*path).to_owned(), text: (*text).to_owned() })
            .collect();
        let import = Import { path: path.to_owned(), name: name.map(str::to_owned) };
        Modules::new(paths, &manifests).resolve(from, &import).map(|t| (t.scope, t.name))
    }
    fn to(scope: &str, name: Option<&str>) -> Option<(String, Option<String>)> {
        Some((scope.to_owned(), name.map(str::to_owned)))
    }

    #[test]
    fn go_imports_lead_to_folders() {
        let (paths, manifests) = (
            ["main.go", "tool/a/a.go"],
            [("go.mod", "module x.org/app\n"), ("tool/go.mod", "module x.org/app/tool\n")],
        );
        assert_eq!(target(&paths, &manifests, 0, "x.org/app/tool/a", None), to("tool/a", None));
        assert_eq!(target(&paths, &manifests, 0, "x.org/app", None), to(".", None));
        assert_eq!(target(&paths, &manifests, 0, "x.org/apple", None), None);
        assert_eq!(target(&paths, &manifests, 0, "fmt", None), None);
    }

    #[test]
    fn rust_paths_lead_to_modules() {
        let paths = ["core/src/lib.rs", "core/src/a/mod.rs", "core/src/a/b.rs", "app/src/main.rs"];
        let manifests = [
            ("core/Cargo.toml", "[package]\nname = \"my-core\""),
            ("app/Cargo.toml", "[package]\nname = \"app\""),
        ];
        assert_eq!(
            target(&paths, &manifests, 3, "my_core::a::b::run", None),
            to("core/src/a/b.rs", Some("run"))
        );
        assert_eq!(
            target(&paths, &manifests, 2, "super::super::Thing", None),
            to("core/src/lib.rs", Some("Thing"))
        );
        assert_eq!(target(&paths, &manifests, 2, "crate::a", None), to("core/src/a/mod.rs", None));
        assert_eq!(target(&paths, &manifests, 0, "a::b", None), to("core/src/a/b.rs", None));
        assert_eq!(target(&paths, &manifests, 0, "std::fs", None), None);
        // More `super` than there are modules above.
        assert_eq!(target(&paths, &manifests, 0, "super::super::super::x", None), None);
    }

    #[test]
    fn script_imports_guess_the_ending() {
        let paths = ["a/main.ts", "a/x.ts", "b/index.tsx"];
        assert_eq!(target(&paths, &[], 0, "./x.js", Some("f")), to("a/x.ts", Some("f")));
        assert_eq!(target(&paths, &[], 0, "../b", None), to("b/index.tsx", None));
        assert_eq!(target(&paths, &[], 0, "react", None), None);
    }

    #[test]
    fn python_imports_look_in_the_folders_above() {
        let paths = ["pkg/sub/a.py", "pkg/b.py", "src/lib/__init__.py", "pkg/__init__.py"];
        assert_eq!(target(&paths, &[], 0, "..b", Some("f")), to("pkg/b.py", Some("f")));
        assert_eq!(target(&paths, &[], 0, "..", Some("b")), to("pkg/b.py", None));
        assert_eq!(target(&paths, &[], 0, "pkg.b", None), to("pkg/b.py", None));
        assert_eq!(target(&paths, &[], 0, "lib", Some("g")), to("src/lib/__init__.py", Some("g")));
        assert_eq!(target(&paths, &[], 0, "os", None), None);
    }
}
