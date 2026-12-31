//! Which modules of a project use which, and what of that is off limits. Why it is measured this way is in
//! `docs/decisions.md`, number 56.

use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::LazyLock;

use code_metrics::{File, Manifest};
use regex::Regex;

use crate::docs::Doc;
use crate::markdown::Fences;

pub use code_metrics::{Against, Breach, Link, Module, Modules, Package};

/// With fewer modules in a package, it says nothing how many of them use each other.
pub const FEW: usize = 5;

#[derive(Debug, Clone, Default)]
pub struct Architecture {
    pub modules: Modules,
    /// Those that are written down for the project.
    pub rules: Vec<Rule>,
    /// Where one of them is broken or a boundary is passed. [`Against::Rule`] is a place in `rules`.
    pub breaches: Vec<Breach>,
}

/// What must not use what, as the project's instructions for agents say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub rule: code_metrics::Rule,
    /// Where it is written down, from line 1.
    pub doc: String,
    pub line: usize,
    /// Whether there is code that it is about.
    pub has_code: bool,
}

/// The modules in numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shape {
    pub modules: usize,
    /// How many of them are in a loop.
    pub looped: usize,
    /// How many are in packages with at least [`FEW`]. The rest is only about those.
    pub counted: usize,
    /// How often one uses another one.
    pub links: usize,
    /// How many modules a change to each of them can reach, all added up, and how many there are to reach.
    pub reached: usize,
    pub reachable: usize,
}

impl Shape {
    pub(crate) fn new(modules: &Modules) -> Shape {
        let counted = || modules.all.iter().filter(|module| is_counted(modules, module));
        Shape {
            modules: modules.all.len(),
            looped: modules.loops.iter().map(Vec::len).sum(),
            counted: counted().count(),
            links: counted().map(|module| module.uses.len()).sum(),
            reached: counted().map(|module| module.reach).sum(),
            reachable: counted().map(|module| modules.packages[module.package].modules).sum(),
        }
    }
}

fn is_counted(modules: &Modules, module: &Module) -> bool {
    modules.packages[module.package].modules >= FEW
}

/// What the gate compares with: how it was at the last commit.
#[derive(Debug, Default)]
pub(crate) struct Before {
    /// How many modules were in a loop.
    looped: usize,
    /// Those, by their paths.
    in_loops: HashSet<String>,
    /// Boundaries passed: the file, and what it uses.
    passed: HashSet<(String, String)>,
    /// The same for rules that were broken.
    broken: HashSet<(String, String)>,
}

impl Before {
    /// `rules` are those that may stay broken where they are.
    pub(crate) fn new<F, M>(files: &[F], manifests: &[M], rules: &[Rule]) -> Before
    where
        F: Borrow<File>,
        M: Borrow<Manifest>,
    {
        Before::of(&Architecture::with(files, manifests, rules.to_vec()))
    }

    pub(crate) fn of(Architecture { modules, breaches, .. }: &Architecture) -> Before {
        let in_loops: HashSet<String> =
            modules.loops.iter().flatten().map(|at| modules.all[*at].path.clone()).collect();
        let (broken, passed): (Vec<&Breach>, Vec<&Breach>) =
            breaches.iter().partition(|breach| is_of_rule(breach));
        let places =
            |breaches: Vec<&Breach>| breaches.iter().map(|b| (b.file.clone(), b.what.clone())).collect();
        Before { looped: in_loops.len(), in_loops, passed: places(passed), broken: places(broken) }
    }

    /// Adds how it was in another commit. A merge has two before it.
    pub(crate) fn add(&mut self, other: Before) {
        self.looped = self.looped.max(other.looped);
        self.in_loops.extend(other.in_loops);
        self.passed.extend(other.passed);
        self.broken.extend(other.broken);
    }
}

fn is_of_rule(breach: &Breach) -> bool {
    matches!(breach.against, Against::Rule(_))
}

fn plain(rules: &[Rule]) -> Vec<code_metrics::Rule> {
    rules.iter().map(|rule| rule.rule.clone()).collect()
}

impl Architecture {
    pub(crate) fn new<F, M>(files: &[F], manifests: &[M], docs: &[Doc]) -> Architecture
    where
        F: Borrow<File>,
        M: Borrow<Manifest>,
    {
        Architecture::with(files, manifests, rules(docs))
    }

    /// The same with rules that are known already.
    pub(crate) fn with<F, M>(files: &[F], manifests: &[M], mut rules: Vec<Rule>) -> Architecture
    where
        F: Borrow<File>,
        M: Borrow<Manifest>,
    {
        let links = code_metrics::links(files, manifests);
        rules.iter_mut().for_each(|rule| rule.has_code = links.has(&rule.rule.from));
        let breaches = links.breaches(&plain(&rules));
        Architecture { modules: links.modules(), rules, breaches }
    }

