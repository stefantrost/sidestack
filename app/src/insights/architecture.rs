//! What the modules tell: loops, rules, links, and how far a change goes. See decision 56.

use rune::El;
use rune_kit::Kit;
use sidestack_core::architecture::{Against, Architecture, Breach, Link, Module, Modules, Rule};
use sidestack_core::describe::architecture as words;
use sidestack_core::describe::count;
use sidestack_core::describe::insights::{history, percent};
use sidestack_core::insights::{Insights, MOST, Pair};
use sidestack_core::trend::Measure;

use super::{Entry, Open, entries, or_top, part, share, split, with_trend};
use crate::state::InsightsPage;
use crate::view::small;

pub(super) fn parts(page: &InsightsPage, read: &Insights, k: &Kit) -> Vec<El> {
    let about = match words::about(read) {
        Ok(about) => small(&about, k).key("architecture"),
        Err(note) => return vec![small(&note, k).key("no-architecture")],
    };
    let parts = [
        about,
        loops(page, read, k),
        rules(page, &read.architecture, k),
        links(page, read, k),
        reach(page, read, k),
    ];
    let changed = history(read).ok().and_then(|history| history.pairs.as_ref());
    let pairs = changed.map(|changed| pairs(page, &read.architecture.modules, changed, k));
    parts.into_iter().chain(pairs).collect()
}

fn loops(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let modules = &read.architecture.modules;
    let closing: Vec<&Link> = modules.loops.iter().flat_map(|group| modules.closing(group)).collect();
    let groups = modules.loops.iter().take(MOST).map(|group| loop_entry(modules, group, k));
    let links = closing.iter().map(|link| link_entry(modules, link, k));
    let about = "No module in a loop can be understood, tested or replaced without all others there. “sidestack gate” \
                 fails when more modules are in one than at the last commit.";
    let mut content = vec![entries("loops", groups.collect(), page, k)];
    if !closing.is_empty() {
        content.push(small(&words::closing(closing.len()), k));
        content.push(entries("closing", links.collect(), page, k));
    }
    let content = super::trend(read, Measure::Looped, k).into_iter().chain(content);
    part("Dependency loops", &words::loops(read), about, content, k)
}

/// The modules in a loop, by their places in the list.
pub fn loop_entry(modules: &Modules, group: &[usize], k: &Kit) -> Entry {
    let names: Vec<&str> = group.iter().map(|at| &*modules.all[*at].name).collect();
    let size = modules.packages[modules.all[group[0]].package].modules;
    let words = words::members(modules, group);
    // The first place that one would change to end it.
    let weakest = modules.closing(group).first().map(|link| (link.file.clone(), link.line));
    let (file, line) = weakest.unwrap_or_default();
    Entry {
        name: words.clone(),
        place: String::new(),
        code: Some(names.join(", ")),
        about: format!("{words} need each other:\n{}", names.join(", ")),
        open: Open::Function(file, line),
        color: k.c.danger.icon,
        ..Entry::file("", share(group.len(), size), k)
    }
}

pub fn link_entry(modules: &Modules, link: &Link, k: &Kit) -> Entry {
    let name = words::link(modules, link);
    Entry {
        about: format!("{name}\n{}, line {}", link.file, link.line),
        name,
        place: format!("{}:{}", link.file, link.line),
        open: Open::Function(link.file.clone(), link.line),
        ..Entry::file(&link.file, 0.0, k)
    }
}

fn rules(page: &InsightsPage, architecture: &Architecture, k: &Kit) -> El {
    let broken = architecture.breaches.iter().map(|breach| breach_entry(architecture, breach, k));
    let is_broken =
        |at: usize| architecture.breaches.iter().any(|breach| breach.against == Against::Rule(at));
    let written = architecture.rules.iter().enumerate().map(|(at, rule)| {
        let value = match rule.has_code {
            false => "no such code",
            true if is_broken(at) => "broken",
            true => "holds",
        };
        rule_entry(rule, value, k)
    });
    let about = "A sentence in AGENTS.md such as “`core` must not use `ui`” is a rule. The names are files, folders or \
                 packages. A boundary is a folder's index in TypeScript and JavaScript, or a name that begins with an \
                 underscore in Python. Rust and Go have the compiler for that. “sidestack gate” fails when a rule is \
                 broken, or more boundaries are passed than at the last commit.";
    let list = entries("rules", broken.chain(written).take(MOST).collect(), page, k);
    part("Rule violations", &words::rules(architecture), about, [list], k)
}

