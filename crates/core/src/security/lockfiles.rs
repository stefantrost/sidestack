//! What each kind of lockfile tells: which packages there are, which of them the project itself asks for, and what each one
//! needs. They are written by programs, so that their lines always look the same.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::Command;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::versions::Version;
use crate::programs;

/// Go's own library, by the name that the lists of known holes have for it.
pub const GO_ITSELF: &str = "stdlib";

/// A package in a lockfile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Locked {
    pub(super) name: String,
    pub(super) version: String,
    /// Where it is from, when that isn't where most packages of its kind are.
    pub(super) from: Option<String>,
    pub(super) license: Option<String>,
    /// Whether it is only there for work on the project.
    pub(super) is_dev: bool,
    /// Whether the project itself asks for it.
    pub(super) is_asked: bool,
    /// By their places in the list.
    pub(super) needs: Vec<usize>,
}

/// Reads a lockfile. The function gives the text of a file beside it, by its name. That is empty when there is none.
pub(super) type Reader = fn(&str, &dyn Fn(&str) -> String) -> Vec<Locked>;

/// A package or a folder of the project, before it is known what the names in it stand for.
#[derive(Default)]
struct Node {
    locked: Locked,
    is_own: bool,
    /// What others call it.
    keys: Vec<String>,
    needs: Vec<Wanted>,
    /// What only work on the project needs.
    for_work: Vec<Wanted>,
}

/// What a package is called by another one, with the version if several have that name.
type Wanted = (String, Option<String>);

fn join(nodes: Vec<Node>) -> Vec<Locked> {
    let (own, others): (Vec<Node>, Vec<Node>) = nodes.into_iter().partition(|node| node.is_own);
    let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, node) in others.iter().enumerate() {
        node.keys.iter().for_each(|key| places.entry(key).or_default().push(at));
    }
    let is_it = |at: usize, version: &Option<String>| {
        version.as_ref().is_none_or(|version| others[at].locked.version == *version)
    };
    let find = |wanted: &[Wanted]| -> Vec<usize> {
        let mut found = Vec::new();
        for (key, version) in wanted {
            let same = places.get(key.as_str()).into_iter().flatten();
            found.extend(same.filter(|at| is_it(**at, version)));
        }
        found
    };
    let needs: Vec<Vec<usize>> = others.iter().map(|node| find(&node.needs)).collect();
    let asked: Vec<usize> = own.iter().flat_map(|node| find(&node.needs)).collect();
    let for_work: Vec<usize> = own.iter().flat_map(|node| find(&node.for_work)).collect();
    let all = others.into_iter().zip(needs).map(|(node, needs)| Locked { needs, ..node.locked });
    let mut all: Vec<Locked> = all.collect();
    settle(&mut all, &asked, &for_work);
    all
}

/// Notes what the project asks for, and what is only there for work on it.
fn settle(all: &mut [Locked], asked: &[usize], for_work: &[usize]) {
    if !for_work.is_empty() {
        let used = reach(asked, |at| &all[at].needs);
        all.iter_mut().enumerate().for_each(|(at, one)| one.is_dev = !used.contains(&at));
    }
    asked.iter().chain(for_work).for_each(|at| all[*at].is_asked = true);
}

/// These, and all that they need, also by way of others.
pub(super) fn reach<'a>(from: &[usize], needs: impl Fn(usize) -> &'a [usize]) -> BTreeSet<usize> {
    let (mut found, mut next) = (BTreeSet::new(), from.to_vec());
    while let Some(at) = next.pop() {
        if found.insert(at) {
            next.extend(needs(at));
        }
    }
    found
}

/// A table `[[package]]` of a TOML file.
struct Table<'t>(&'t str);

impl<'t> Table<'t> {
    fn all(text: &'t str) -> impl Iterator<Item = Table<'t>> {
        text.split("[[package]]").skip(1).map(Table)
    }

    /// The lines of a table inside of it, or its own ones without a name. Those come first.
    fn lines(&self, of: &str) -> impl Iterator<Item = &'t str> + use<'t> {
        let (header, is_own) = (format!("[{of}]"), of.is_empty());
        let lines = self.0.lines().skip(1).skip_while(move |line| !is_own && *line != header);
        lines.skip(usize::from(!is_own)).take_while(|line| !line.starts_with('['))
    }

    fn value(&self, of: &str, name: &str) -> Option<&'t str> {
        let mut values = self.lines(of).filter_map(|line| line.split_once(" = "));
        values.find(|(key, _)| *key == name).map(|(_, value)| value)
    }