    /// Modules of packages with at least [`FEW`], those with the most links in and out first.
    pub fn most_linked(&self) -> Vec<&Module> {
        self.counted(|module| Reverse(module.uses.len() + module.used_by.len()))
    }

    /// The same, those first whose changes can reach the largest share of their package.
    pub fn furthest(&self) -> Vec<&Module> {
        // The same number for all packages, without fractions.
        let share = |module: &Module| module.reach * 10_000 / self.package(module).modules;
        self.counted(|module| Reverse((share(module), module.used_by.len())))
    }

    fn counted<K: Ord>(&self, order: impl Fn(&Module) -> K) -> Vec<&Module> {
        let mut found: Vec<&Module> =
            self.modules.all.iter().filter(|module| is_counted(&self.modules, module)).collect();
        found.sort_by_key(|module| order(module));
        found
    }

    pub fn package(&self, module: &Module) -> &Package {
        &self.modules.packages[module.package]
    }

    /// Loops with modules that were in none at the last commit, if more modules are in one than then.
    pub(crate) fn new_loops(&self, before: &Before) -> Vec<Vec<usize>> {
        let loops = &self.modules.loops;
        if loops.iter().map(Vec::len).sum::<usize>() <= before.looped {
            return Vec::new();
        }
        let is_new = |at: &usize| !before.in_loops.contains(&self.modules.all[*at].path);
        loops.iter().filter(|group| group.iter().any(is_new)).cloned().collect()
    }

    /// Places where a rule is broken that weren't there at the last commit, if there are more than then. The same for
    /// boundaries passed.
    pub(crate) fn new_breaches(&self, before: &Before) -> Vec<Breach> {
        let broken = self.breaches.iter().filter(|breach| is_of_rule(breach)).count();
        let passed = self.breaches.len() - broken;
        let is_new = |breach: &&Breach| {
            let (count, known) =
                if is_of_rule(breach) { (broken, &before.broken) } else { (passed, &before.passed) };
            count > known.len() && !known.contains(&(breach.file.clone(), breach.what.clone()))
        };
        self.breaches.iter().filter(is_new).cloned().collect()
    }
}

/// Finds sentences such as "`core` must not use `ui` or `web`" in the instructions for agents.
fn rules(docs: &[Doc]) -> Vec<Rule> {
    let mut rules: Vec<Rule> = Vec::new();
    for doc in docs.iter().filter(|doc| !doc.is_readme()) {
        let mut fences = Fences::default();
        // An example isn't meant. The lines stay, to be counted.
        let text: String =
            doc.text.lines().flat_map(|line| [if fences.hide(line) { "" } else { line }, "\n"]).collect();
        for (start, rule) in sentences(&text) {
            if rules.iter().all(|known| known.rule != rule) {
                let line = text[..start].matches('\n').count() + 1;
                rules.push(Rule { rule, doc: doc.path.clone(), line, has_code: false });
            }
        }
    }
    rules
}