/// A place in the code that breaks a rule or passes a boundary.
pub fn breach_entry(architecture: &Architecture, breach: &Breach, k: &Kit) -> Entry {
    let against = words::against(architecture, breach);
    Entry {
        name: format!("{}:{}", split(&breach.file).1, breach.line),
        code: Some(format!("{}, {against}", breach.what)),
        about: format!("{}, line {}\nUses {}\n{against}", breach.file, breach.line, breach.what),
        open: Open::Function(breach.file.clone(), breach.line),
        ..Entry::file(&breach.file, 0.0, k)
    }
}

/// A rule where it is written down. `value` tells whether it holds.
fn rule_entry(rule: &Rule, value: &str, k: &Kit) -> Entry {
    Entry {
        name: words::rule(rule),
        place: format!("{}:{}", rule.doc, rule.line),
        value: value.into(),
        about: format!("{}\n{}, line {}", words::rule(rule), rule.doc, rule.line),
        open: Open::Function(rule.doc.clone(), rule.line),
        ..Entry::file(&rule.doc, 0.0, k)
    }
}

fn links(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let modules = &read.architecture.modules;
    let sum = |module: &Module| module.uses.len() + module.used_by.len();
    let all = read.architecture.most_linked();
    let most = all.first().map_or(0, |module| sum(module));
    let list = all.iter().take(MOST).map(|module| {
        let named = |title: &str, others: &[usize]| {
            let names: Vec<&str> = others.iter().map(|at| &*modules.all[*at].name).collect();
            if names.is_empty() { String::new() } else { format!("\n{title}: {}", names.join(", ")) }
        };
        let about = format!(
            "{} {}.{}{}",
            module.name,
            words::linked(modules, module),
            named("Uses", &module.uses),
            named("Used by", &module.used_by)
        );
        let value = format!("{} out, {} in", module.uses.len(), module.used_by.len());
        Entry { value, about, ..module_entry(module, share(sum(module), most), k) }
    });
    let about = "How many others a module uses, and how many use it. Much of both is a crossing: what changes on one \
                 side can reach the other through it. Much in alone is fine for small helpers.";
    let list = entries("links", list.collect(), page, k);
    let about = if all.is_empty() { "" } else { about };
    part("Links in and out", &words::links(read), about, with_trend(read, Measure::Linked, [list], k), k)
}

fn reach(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let modules = &read.architecture.modules;
    let all = read.architecture.furthest();
    let list = all.iter().take(MOST).map(|module| {
        let size = read.architecture.package(module).modules;
        let about = format!("{}\n{}", module.path, words::reached(modules, module));
        let value = percent(module.reach, size).unwrap_or_default();
        Entry { value, about, ..module_entry(module, share(module.reach, size), k) }
    });
    let about = "Over any number of steps, and with the module itself (propagation cost). Loops push it up, because a \
                 change to one of their modules can reach all of them.";
    let about = if all.is_empty() { "" } else { about };
    let list = entries("reach", list.collect(), page, k);
    part("Propagation cost", &words::reach(read), about, with_trend(read, Measure::Reach, [list], k), k)
}

fn pairs(page: &InsightsPage, modules: &Modules, pairs: &[Pair], k: &Kit) -> El {
    let most = pairs.first().map_or(0, |pair| pair.together);
    let list = pairs.iter().take(MOST).map(|pair| {
        let [one, other] = pair.modules.map(|at| &modules.all[at]);
        let folders = [one, other].map(|module| or_top(split(&module.path).0));
        let place = if folders[0] == folders[1] { folders[0].into() } else { folders.join(" + ") };
        let together = count(pair.together, "commit");
        let linked = if pair.is_linked { "One uses the other." } else { "Neither uses the other." };
        Entry {
            name: [&*one.name, &*other.name].join(" + "),
            place,
            value: together.clone(),
            color: if pair.is_linked { k.c.icon_muted } else { k.c.warning.icon },
            about: format!(
                "{}\n{}\nChanged together in {together}, {:.0} % of their changes. {linked}",
                one.path,
                other.path,
                pair.share * 100.0
            ),
            open: Open::Both([one.file.clone(), other.file.clone()]),
            ..Entry::file(&one.path, share(pair.together, most), k)
        }
    });
    let about = "What really changes together, whatever the code says. In yellow pairs, neither module uses the other, so \
                 nothing reminds of it. A click opens both.";
    let about = if pairs.is_empty() { "" } else { about };
    let list = entries("pairs", list.collect(), page, k);
    part("Modules that change together", &words::pairs(modules, pairs), about, [list], k)
}

pub fn module_entry(module: &Module, share: f32, k: &Kit) -> Entry {
    let open = Open::File(module.file.clone());
    Entry { name: module.name.clone(), open, ..Entry::file(&module.path, share, k) }
}