    fn text(&self, of: &str, name: &str) -> Option<String> {
        Some(self.value(of, name)?.trim_matches('"').to_owned())
    }

    /// What the lines of these tables name, as the pattern has it.
    fn wanted(&self, of: &[&str], pattern: &Regex) -> Vec<Wanted> {
        let lines = of.iter().flat_map(|of| self.lines(of));
        let found = lines.filter_map(|line| pattern.captures(line));
        found.map(|c| (c[1].to_owned(), c.get(2).map(|version| version.as_str().to_owned()))).collect()
    }
}

/// Those without a source are of the project.
pub(super) fn cargo(text: &str, _: &dyn Fn(&str) -> String) -> Vec<Locked> {
    static NEEDED: LazyLock<Regex> = LazyLock::new(|| pattern(r#"^ "([^" ]+)(?: ([^" ]+))?"#));
    let nodes = Table::all(text).filter_map(|table| {
        let (name, source) = (table.text("", "name")?, table.text("", "source"));
        let is_own = source.is_none();
        let from = source.filter(|source| !source.contains("crates.io-index"));
        let version = table.text("", "version")?;
        let locked = Locked { name: name.clone(), version, from, ..Locked::default() };
        Some(Node {
            locked,
            is_own,
            keys: vec![name],
            needs: table.wanted(&[""], &NEEDED),
            ..Node::default()
        })
    });
    join(nodes.collect())
}

/// uv names the source of each package and what the project asks for. Poetry only names sources other than PyPI, and what
/// the project asks for is in the file `pyproject.toml`.
pub(super) fn python(text: &str, beside: &dyn Fn(&str) -> String) -> Vec<Locked> {
    let nodes: Vec<Node> = Table::all(text).filter_map(python_node).collect();
    let is_uv = nodes.iter().any(|node| node.is_own);
    let mut all = join(nodes);
    if !is_uv {
        let asked = asked_by_poetry(&beside("pyproject.toml"));
        all.iter_mut().for_each(|one| one.is_asked = asked.contains(&one.name));
    }
    all
}

fn python_node(table: Table<'_>) -> Option<Node> {
    static OWN: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(virtual|editable|directory) = "));
    static FROM: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\b(?:git|url|path) = "([^"]+)""#));
    static NEEDED: LazyLock<Regex> =
        LazyLock::new(|| pattern(r#"\{ name = "([^"]+)"(?:, version = "([^"]+)")?"#));
    static KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"^([\w.-]+) = "));
    let (name, source) = (python_name(&table.text("", "name")?), table.value("", "source"));
    let is_own = source.is_some_and(|source| OWN.is_match(source));
    let from = source.filter(|_| !is_own).and_then(|source| Some(FROM.captures(source)?[1].to_owned()));
    let locked = Locked {
        // One of the project can be without.
        version: table.text("", "version").or(is_own.then(String::new))?,
        from: from.or_else(|| table.text("package.source", "url")),
        is_dev: table.value("", "groups").is_some_and(|groups| !groups.contains("\"main\""))
            || table.value("", "category") == Some("\"dev\""),
        name: name.clone(),
        ..Locked::default()
    };
    let mut needs = table.wanted(&["", "package.optional-dependencies"], &NEEDED);
    needs.extend(
        table.wanted(&["package.dependencies"], &KEY).into_iter().map(|(n, _)| (python_name(&n), None)),
    );
    let for_work = table.wanted(&["package.dev-dependencies"], &NEEDED);
    Some(Node { locked, is_own, keys: vec![name], needs, for_work })
}