/// The rules in a text, and where the sentence of each begins.
fn sentences(text: &str) -> Vec<(usize, code_metrics::Rule)> {
    static RULE: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        // A sentence can go on in the next line, but not in the next paragraph.
        let space = r"(?:[ \t]+|[ \t]*\n[ \t]*)";
        let names = format!("`[^`\n]+`(?:,?{space}(?:(?:and|or){space})?`[^`\n]+`)*");
        let words = ["must", "not", "use"].join(space);
        let rule = format!("({names}){space}{words}{space}({names})");
        [rule, format!("^{space}{words}{space}`")].map(|pattern| Regex::new(&pattern).expect("valid pattern"))
    });
    let [rule, goes_on] = &*RULE;
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(sentence) = rule.captures_at(text, at) {
        let start = sentence.get_match().start();
        at = sentence.get_match().end();
        let names = |part: usize| sentence[part].split('`').skip(1).step_by(2).map(str::trim);
        let mut to: Vec<&str> = names(2).collect();
        // In "`a` must not use `b`, and `c` must not use `d`", the next rule begins with `c`.
        if to.len() > 1 && goes_on.is_match(&text[at..]) {
            to.pop();
            at = text[..at - 1].rfind('`').unwrap_or(at);
        }
        for from in names(1) {
            let rule = |to: &&str| (start, code_metrics::Rule { from: from.into(), to: (*to).into() });
            found.extend(to.iter().map(rule));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(files: &[(&str, &str)]) -> Architecture {
        Architecture::new::<_, Manifest>(&code(files), &[], &[])
    }

    fn code(files: &[(&str, &str)]) -> Vec<File> {
        files.iter().map(|(path, text)| code_metrics::read(path, text).unwrap().unwrap()).collect()
    }

    fn before(files: &[(&str, &str)]) -> Before {
        Before::new::<_, Manifest>(&code(files), &[], &[])
    }

    #[test]
    fn rules_are_sentences_in_the_instructions_for_agents() {
        let doc = |path: &str, text: &str| Doc { path: path.into(), text: text.into() };
        let text = "# App\n\nHere `a` and `b/c` must not use `d`, `e` or\n  `f-g`. But `x` must use `y`.\n\n\
                    ```\n`no` must not use `example`\n```\n- `one`\n\n`two` must not use\n`three`\n- `a` must not use `d`\n";
        let docs = [
            doc("README.md", "`no` must not use `readme`"),
            doc("AGENTS.md", text),
            doc("CLAUDE.md", "`a` must not use `d`, and `h` must not use `i`"),
        ];
        let found = rules(&docs);
        let found: Vec<_> =
            found.iter().map(|r| format!("{}:{} {} {}", r.doc, r.line, r.rule.from, r.rule.to)).collect();
        let expected = [
            "AGENTS.md:3 a d",
            "AGENTS.md:3 a e",
            "AGENTS.md:3 a f-g",
            "AGENTS.md:3 b/c d",
            "AGENTS.md:3 b/c e",
            "AGENTS.md:3 b/c f-g",
            "AGENTS.md:11 two three",
            "CLAUDE.md:1 h i",
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn small_packages_count_only_for_loops() {
        let two = read(&[("a.ts", "import './b';\n"), ("b.ts", "import './a';\n")]);
        let shape = Shape { modules: 2, looped: 2, ..Shape::default() };
        assert_eq!((Shape::new(&two.modules), two.most_linked().len()), (shape, 0));

        let more =
            [("c.ts", "import './b';\n"), ("d.ts", "f();\n"), ("e.ts", "import './c';\nimport './d';\n")];
        let five = read(&[&[("a.ts", "import './b';\n"), ("b.ts", "import './a';\n")], &more[..]].concat());
        // A change to `a` or `b` reaches both, `c` and `e`, one to `c` or `d` also `e`.
        let shape =
            Shape { modules: 5, looped: 2, counted: 5, links: 5, reached: 4 + 4 + 2 + 2 + 1, reachable: 25 };
        assert_eq!(Shape::new(&five.modules), shape);
        let names = |modules: Vec<&Module>| modules.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(five.most_linked()), ["b.ts", "a.ts", "c.ts", "e.ts", "d.ts"]);
        assert_eq!(names(five.furthest()), ["b.ts", "a.ts", "c.ts", "d.ts", "e.ts"]);
    }

    #[test]
    fn only_more_modules_in_loops_than_before_count() {
        let (to_a, to_b, to_c) = ("import './a';\n", "import './b';\n", "import './c';\n");
        let old = [("a.ts", to_b), ("b.ts", to_a), ("c.ts", "f();\n"), ("d.ts", "f();\n")];
        let loops = |files: &[(&str, &str)]| read(files).new_loops(&before(&old));
        assert!(loops(&old).is_empty());
        assert_eq!(loops(&[("a.ts", to_b), ("b.ts", to_c), ("c.ts", to_a)]), [[0, 1, 2]]);
        // Another loop takes the place of the old one, or the file has a new name.
        assert!(loops(&[("a.ts", "f();\n"), ("c.ts", "import './d';\n"), ("d.ts", to_c)]).is_empty());
        assert!(loops(&[("a.ts", "import './new';\n"), ("new.ts", to_a)]).is_empty());
        assert_eq!(read(&old).new_loops(&Before::default()), [[0, 1]], "without a commit, all are new");
    }

    #[test]
    fn only_more_boundaries_passed_than_before_count() {
        let private = [("db/a.py", "x = 1\n"), ("app/a.py", "from db.a import _x\n")];
        let more = [&private[..], &[("app/b.py", "from db.a import _x, _y\n")]].concat();
        let new = |files: &[(&str, &str)]| {
            let found = read(files).new_breaches(&before(&private));
            found.into_iter().map(|breach| breach.file).collect::<Vec<_>>()
        };
        assert_eq!((new(&private), new(&more)), (vec![], vec!["app/b.py".to_owned()]));
        assert!(new(&[private[0], ("app/moved.py", private[1].1)]).is_empty());
    }
}
