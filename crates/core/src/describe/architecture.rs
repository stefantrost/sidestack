//! What the modules of a project and the links between them come to, in a sentence.

use super::insights::percent;
use super::{count, list};
use crate::architecture::{Against, Architecture, Breach, FEW, Link, Module, Modules, Rule};
use crate::insights::{Insights, Pair};

/// Packages to name in a sentence.
const PACKAGES: usize = 3;

/// What the parts below are about, or a note why there are none.
pub fn about(read: &Insights) -> Result<String, String> {
    let Architecture { modules, rules, .. } = &read.architecture;
    if modules.all.len() < 2 && rules.is_empty() {
        return Err("Which module uses which shows here when there are at least two, in Rust, Go, Python, \
                    TypeScript, JavaScript, Svelte or Vue."
            .into());
    }
    let packages = match modules.packages.len() {
        0 | 1 => String::new(),
        n => format!(" in {n} packages"),
    };
    let known = |names: &[&str]| {
        let names = names.iter().filter(|name| read.languages.iter().any(|language| language.name == **name));
        Some(list(&names.copied().collect::<Vec<_>>())).filter(|names| !names.is_empty())
    };
    let kinds = [
        (known(&["Rust"]), "a name right below its crate, with all that is inside of it"),
        (known(&["Go"]), "a folder"),
        (known(&["Python", "TypeScript", "JavaScript", "Svelte", "Vue"]), "a file"),
    ];
    let kinds =
        kinds.into_iter().filter_map(|(names, kind)| Some(format!(" In {}, a module is {kind}.", names?)));
    let modules = count(modules.all.len(), "module");
    Ok(format!(
        "The next parts are about {modules}{packages}, and which of them use which.{}",
        kinds.collect::<String>()
    ))
}

pub fn loops(read: &Insights) -> String {
    let modules = &read.architecture.modules;
    let Some(largest) = modules.loops.first() else { return "No modules need each other.".into() };
    let share = percent(read.now.shape.looped, modules.all.len()).unwrap_or_default();
    let largest = members(modules, largest);
    match modules.loops.len() {
        1 => format!("{share} of the modules are in a loop, where each needs all others. It has {largest}."),
        n => format!(
            "{share} of the modules are in {n} loops, where each needs all others. The largest has {largest}."
        ),
    }
}

/// How large a loop is.
pub fn members(modules: &Modules, group: &[usize]) -> String {
    let package = modules.all[group[0]].package;
    format!(
        "{} of the {}{}",
        group.len(),
        count(modules.packages[package].modules, "module"),
        within(modules, package)
    )
}

/// What the links of [`Modules::closing`] are.
pub fn closing(links: usize) -> String {
    match links {
        1 => "Without this link, there would be no loop:".into(),
        n => format!("Without these {n} links, there would be no loop:"),
    }
}

pub fn link(modules: &Modules, link: &Link) -> String {
    format!("{} → {}", modules.all[link.from].name, modules.all[link.to].name)
}