/// Names of packages in `pyproject.toml`: keys in the tables of Poetry, and in newer files texts such as `"a>=1"`.
fn asked_by_poetry(text: &str) -> BTreeSet<String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["']([A-Za-z0-9][\w.-]*)"#));
    let (mut names, mut table, mut is_listing) = (BTreeSet::new(), "", false);
    for line in text.lines() {
        if let Some(header) = line.strip_prefix('[') {
            (table, is_listing) = (header.trim_end().trim_end_matches(']'), false);
        } else if table.starts_with("tool.poetry") && table.ends_with("dependencies") {
            names.extend(line.split_once('=').map(|(name, _)| python_name(name.trim())));
        } else if matches!(table, "project" | "project.optional-dependencies" | "dependency-groups") {
            is_listing |= line.starts_with("dependencies = ") || table != "project";
            if is_listing {
                names.extend(NAME.captures_iter(line).map(|c| python_name(&c[1])));
            }
            is_listing &= !line.trim_end().ends_with(']');
        }
    }
    names
}

/// `Foo_Bar` and `foo-bar` are the same package.
pub(super) fn python_name(name: &str) -> String {
    static BETWEEN: LazyLock<Regex> = LazyLock::new(|| pattern("[-_.]+"));
    BETWEEN.replace_all(&name.to_lowercase(), "-").into_owned()
}

/// Lines such as `a==1.2.3`. Where a program wrote them, comments tell what each one is there for: `# via b`.
pub(super) fn requirements(text: &str, _: &dyn Fn(&str) -> String) -> Vec<Locked> {
    static EXACT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?m)^([\w.-]+)(?:\[[^\]]*\])?[ \t]*===?[ \t]*([\w.!+-]+)(.*(?:\n[ \t]+\S.*)*)")
    });
    let (mut own, mut nodes) = (Node { is_own: true, ..Node::default() }, Vec::new());
    let mut needed_by: Vec<(String, Wanted)> = Vec::new();
    for c in EXACT.captures_iter(text) {
        let (name, version) = (python_name(&c[1]), c[2].to_owned());
        let wanted = (name.clone(), Some(version.clone()));
        let via = c[3].split_once("# via").map(|(_, via)| via.replace(['#', ','], " "));
        // Files such as `-r requirements.in` are of the project.
        if via.as_ref().is_none_or(|via| via.contains("-r ") || via.contains('(')) {
            own.needs.push(wanted.clone());
        }
        let via = via.iter().flat_map(|via| via.split_whitespace());
        needed_by.extend(via.map(|by| (python_name(by), wanted.clone())));
        let locked = Locked { name: name.clone(), version, ..Locked::default() };
        nodes.push(Node { locked, keys: vec![name], ..Node::default() });
    }
    for node in &mut nodes {
        let needed = needed_by.iter().filter(|(by, _)| *by == node.locked.name);
        node.needs = needed.map(|(_, wanted)| wanted.clone()).collect();
    }
    nodes.push(own);
    join(nodes)
}

/// Names in one of the lists of a `package.json`, or of a package in a lockfile. With what is asked for.
fn listed<'v>(package: &'v Value, lists: &[&str]) -> Vec<(&'v str, &'v str)> {
    let lists = lists.iter().filter_map(|list| package.get(*list)?.as_object());
    lists.flatten().map(|(name, range)| (name.as_str(), range.as_str().unwrap_or_default())).collect()
}

const NEEDS: [&str; 3] = ["dependencies", "optionalDependencies", "peerDependencies"];
const FOR_WORK: [&str; 1] = ["devDependencies"];

pub(super) fn npm(text: &str, beside: &dyn Fn(&str) -> String) -> Vec<Locked> {
    let Ok(lock) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let Some(packages) = lock.get("packages").and_then(Value::as_object) else {
        return npm_old(&lock, &beside("package.json"));
    };
    // Others are folders of the project.
    let (mut all, mut places, mut paths) = (Vec::new(), HashMap::new(), Vec::new());
    for (path, package) in packages {
        let Some((_, name)) = path.rsplit_once("node_modules/") else { continue };
        let name = package.get("name").and_then(Value::as_str).unwrap_or(name);
        let Some(locked) = npm_package(name, package) else { continue };
        places.insert(path.clone(), all.len());
        paths.push(path);
        all.push(locked);
    }
    let find = |path: &str, lists: &[&str]| -> Vec<usize> {
        let names = packages.get(path).map(|package| listed(package, lists)).unwrap_or_default();
        names.iter().filter_map(|(name, _)| nearest(&places, path, name, "/node_modules/")).collect()
    };
    for (at, path) in paths.iter().enumerate() {
        all[at].needs = find(path, &NEEDS);
    }
    let own = packages.keys().filter(|path| !path.contains("node_modules/"));
    let asked: Vec<usize> =
        own.flat_map(|path| [find(path, &NEEDS), find(path, &FOR_WORK)].concat()).collect();
    settle(&mut all, &asked, &[]);
    all
}

