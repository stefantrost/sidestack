//! The packages a project is built from, as its lockfiles name them. They are written by programs, so that their lines
//! always look the same.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde_json::Value;

use super::versions::Version;
use crate::docs::is_noise;
use crate::facts::Facts;
use crate::programs;
use crate::project::Project;

/// Go's own library, by the name that the lists of known holes have for it.
pub const GO_ITSELF: &str = "stdlib";
/// Larger ones are none.
const LARGEST: u64 = 64 << 20;

/// Where packages come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ecosystem {
    Rust,
    Npm,
    Python,
    Go,
}

impl Ecosystem {
    pub const ALL: [Ecosystem; 4] = [Ecosystem::Rust, Ecosystem::Npm, Ecosystem::Python, Ecosystem::Go];

    /// What the lists of known holes call it.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Ecosystem::Rust => "crates.io",
            Ecosystem::Npm => "npm",
            Ecosystem::Python => "PyPI",
            Ecosystem::Go => "Go",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ecosystem::Rust => "Rust",
            Ecosystem::Npm => "npm",
            Ecosystem::Python => "Python",
            Ecosystem::Go => "Go",
        }
    }

    /// About how large its list is in December 2026, in MB. That of npm is nearly all about malicious packages.
    pub fn megabytes(self) -> usize {
        match self {
            Ecosystem::Rust => 4,
            Ecosystem::Npm => 226,
            Ecosystem::Python => 39,
            Ecosystem::Go => 13,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub version: String,
    /// The lockfiles that name it.
    pub files: Vec<String>,
    /// Whether it is only there for work on the project. Only known of npm.
    pub is_dev: bool,
}

/// A project that is built from a package.
pub type Use = (Project, Package);

impl Package {
    /// Whether this is its name, as far as its ecosystem tells names apart.
    pub(crate) fn is_called(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
            || self.ecosystem == Ecosystem::Python && self.name == python_name(name)
    }
}

/// A name and a version, and whether it is only there for work on the project.
type Named = (String, String, bool);

/// All packages of a project, each version once, by name.
pub(crate) fn read(facts: &Facts) -> Result<Vec<Package>> {
    let mut all: BTreeMap<(Ecosystem, String, String), Package> = BTreeMap::new();
    let is_built = |part: &str| is_noise(part) && !part.starts_with('.');
    for path in facts.all_files()? {
        let file = facts.project.path.join(&path);
        let Some((ecosystem, read)) = reader(&path) else { continue };
        let is_ours = !path.iter().any(|part| is_built(&part.to_string_lossy()));
        if !is_ours || fs::metadata(&file).map_or(true, |file| file.len() > LARGEST) {
            continue;
        }
        let path = path.to_string_lossy();
        for (name, version, is_dev) in read(&String::from_utf8_lossy(&fs::read(&file).unwrap_or_default())) {
            let key = (ecosystem, name.clone(), version.clone());
            let new = || Package { ecosystem, name, version, files: Vec::new(), is_dev: true };
            let package = all.entry(key).or_insert_with(new);
            package.is_dev &= is_dev;
            if !package.files.iter().any(|file| *file == path) {
                package.files.push(path.to_string());
            }
        }
    }
    Ok(all.into_values().collect())
}

type Reader = fn(&str) -> Vec<Named>;

/// What reads a file, if it is a lockfile.
fn reader(path: &Path) -> Option<(Ecosystem, Reader)> {
    let name = path.file_name()?.to_str()?;
    Some(match name {
        "Cargo.lock" => (Ecosystem::Rust, cargo as Reader),
        "package-lock.json" | "npm-shrinkwrap.json" => (Ecosystem::Npm, npm),
        "pnpm-lock.yaml" => (Ecosystem::Npm, pnpm),
        "yarn.lock" => (Ecosystem::Npm, yarn),
        "bun.lock" => (Ecosystem::Npm, bun),
        "uv.lock" | "poetry.lock" => (Ecosystem::Python, python),
        "go.mod" => (Ecosystem::Go, go),
        _ if name.starts_with("requirements") && name.ends_with(".txt") => (Ecosystem::Python, requirements),
        _ => return None,
    })
}

/// The tables `[[package]]` of a TOML file: name, version and where it is from.
fn tables(text: &str) -> impl Iterator<Item = (String, String, Option<&str>)> {
    text.split("[[package]]").skip(1).filter_map(|table| {
        let value = |name: &str| {
            // Tables inside of this one come after its own values.
            let own = table.lines().skip(1).take_while(|line| !line.starts_with('['));
            own.filter_map(|line| line.split_once(" = "))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value)
        };
        let text = |name: &str| Some(value(name)?.trim_matches('"').to_owned());
        Some((text("name")?, text("version")?, value("source")))
    })
}

