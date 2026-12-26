//! What the modules tell, and what the gate wants of them.

use sidestack_core::architecture::{Architecture, Breach, Link, Module, Modules};
use sidestack_core::describe::architecture as words;
use sidestack_core::describe::insights::percent;
use sidestack_core::gate::Gate;
use sidestack_core::insights::{Insights, MOST, Pair};
use sidestack_core::trend::Measure;

use super::{Part, share_of_changes, with_trend};

/// Without modules, a note why there is nothing to tell.
pub fn parts(read: &Insights) -> Result<Vec<Part>, String> {
    words::about(read)?;
    let architecture = &read.architecture;
    let modules = &architecture.modules;
    let looped = with_trend(read, Measure::Looped, words::loops(read));
    let linked = with_trend(read, Measure::Linked, words::links(read));
    let reached = with_trend(read, Measure::Reach, words::reach(read));
    let mut parts = vec![
        Part { name: "loops", conclusion: looped, lines: loops(modules, &modules.loops) },
        Part { name: "rules", conclusion: words::rules(architecture), lines: rules(architecture) },
        Part { name: "links", conclusion: linked, lines: links(architecture) },
        Part { name: "reach", conclusion: reached, lines: reach(architecture) },
    ];
    let history = sidestack_core::describe::insights::history(read).ok();
    if let Some(together) = history.and_then(|history| history.pairs.as_ref()) {
        let conclusion = words::pairs(modules, together);
        parts.push(Part { name: "pairs", conclusion, lines: pairs(modules, together) });
    }
    Ok(parts)
}

/// The modules with the most links.
fn links(architecture: &Architecture) -> Vec<String> {
    let linked = architecture.most_linked().into_iter().take(MOST).map(|module| {
        let (uses, used_by) = (module.uses.len(), module.used_by.len());
        let others = architecture.package(module).modules - 1;
        format!("{}, uses {uses} and is used by {used_by} of {others} others", module.path)
    });
    linked.collect()
}

/// The modules whose changes can reach the most others.
fn reach(architecture: &Architecture) -> Vec<String> {
    let furthest = architecture.furthest().into_iter().take(MOST).map(|module| {
        let size = architecture.package(module).modules;
        let share = percent(module.reach, size).unwrap_or_default();
        let (reach, others, directly) = (module.reach - 1, size - 1, module.used_by.len());
        format!("{}, {share}: {reach} of {others} others, {directly} of them directly", module.path)
    });
    furthest.collect()
}

/// The modules that change in the same commits.
fn pairs(modules: &Modules, pairs: &[Pair]) -> Vec<String> {
    let lines = pairs.iter().map(|pair| {
        let [one, other] = pair.modules.map(|at| &*modules.all[at].path);
        let apart = if pair.is_linked { "" } else { ", neither uses the other" };
        format!("{one} + {other}, {}{apart}", share_of_changes(pair.together, pair.share))
    });
    lines.collect()
}

/// Each loop, and behind them the links that close them.
fn loops(modules: &Modules, loops: &[Vec<usize>]) -> Vec<String> {
    let members = loops.iter().map(|group| {
        let names: Vec<&str> = group.iter().map(|at| &*modules.all[*at].name).collect();
        format!("{}: {}", words::members(modules, group), names.join(", "))
    });
    let closing = loops.iter().flat_map(|group| modules.closing(group)).map(|link| closing(modules, link));
    members.chain(closing).collect()
}

fn closing(modules: &Modules, link: &Link) -> String {
    format!("{}:{} {} closes a loop", link.file, link.line, words::link(modules, link))
}

/// Places first, then what is wrong with the rules themselves, and those that hold.
fn rules(architecture: &Architecture) -> Vec<String> {
    let broken = architecture.breaches.iter().map(|breach| breached(architecture, breach));
    let written = architecture.rules.iter().map(|rule| {
        let idle = if rule.has_code { "" } else { ", but there is no such code" };
        format!("{}:{} {}{idle}", rule.doc, rule.line, words::rule(rule))
    });
    broken.chain(written).collect()
}

fn breached(architecture: &Architecture, breach: &Breach) -> String {
    format!("{}:{} {}, {}", breach.file, breach.line, breach.what, words::against(architecture, breach))
}

/// What the gate finds wrong with the architecture, each with its places.
pub fn failed(Gate { architecture, loops: grown, breaches, .. }: &Gate) -> Vec<(String, Vec<String>)> {
    let mut failed = Vec::new();
    if !grown.is_empty() {
        let conclusion = "More modules need each other than at the last commit:".into();
        failed.push((conclusion, loops(&architecture.modules, grown)));
    }
    if !breaches.is_empty() {
        let conclusion = "Some places use what is off limits:".into();
        failed.push((conclusion, breaches.iter().map(|breach| breached(architecture, breach)).collect()));
    }
    failed
}

/// The module of a file: what it uses, and what a change to it can reach.
pub fn of_file(modules: &Modules, module: &Module, at: usize) -> Part {
    let mut conclusion =
        format!("{} {}. {}", module.name, words::linked(modules, module), words::reached(modules, module));
    if let Some(group) = modules.loops.iter().find(|group| group.contains(&at)) {
        conclusion += &format!(" It is in a loop of {}.", words::members(modules, group));
    }
    let named = |title: &str, others: &[usize]| {
        let names: Vec<&str> = others.iter().map(|at| &*modules.all[*at].name).collect();
        (!names.is_empty()).then(|| format!("{title} {}", names.join(", ")))
    };
    let lines = [named("uses", &module.uses), named("used by", &module.used_by)];
    Part { name: "module", conclusion, lines: lines.into_iter().flatten().collect() }
}