/// The package that is meant by a name in another one: it is inside of that, or of one of those around it.
fn nearest(places: &HashMap<String, usize>, path: &str, name: &str, between: &str) -> Option<usize> {
    let mut around = path;
    while !around.is_empty() {
        if let Some(at) = places.get(&format!("{around}{between}{name}")) {
            return Some(*at);
        }
        around = around.rsplit_once('/').map_or("", |(around, _)| around);
    }
    places.get(&format!("{}{name}", between.trim_start_matches('/'))).copied()
}

/// Before npm 7, those that a package needs are inside of it.
fn npm_old(lock: &Value, package: &str) -> Vec<Locked> {
    fn add(package: &Value, all: &mut Vec<Locked>) {
        for (name, package) in package.get("dependencies").and_then(Value::as_object).into_iter().flatten() {
            all.extend(npm_package(name, package));
            add(package, all);
        }
    }
    let package: Value = serde_json::from_str(package).unwrap_or_default();
    let asked: Vec<&str> = [listed(&package, &NEEDS), listed(&package, &FOR_WORK)]
        .concat()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    let mut all = Vec::new();
    for (name, package) in lock.get("dependencies").and_then(Value::as_object).into_iter().flatten() {
        let is_asked = asked.contains(&name.as_str());
        all.extend(npm_package(name, package).map(|locked| Locked { is_asked, ..locked }));
        add(package, &mut all);
    }
    all
}

fn npm_package(name: &str, package: &Value) -> Option<Locked> {
    let is = |key: &str| package.get(key).and_then(Value::as_bool).unwrap_or(false);
    let text = |key: &str| package.get(key).and_then(Value::as_str).map(str::to_owned);
    let version = text("version").filter(|_| !is("link"))?;
    Some(Locked {
        name: name.into(),
        version,
        from: text("resolved").filter(|from| from.starts_with("git") || from.starts_with("file:")),
        license: text("license"),
        is_dev: is("dev") || is("devOptional"),
        ..Locked::default()
    })
}

/// The parts `packages` and `snapshots` have a line such as `  '@a/b@1.2.3(c@4.5.6)':` for each one, and below it what it
/// needs. The project's folders are in `importers`, or with only one of them right at the top.
pub(super) fn pnpm(text: &str, _: &dyn Fn(&str) -> String) -> Vec<Locked> {
    let (mut nodes, mut own) = (BTreeMap::new(), Node { is_own: true, ..Node::default() });
    // The keys above a line, by how far they are to the right.
    let mut above: Vec<&str> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let depth = (line.len() - line.trim_start().len()) / 2;
        let (key, value) = line.trim().split_once(": ").unwrap_or((line.trim().trim_end_matches(':'), ""));
        above.truncate(depth);
        above.push(key.trim_matches('\''));
        let value = value.trim_matches('\'');
        match above[..] {
            ["packages" | "snapshots", key, ref rest @ ..] => {
                if let Some(key) = pnpm_name(key) {
                    pnpm_package(nodes.entry(key.clone()).or_default(), key, rest, value);
                }
            }
            ["importers", _, list, name, "version"] | [list, name, "version"] => match list {
                "dependencies" | "optionalDependencies" => own.needs.push(pnpm_wanted(name, value)),
                "devDependencies" => own.for_work.push(pnpm_wanted(name, value)),
                _ => {}
            },
            _ => {}
        }
    }
    join(nodes.into_values().chain([own]).collect())
}

/// Takes in a line about a package. `path` are the keys below its name.
fn pnpm_package(node: &mut Node, (name, version): (String, String), path: &[&str], value: &str) {
    match *path {
        [] => {
            node.keys = vec![name.clone()];
            (node.locked.name, node.locked.version) = (name, version);
        }
        ["dependencies" | "optionalDependencies", name] => node.needs.push(pnpm_wanted(name, value)),
        ["dev"] => node.locked.is_dev = value == "true",
        _ => {}
    }
}

fn pnpm_name(key: &str) -> Option<(String, String)> {
    name_and_version(key.trim_start_matches('/').split('(').next()?)
}