/// Those from crates.io. Others have no list of known holes.
fn cargo(text: &str) -> Vec<Named> {
    let is_known = |source: Option<&str>| source.is_some_and(|source| source.contains("crates.io-index"));
    tables(text)
        .filter(|(.., source)| is_known(*source))
        .map(|(name, version, _)| (name, version, false))
        .collect()
}

/// uv names the source of each package, Poetry only those that aren't from PyPI.
fn python(text: &str) -> Vec<Named> {
    let is_known = |source: Option<&str>| source.is_none_or(|source| source.contains("registry"));
    let known = tables(text).filter(|(.., source)| is_known(*source));
    known.map(|(name, version, _)| (python_name(&name), version, false)).collect()
}

/// `Foo_Bar` and `foo-bar` are the same package.
pub(crate) fn python_name(name: &str) -> String {
    static BETWEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new("[-_.]+").expect("valid pattern"));
    BETWEEN.replace_all(&name.to_lowercase(), "-").into_owned()
}

fn requirements(text: &str) -> Vec<Named> {
    static EXACT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\s*([\w.-]+)(?:\[[^\]]*\])?\s*===?\s*([\w.!+-]+)").expect("valid pattern")
    });
    EXACT.captures_iter(text).map(|c| (python_name(&c[1]), c[2].to_owned(), false)).collect()
}

fn npm(text: &str) -> Vec<Named> {
    let Ok(lock) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let mut all = Vec::new();
    match lock.get("packages").and_then(Value::as_object) {
        Some(packages) => {
            for (path, package) in packages {
                // Others are folders of the project.
                let Some((_, name)) = path.rsplit_once("node_modules/") else { continue };
                all.extend(npm_package(package.get("name").and_then(Value::as_str).unwrap_or(name), package));
            }
        }
        // Before npm 7, those that a package needs are inside of it.
        None => npm_inside(&lock, &mut all),
    }
    all
}

fn npm_inside(package: &Value, all: &mut Vec<Named>) {
    for (name, package) in package.get("dependencies").and_then(Value::as_object).into_iter().flatten() {
        all.extend(npm_package(name, package));
        npm_inside(package, all);
    }
}

fn npm_package(name: &str, package: &Value) -> Option<Named> {
    let is = |key: &str| package.get(key).and_then(Value::as_bool).unwrap_or(false);
    let version = package.get("version")?.as_str()?;
    (!is("link")).then(|| (name.into(), version.into(), is("dev") || is("devOptional")))
}

/// Lines such as `  '@a/b@1.2.3(c@4.5.6)':` in the part `packages`.
fn pnpm(text: &str) -> Vec<Named> {
    let part = text.lines().skip_while(|line| *line != "packages:").skip(1);
    let part = part.take_while(|line| line.is_empty() || line.starts_with(' '));
    let keys = part.filter(|line| line.starts_with("  ") && !line.starts_with("   "));
    let named = keys.filter_map(|line| {
        let key = line.trim().trim_end_matches(':').trim_matches('\'').trim_start_matches('/');
        name_and_version(key.split('(').next()?)
    });
    named.collect()
}

/// `name@1.2.3`, where a name can begin with an `@`, too.
fn name_and_version(text: &str) -> Option<Named> {
    let (name, version) = text.rsplit_once('@').filter(|(name, _)| !name.is_empty())?;
    version.starts_with(|c: char| c.is_ascii_digit()).then(|| (name.into(), version.into(), false))
}