pub fn rules(architecture: &Architecture) -> String {
    let Architecture { rules, breaches, .. } = architecture;
    let places = |at: usize| breaches.iter().filter(|breach| breach.against == Against::Rule(at)).count();
    let broken = (0..rules.len()).filter(|at| places(*at) > 0).count();
    let idle = rules.iter().filter(|rule| !rule.has_code).count();
    let passed = breaches.iter().filter(|breach| matches!(breach.against, Against::Boundary(_))).count();
    let of_rules = |n: usize, what: &str| match (n, rules.len()) {
        (0, _) => None,
        (_, 1) => Some(format!("The rule is {what}.")),
        (1, all) => Some(format!("1 of {all} rules is {what}.")),
        (n, all) => Some(format!("{n} of {all} rules are {what}.")),
    };
    let all = match (rules.len(), broken + idle) {
        (0, _) => Some("No rule says what must not use what.".into()),
        (1, 0) => Some("The rule holds.".into()),
        (n, 0) => Some(format!("All {n} rules hold.")),
        _ => None,
    };
    let broken = of_rules(broken, &format!("broken, in {}", count(breaches.len() - passed, "place")));
    let idle = of_rules(idle, "about code that isn't there");
    let passed = (passed > 0).then(|| {
        let reach = if passed == 1 { "reaches" } else { "reach" };
        format!("{} {reach} past a boundary.", count(passed, "place"))
    });
    [all, broken, idle, passed].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

pub fn rule(Rule { rule, .. }: &Rule) -> String {
    format!("{} must not use {}", rule.from, rule.to)
}

/// Why something is off limits.
pub fn against(architecture: &Architecture, breach: &Breach) -> String {
    match &breach.against {
        Against::Rule(at) => rule(&architecture.rules[*at]),
        Against::Boundary(boundary) => format!("past the boundary {boundary}"),
    }
}

pub fn links(read: &Insights) -> String {
    let modules = &read.architecture.modules;
    let Some(most) = read.architecture.most_linked().first().copied() else { return too_few() };
    let shape = &read.now.shape;
    let average = shape.links as f32 / shape.counted as f32;
    format!("{} {}. On average, a module uses {average:.1} others.", most.name, linked(modules, most))
}

/// How many others a module uses, and how many use it.
pub fn linked(modules: &Modules, module: &Module) -> String {
    let others = modules.packages[module.package].modules - 1;
    format!(
        "uses {} of the other {}{} and is used by {}",
        module.uses.len(),
        count(others, "module"),
        within(modules, module.package),
        module.used_by.len()
    )
}

pub fn reach(read: &Insights) -> String {
    let modules = &read.architecture.modules;
    let shape = &read.now.shape;
    let Some(average) = percent(shape.reached, shape.reachable) else { return too_few() };
    let mut counted: Vec<usize> =
        (0..modules.packages.len()).filter(|at| modules.packages[*at].modules >= FEW).collect();
    counted.sort_by(|one, other| modules.cost(*other).total_cmp(&modules.cost(*one)));
    if let [package] = counted[..] {
        let within = within(modules, package);
        return format!("On average, a change to one module can reach {average} of the modules{within}.");
    }
    let mut each: Vec<String> = counted
        .iter()
        .take(PACKAGES)
        .map(|at| format!("{:.0} %{}", 100.0 * modules.cost(*at), within(modules, *at)))
        .collect();
    if counted.len() > PACKAGES {
        each.push(format!("less in {} more", counted.len() - PACKAGES));
    }
    let each = list(&each);
    format!("On average, a change to one module can reach {average} of its package: {each}.")
}

/// How far a change to a module can go.
pub fn reached(modules: &Modules, module: &Module) -> String {
    let others = modules.packages[module.package].modules - 1;
    format!(
        "A change to it can reach {} of the other {}, {} of them directly.",
        module.reach - 1,
        count(others, "module"),
        module.used_by.len()
    )
}

fn too_few() -> String {
    format!("No package has at least {FEW} modules, so this says nothing yet.")
}

pub fn pairs(modules: &Modules, pairs: &[Pair]) -> String {
    let Some(most) = pairs.first() else { return "No two modules often change together.".into() };
    let apart = pairs.iter().filter(|pair| !pair.is_linked).count();
    let apart = match (pairs.len(), apart) {
        (_, 0) => String::new(),
        (1, _) => " Neither uses the other.".into(),
        (_, 1) => " In 1 pair, neither uses the other.".into(),
        (_, n) => format!(" In {n} pairs, neither uses the other."),
    };
    let together = count(most.together, "commit");
    format!("{} changed together in {together}, the most of any pair.{apart}", both(modules, most))
}

/// The names of both modules, with their packages when those aren't the same.
fn both(modules: &Modules, pair: &Pair) -> String {
    let both = pair.modules.map(|at| &modules.all[at]);
    let [one, other] = both;
    let name = |module: &Module| match (one.package == other.package, one.name == other.name) {
        (false, _) => format!("{}{}", module.name, within(modules, module.package)),
        (true, true) => module.path.clone(),
        (true, false) => module.name.clone(),
    };
    both.map(name).join(" and ")
}

/// The name of a package behind that of its modules. Empty when there is only one.
fn within(modules: &Modules, package: usize) -> String {
    match &*modules.packages[package].folder {
        _ if modules.packages.len() == 1 => String::new(),
        "" => " in the top package".into(),
        folder => format!(" in {folder}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::architecture::Shape;

    #[test]
    fn lists_are_easy_to_read() {
        let lists: [&[&str]; 4] = [&[], &["A"], &["A", "B"], &["A", "B", "C"]];
        assert_eq!(lists.map(list), ["", "A", "A and B", "A, B and C"]);
    }

    fn read(files: &[(&str, &str)], rules: &str) -> Insights {
        let files: Vec<_> =
            files.iter().map(|(path, text)| code_metrics::read(path, text).unwrap().unwrap()).collect();
        let docs = [crate::docs::Doc { path: "AGENTS.md".into(), text: rules.into() }];
        let manifests = ["app", "web"].map(|folder| code_metrics::Manifest {
            path: format!("{folder}/package.json"),
            text: String::new(),
        });
        let architecture = Architecture::new(&files, &manifests, &docs);
        let mut read = Insights { architecture, ..Insights::default() };
        read.now.shape = Shape::new(&read.architecture.modules);
        read
    }

    #[test]
    fn loops_and_links_name_the_package_only_when_there_are_several() {
        let one = [
            ("app/a.ts", "import './b';\nimport './c';\n"),
            ("app/b.ts", "import './a';\n"),
            ("app/c.ts", "f();\n"),
            ("app/d.ts", "import './a';\n"),
            ("app/e.ts", "f();\n"),
        ];
        let alone = read(&one, "");
        let expected =
            "40 % of the modules are in a loop, where each needs all others. It has 2 of the 5 modules.";
        assert_eq!(loops(&alone), expected);
        let expected =
            "a.ts uses 2 of the other 4 modules and is used by 2. On average, a module uses 0.8 others.";
        assert_eq!(links(&alone), expected);
        // Of 25: three for each of `a` and `b`, four for `c`, and one for each of the others.
        assert_eq!(reach(&alone), "On average, a change to one module can reach 48 % of the modules.");

        let two = read(&[&one[..], &[("web/x.ts", "f();\n")]].concat(), "");
        assert!(loops(&two).ends_with("It has 2 of the 5 modules in app."), "{}", loops(&two));
        assert!(links(&two).starts_with("a.ts uses 2 of the other 4 modules in app and"), "{}", links(&two));

        let pair = |modules| Pair { modules, together: 7, share: 0.5, is_linked: false };
        let said = |all: &[Pair]| pairs(&two.architecture.modules, all);
        let expected =
            "a.ts and b.ts changed together in 7 commits, the most of any pair. Neither uses the other.";
        assert_eq!(said(&[pair([0, 1])]), expected);
        let expected = "a.ts in app and x.ts in web changed together in 7 commits, the most of any pair. In 2 pairs, \
                        neither uses the other.";
        assert_eq!(said(&[pair([0, 5]), pair([0, 1])]), expected);
        assert_eq!(said(&[]), "No two modules often change together.");
        let same = read(&[("app/x/a.ts", "f();\n"), ("app/y/a.ts", "f();\n")], "");
        assert!(
            pairs(&same.architecture.modules, &[pair([0, 1])])
                .starts_with("app/x/a.ts and app/y/a.ts changed")
        );

        let few = read(&[("web/x.ts", "f();\n"), ("web/y.ts", "f();\n")], "");
        assert_eq!(loops(&few), "No modules need each other.");
        assert_eq!((links(&few), reach(&few)), (too_few(), too_few()));
        assert!(about(&few).is_ok() && about(&read(&[("web/x.ts", "f();\n")], "")).is_err());
    }

    #[test]
    fn rules_hold_or_not() {
        let files = [("app/a.ts", "import 'ui';\n"), ("app/b.ts", "import 'ui';\nimport './a';\n")];
        let said = |rules_: &str| rules(&read(&files, rules_).architecture);
        assert_eq!(said(""), "No rule says what must not use what.");
        assert_eq!(said("`app` must not use `db`"), "The rule holds.");
        assert_eq!(said("`app` must not use `db` or `web`"), "All 2 rules hold.");
        assert_eq!(said("`app` must not use `ui`"), "The rule is broken, in 2 places.");
        assert_eq!(said("`app` must not use `ui` or `db`"), "1 of 2 rules is broken, in 2 places.");
        assert_eq!(said("`gone` must not use `ui`"), "The rule is about code that isn't there.");
        let both = said("`app` must not use `ui`. `gone` must not use `ui`");
        assert_eq!(both, "1 of 2 rules is broken, in 2 places. 1 of 2 rules is about code that isn't there.");
    }
}