/// The version stands alone, or behind the real name when the package goes by another one.
fn pnpm_wanted(name: &str, version: &str) -> Wanted {
    let version = version.split('(').next().unwrap_or_default();
    let (name, version) = name_and_version(version).unwrap_or((name.into(), version.into()));
    (name, Some(version))
}

/// `name@1.2.3`, where a name can begin with an `@`, too.
fn name_and_version(text: &str) -> Option<(String, String)> {
    let (name, version) = text.rsplit_once('@').filter(|(name, _)| !name.is_empty())?;
    version.starts_with(|c: char| c.is_ascii_digit()).then(|| (name.into(), version.into()))
}

/// Blocks that begin with `"a@^1", a@~1.2:` and have a line `version "1.2.3"`, or `version: 1.2.3` in newer files. Those
/// also have the project's folders. In older ones, what they ask for is only in `package.json`.
pub(super) fn yarn(text: &str, beside: &dyn Fn(&str) -> String) -> Vec<Locked> {
    let mut nodes = yarn_blocks(text);
    for node in &mut nodes {
        let key = node.keys.first().map_or("", String::as_str);
        let end = key.char_indices().skip(1).find(|(_, c)| *c == '@').map_or(0, |(at, _)| at);
        node.locked.name = key[..end].into();
    }
    nodes.retain(|node| !node.locked.name.is_empty() && !node.locked.version.is_empty());
    if !nodes.iter().any(|node| node.is_own) {
        let package: Value = serde_json::from_str(&beside("package.json")).unwrap_or_default();
        let wanted = |lists: &[&str]| -> Vec<Wanted> {
            listed(&package, lists).iter().map(|(name, range)| (format!("{name}@{range}"), None)).collect()
        };
        nodes.push(Node {
            is_own: true,
            needs: wanted(&NEEDS),
            for_work: wanted(&FOR_WORK),
            ..Node::default()
        });
    }
    join(nodes)
}

/// The blocks as they are, still without names.
fn yarn_blocks(text: &str) -> Vec<Node> {
    let (mut nodes, mut list): (Vec<Node>, &str) = (Vec::new(), "");
    for line in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
        if !line.starts_with(' ') {
            let keys = line.trim_end_matches(':').replace('"', "").replace("@npm:", "@");
            nodes.push(Node { keys: keys.split(", ").map(str::to_owned).collect(), ..Node::default() });
            continue;
        }
        let (key, value) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        let (key, value) = (key.trim_matches([':', '"']), value.trim_matches('"'));
        let Some(node) = nodes.last_mut() else { continue };
        if line.starts_with("    ") {
            if matches!(list, "dependencies" | "optionalDependencies") {
                node.needs.push((format!("{key}@{}", value.trim_start_matches("npm:")), None));
            }
            continue;
        }
        list = key;
        if key == "version" {
            (node.locked.version, node.is_own) = (value.into(), value == "0.0.0-use.local");
        }
    }
    nodes
}

/// JSON with commas at the end of lists. Lines are such as `"a": ["a@1.2.3", "", { "dependencies": ... }, ...`.
pub(super) fn bun(text: &str, _: &dyn Fn(&str) -> String) -> Vec<Locked> {
    static LAST: LazyLock<Regex> = LazyLock::new(|| pattern(r",(\s*[\]}])"));
    let lock: Value = serde_json::from_str(&LAST.replace_all(text, "$1")).unwrap_or_default();
    let object = |key: &str| lock.get(key).and_then(Value::as_object).into_iter().flatten();
    let (mut all, mut places, mut about) = (Vec::new(), HashMap::new(), Vec::new());
    for (key, package) in object("packages") {
        let parts: &[Value] = package.as_array().map_or(&[], Vec::as_slice);
        let named = parts.first().and_then(Value::as_str).and_then(name_and_version);
        let Some((name, version)) = named else { continue };
        places.insert(key.clone(), all.len());
        about.push((key, parts.iter().find(|part| part.is_object())));
        all.push(Locked { name, version, ..Locked::default() });
    }
    let find = |path: &str, package: &Value, lists: &[&str]| -> Vec<usize> {
        listed(package, lists).iter().filter_map(|(name, _)| nearest(&places, path, name, "/")).collect()
    };
    for (one, (key, about)) in all.iter_mut().zip(about) {
        one.needs = about.map(|about| find(key, about, &NEEDS)).unwrap_or_default();
    }
    let (mut asked, mut for_work) = (Vec::new(), Vec::new());
    for (_, folder) in object("workspaces") {
        let name = folder.get("name").and_then(Value::as_str).unwrap_or_default();
        asked.extend(find(name, folder, &NEEDS));
        for_work.extend(find(name, folder, &FOR_WORK));
    }
    settle(&mut all, &asked, &for_work);
    all
}