/// Blocks that begin with `"a@^1", a@~1.2:` and have a line `version "1.2.3"`, or `version: 1.2.3` in newer files.
fn yarn(text: &str) -> Vec<Named> {
    let (mut all, mut name) = (Vec::new(), None);
    for line in text.lines() {
        if !line.starts_with([' ', '#']) {
            let first = line.trim_start_matches('"').split([',', '"', ':']).next().unwrap_or_default();
            // `npm:` stands in front of the range in newer files.
            let at = first.char_indices().skip(1).find(|(_, c)| *c == '@').map(|(at, _)| at);
            name = at.map(|at| first[..at].to_owned());
        } else if let Some(version) = line.strip_prefix("  version")
            && let Some(name) = name.take()
        {
            let version = version.trim_matches([' ', ':', '"']);
            // The project's own packages have none.
            all.extend((version != "0.0.0-use.local").then(|| (name, version.to_owned(), false)));
        }
    }
    all
}

/// Lines such as `"a": ["a@1.2.3", ...`.
fn bun(text: &str) -> Vec<Named> {
    static FIRST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?m)^\s*"[^"]+": \["([^"]+)""#).expect("valid pattern"));
    FIRST.captures_iter(text).filter_map(|c| name_and_version(c.get(1)?.as_str())).collect()
}

/// The modules that are needed, and Go itself.
fn go(text: &str) -> Vec<Named> {
    let (mut all, mut block) = (Vec::new(), "");
    for line in text.lines().map(|line| line.split("//").next().unwrap_or_default().trim()) {
        if let Some(name) = line.strip_suffix('(') {
            block = name.trim();
        } else if line == ")" {
            block = "";
        } else if let Some(needed) = line.strip_prefix("require ").or((block == "require").then_some(line)) {
            let named = needed.trim().split_once(" v");
            all.extend(
                named.map(|(name, version)| (name.trim().to_owned(), version.trim().to_owned(), false)),
            );
        }
    }
    all.extend(go_itself(text).map(|version| (GO_ITSELF.into(), version, false)));
    all
}

/// The version of Go that builds the project: the one on this computer, or a newer one that `go.mod` asks for. That
/// one is downloaded then. Without Go here, nothing tells which one is used.
fn go_itself(text: &str) -> Option<String> {
    let line =
        |start: &str| text.lines().find_map(|line| line.strip_prefix(start)).map(|v| v.trim().to_owned());
    let asked = line("toolchain go").or(line("go "));
    let newer = |installed: &String| {
        asked.filter(|asked| Version::new(asked) > Version::new(installed)).unwrap_or(installed.clone())
    };
    go_installed().as_ref().map(newer)
}

fn go_installed() -> Option<String> {
    static INSTALLED: LazyLock<Option<String>> = LazyLock::new(|| {
        // In no project, or this could download the version that it asks for.
        let mut go = Command::new(programs::find("go")?);
        let about =
            programs::run(go.args(["env", "GOVERSION"]).env("GOTOOLCHAIN", "local").current_dir("/")).ok()?;
        Some(about.trim().strip_prefix("go")?.to_owned())
    });
    INSTALLED.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(all: Vec<Named>) -> Vec<String> {
        all.into_iter()
            .map(|(name, version, dev)| format!("{name} {version}{}", if dev { " dev" } else { "" }))
            .collect()
    }

    #[test]
    fn each_lockfile_names_its_packages() {
        let registry = "source = \"registry+https://github.com/rust-lang/crates.io-index\"";
        let cargo = format!(
            "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\n \"url\",\n]\n\n\
             [[package]]\nname = \"url\"\nversion = \"2.5.8\"\n{registry}\nchecksum = \"ab\"\n\n\
             [[package]]\nname = \"own\"\nversion = \"1.0.0\"\nsource = \"git+https://a.dev/own\"\n"
        );
        assert_eq!(named(super::cargo(&cargo)), ["url 2.5.8"]);

        let uv = "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\nsource = { virtual = \".\" }\n\n[package.metadata]\n\
                  version = \"9\"\n\n[[package]]\nname = \"Typing_Extensions\"\nversion = \"4.1\"\n\
                  source = { registry = \"https://pypi.org/simple\" }\n";
        assert_eq!(named(python(uv)), ["typing-extensions 4.1"]);
        assert_eq!(
            named(python("[[package]]\nname = \"a\"\nversion = \"1\"\ndescription = \"\"\n")),
            ["a 1"]
        );
        let lines =
            "Django==5.2.8\nblack[d] == 25.1 ; python_version > '3'\nother>=1\n# old==1\n-r more.txt\n";
        assert_eq!(named(requirements(lines)), ["django 5.2.8", "black 25.1"]);
    }

    #[test]
    fn the_lockfiles_for_npm_are_all_different() {
        let new = r#"{"packages": {"": {"version": "1.0.0"}, "node_modules/a": {"version": "1.2.3"},
                     "node_modules/a/node_modules/@b/c": {"version": "2.0.0", "dev": true}, "lib": {"version": "3.0.0"},
                     "node_modules/lib": {"link": true}, "node_modules/d": {"name": "real", "version": "4.0.0"}}}"#;
        assert_eq!(named(npm(new)), ["a 1.2.3", "@b/c 2.0.0 dev", "real 4.0.0"]);
        let old =
            r#"{"dependencies": {"a": {"version": "1.2.3", "dependencies": {"b": {"version": "2.0.0"}}}}}"#;
        assert_eq!(named(npm(old)), ["a 1.2.3", "b 2.0.0"]);
        assert!(npm("not JSON").is_empty());

        let pnpm = "lockfileVersion: '9.0'\n\nimporters:\n  .:\n    a@9.9.9:\n\npackages:\n\n  '@b/c@2.0.0':\n    \
                    resolution: {integrity: x}\n\n  a@1.2.3(react@18.0.0):\n    engines: {}\n\nsnapshots:\n  z@1.0.0:\n";
        assert_eq!(named(super::pnpm(pnpm)), ["@b/c 2.0.0", "a 1.2.3"]);
        let yarn = "# yarn lockfile v1\n\n\"@b/c@^2.0.0\", \"@b/c@^2.1.0\":\n  version \"2.1.0\"\n  dependencies:\n    \
                    version \"^9\"\n\na@^1:\n  version \"1.2.3\"\n";
        assert_eq!(named(super::yarn(yarn)), ["@b/c 2.1.0", "a 1.2.3"]);
        let berry = "__metadata:\n  version: 8\n\n\"a@npm:^1\":\n  version: 1.2.3\n\n\"app@workspace:.\":\n  version: \
                     0.0.0-use.local\n";
        assert_eq!(named(super::yarn(berry)), ["a 1.2.3"]);
        let bun = "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n    \"@b/c\": [\"@b/c@2.0.0\", \"\", {}, \"sha\"],\n    \
                   \"lib\": [\"lib@workspace:lib\"],\n  }\n}\n";
        assert_eq!(named(super::bun(bun)), ["@b/c 2.0.0"]);
    }

    #[test]
    fn go_names_what_it_needs() {
        let text = "module a.dev/app\n\ngo 1.21\n\nrequire a.dev/one v1.2.3\n\nrequire (\n\ta.dev/two/v2 v2.0.0 // indirect\n)\n\
                    replace (\n\ta.dev/one v1.2.3 => ../one\n)\nexclude a.dev/two/v2 v2.1.0\n";
        let mut all = named(go(text));
        all.retain(|name| !name.starts_with(GO_ITSELF));
        assert_eq!(all, ["a.dev/one 1.2.3", "a.dev/two/v2 2.0.0"]);
        if go_installed().is_some() {
            assert_eq!(go_itself("go 1.21\ntoolchain go99.1.0\n").as_deref(), Some("99.1.0"));
            assert_eq!(
                go_itself("go 1.2\n"),
                go_installed(),
                "at least that one is needed, but this one is used"
            );
        }
    }
}