/// The modules that are needed, and Go itself. The file doesn't tell which one needs which.
pub(super) fn go(text: &str, _: &dyn Fn(&str) -> String) -> Vec<Locked> {
    let (mut all, mut block) = (Vec::new(), "");
    for whole in text.lines() {
        let (line, comment) = whole.split_once("//").unwrap_or((whole, ""));
        let line = line.trim();
        if let Some(name) = line.strip_suffix('(') {
            block = name.trim();
        } else if line == ")" {
            block = "";
        } else if let Some(needed) = line.strip_prefix("require ").or((block == "require").then_some(line))
            && let Some((name, version)) = needed.trim().split_once(" v")
        {
            let is_asked = comment.trim() != "indirect";
            let (name, version) = (name.trim().to_owned(), version.trim().to_owned());
            all.push(Locked { name, version, is_asked, ..Locked::default() });
        }
    }
    let itself = |version| Locked { name: GO_ITSELF.into(), version, is_asked: true, ..Locked::default() };
    all.extend(go_itself(text).map(itself));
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

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("valid pattern")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each as `name version`, with a `*` when the project asks for it, `dev`, and what it needs.
    fn read(reader: Reader, text: &str, beside: &str) -> Vec<String> {
        let all = reader(text, &|_| beside.to_owned());
        let line = |one: &Locked| {
            let asked = if one.is_asked { "*" } else { "" };
            let dev = if one.is_dev { " dev" } else { "" };
            let needs: Vec<&str> = one.needs.iter().map(|at| all[*at].name.as_str()).collect();
            let needs = if needs.is_empty() { String::new() } else { format!(": {}", needs.join(" ")) };
            let from = one.from.as_ref().map(|from| format!(" from {from}")).unwrap_or_default();
            format!("{}{asked} {}{dev}{from}{needs}", one.name, one.version)
        };
        all.iter().map(line).collect()
    }

    #[test]
    fn cargo_tells_versions_apart_that_a_package_needs() {
        let text = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "own",
 "url 2.5.8",
]

[[package]]
name = "own"
version = "1.0.0"
source = "git+https://a.dev/own?rev=1#1"
dependencies = [
 "url 1.7.2",
]

[[package]]
name = "url"
version = "1.7.2"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "url"
version = "2.5.8"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ab"
"#;
        assert_eq!(
            read(cargo, text, ""),
            ["own* 1.0.0 from git+https://a.dev/own?rev=1#1: url", "url 1.7.2", "url* 2.5.8"]
        );
        assert_eq!(cargo(text, &|_| String::new())[0].needs, [1]);
    }

    #[test]
    fn python_has_three_kinds_of_files() {
        let uv = r#"version = 1

[[package]]
name = "app"
source = { virtual = "." }
dependencies = [
    { name = "httpx", extra = ["http2"] },
]

[package.dev-dependencies]
dev = [
    { name = "pytest" },
]

[package.metadata]
requires-dist = [{ name = "unknown", specifier = ">=1" }]

[[package]]
name = "h2"
version = "4.1"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "httpx"
version = "0.28.1"
source = { registry = "https://pypi.org/simple" }
dependencies = [
    { name = "Typing_Extensions" },
]
wheels = [
    { url = "https://files.pythonhosted.org/a.whl", hash = "sha256:ab" },
]

[package.optional-dependencies]
http2 = [
    { name = "h2" },
]

[[package]]
name = "pytest"
version = "8.0"
source = { git = "https://a.dev/pytest?rev=1#1" }

[[package]]
name = "typing-extensions"
version = "4.12"
source = { registry = "https://pypi.org/simple" }
"#;
        let expected = [
            "h2 4.1",
            "httpx* 0.28.1: h2",
            "pytest* 8.0 dev from https://a.dev/pytest?rev=1#1",
            "typing-extensions 4.12 dev",
        ];
        assert_eq!(read(python, uv, ""), expected, "uv always writes the names as PyPI has them");

        let poetry = "[[package]]\nname = \"Django\"\nversion = \"5.2\"\ngroups = [\"main\"]\nfiles = []\n\n[package.dependencies]\n\
                      asgiref = \">=3\"\nSqlparse = {version = \">=0.3\"}\n\n[package.extras]\nbcrypt = [\"bcrypt\"]\n\n\
                      [[package]]\nname = \"asgiref\"\nversion = \"3.8\"\ngroups = [\"main\", \"dev\"]\n\n[[package]]\nname = \
                      \"black\"\nversion = \"25.1\"\ngroups = [\"dev\"]\n\n[package.source]\ntype = \"git\"\nurl = \
                      \"https://a.dev/black\"\n\n[[package]]\nname = \"sqlparse\"\nversion = \"0.5\"\n\n[metadata]\nx = 1\n";
        let old = "[tool.poetry]\nname = \"asgiref\"\n[tool.poetry.dependencies]\npython = \"^3.12\"\ndjango = \"^5\"\n\
                   [tool.poetry.group.dev.dependencies]\nblack = \"*\"\n";
        let new = "[project]\nname = \"asgiref\"\ndependencies = [\n  \"django>=5\",\n]\nkeywords = [\"sqlparse\"]\n\
                   [dependency-groups]\ndev = [\"black\"]\n";
        let expected = [
            "django* 5.2: asgiref sqlparse",
            "asgiref 3.8",
            "black* 25.1 dev from https://a.dev/black",
            "sqlparse 0.5",
        ];
        assert_eq!(read(python, poetry, old), expected);
        assert_eq!(read(python, poetry, new), expected);

        let lines =
            "Django==5.2.8\nblack[d] == 25.1 ; python_version > '3'\nother>=1\n# old==1\n-r more.txt\n";
        assert_eq!(read(requirements, lines, ""), ["django* 5.2.8", "black* 25.1"]);
        let compiled = "asgiref==3.8.1 \\\n    --hash=sha256:ab\n    # via\n    #   django\n    #   other\ndjango==5.2\n    \
                        # via -r requirements.in\nsqlparse==0.5  # via django\n";
        let expected = ["asgiref 3.8.1", "django* 5.2: asgiref sqlparse", "sqlparse 0.5"];
        assert_eq!(read(requirements, compiled, ""), expected);
    }

    #[test]
    fn npm_looks_for_a_name_as_node_does() {
        let new = r#"{"packages": {
            "": {"dependencies": {"a": "^1", "lib": "*"}, "devDependencies": {"d": "npm:real@4"}},
            "lib": {"version": "3.0.0", "dependencies": {"@b/c": "^1"}},
            "node_modules/@b/c": {"version": "1.0.0", "license": "MIT"},
            "node_modules/a": {"version": "1.2.3", "dependencies": {"@b/c": "^2"}, "peerDependencies": {"none": "1"}},
            "node_modules/a/node_modules/@b/c": {"version": "2.0.0", "dependencies": {"e": "1"}},
            "node_modules/d": {"name": "real", "version": "4.0.0", "dev": true, "resolved": "git+ssh://a.dev/d"},
            "node_modules/e": {"version": "1.0.0"},
            "node_modules/lib": {"resolved": "lib", "link": true}}}"#;
        let expected = [
            "@b/c* 1.0.0",
            "a* 1.2.3: @b/c",
            "@b/c 2.0.0: e",
            "real* 4.0.0 dev from git+ssh://a.dev/d",
            "e 1.0.0",
        ];
        assert_eq!(read(npm, new, ""), expected);
        let all = npm(new, &|_| String::new());
        assert_eq!((&all[1].needs[..], all[0].license.as_deref()), (&[2][..], Some("MIT")));

        let old =
            r#"{"dependencies": {"a": {"version": "1.2.3", "dependencies": {"b": {"version": "2.0.0"}}}}}"#;
        assert_eq!(read(npm, old, r#"{"dependencies": {"a": "1", "b": "1"}}"#), ["a* 1.2.3", "b 2.0.0"]);
        assert!(read(npm, "not JSON", "").is_empty());
    }

    #[test]
    fn the_other_lockfiles_for_npm_are_all_different() {
        let pnpm_9 = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: ^1\n        \
                      version: 1.2.3(react@18.0.0)\n    devDependencies:\n      other:\n        specifier: npm:real@4\n        \
                      version: real@4.0.0\n\npackages:\n\n  '@b/c@2.0.0':\n    resolution: {integrity: x}\n\n  a@1.2.3:\n    \
                      engines: {}\n\n  real@4.0.0:\n    resolution: {integrity: x}\n\nsnapshots:\n\n  '@b/c@2.0.0': {}\n\n  \
                      a@1.2.3(react@18.0.0):\n    dependencies:\n      '@b/c': 2.0.0\n\n  real@4.0.0: {}\n";
        assert_eq!(read(pnpm, pnpm_9, ""), ["@b/c 2.0.0", "a* 1.2.3: @b/c", "real* 4.0.0 dev"]);
        let pnpm_6 = "lockfileVersion: '6.0'\n\ndependencies:\n  a:\n    specifier: ^1\n    version: 1.2.3\n\npackages:\n\n  \
                      /a@1.2.3:\n    dependencies:\n      b: 2.0.0\n    dev: false\n\n  /b@2.0.0:\n    dev: false\n";
        assert_eq!(read(pnpm, pnpm_6, ""), ["a* 1.2.3: b", "b 2.0.0"]);

        let yarn_1 = "# yarn lockfile v1\n\n\n\"@b/c@^2.0.0\", \"@b/c@^2.1.0\":\n  version \"2.1.0\"\n  resolved \"x\"\n\na@^1:\n  \
                      version \"1.2.3\"\n  dependencies:\n    \"@b/c\" \"^2.1.0\"\n    version \"^9\"\n\nd@4:\n  version \"4.0.0\"\n";
        let package = r#"{"dependencies": {"a": "^1"}, "devDependencies": {"d": "4"}}"#;
        assert_eq!(read(yarn, yarn_1, package), ["@b/c 2.1.0", "a* 1.2.3: @b/c", "d* 4.0.0 dev"]);
        let berry = "__metadata:\n  version: 8\n\n\"a@npm:^1, a@npm:^1.2\":\n  version: 1.2.3\n  resolution: \"a@npm:1.2.3\"\n  \
                     dependencies:\n    b: \"npm:^2\"\n  checksum: x\n\n\"app@workspace:.\":\n  version: 0.0.0-use.local\n  \
                     dependencies:\n    a: \"npm:^1.2\"\n\n\"b@npm:^2\":\n  version: 2.0.0\n";
        assert_eq!(read(yarn, berry, ""), ["a* 1.2.3: b", "b 2.0.0"]);

        let text = r#"{
  "lockfileVersion": 1,
  "workspaces": {
    "": {
      "name": "app",
      "dependencies": { "a": "^1", },
      "devDependencies": { "d": "4", },
    },
  },
  "packages": {
    "@b/c": ["@b/c@2.0.0", "", {}, "sha"],
    "a": ["a@1.2.3", "", { "dependencies": { "@b/c": "^1" } }, "sha"],
    "d": ["d@4.0.0", "", {}, "sha"],
    "lib": ["lib@workspace:lib"],
    "a/@b/c": ["@b/c@1.0.0", "", {}, "sha"],
  }
}
"#;
        let expected = ["@b/c 2.0.0 dev", "a* 1.2.3: @b/c", "d* 4.0.0 dev", "@b/c 1.0.0"];
        assert_eq!(read(bun, text, ""), expected);
        assert_eq!(bun(text, &|_| String::new())[1].needs, [3]);
    }

    #[test]
    fn go_names_what_it_needs() {
        let text = "module a.dev/app\n\ngo 1.21\n\nrequire a.dev/one v1.2.3\n\nrequire (\n\ta.dev/two/v2 v2.0.0 // indirect\n)\n\
                    replace (\n\ta.dev/one v1.2.3 => ../one\n)\nexclude a.dev/two/v2 v2.1.0\n";
        let mut all = read(go, text, "");
        all.retain(|name| !name.starts_with(GO_ITSELF));
        assert_eq!(all, ["a.dev/one* 1.2.3", "a.dev/two/v2 2.0.0"]);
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
