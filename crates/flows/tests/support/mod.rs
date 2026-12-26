//! Reads code from texts, and says what was found in a few words.

// Each test file uses its own part of this.
#![allow(dead_code)]

use code_flows::{Code, Flow, Flows, LinkKind, Source, Way};

pub fn read(files: &[(&str, &str)]) -> Code {
    let source = |(path, text): &(&str, &str)| Source { path: (*path).to_owned(), text: (*text).to_owned() };
    Code::read(files.iter().map(source).collect())
}

/// Links as `from > to`, sorted, with the kind behind them if it is not direct.
pub fn links(code: &Code) -> Vec<String> {
    let label = |i: usize| code.symbols[i].label();
    let kind = |kind| match kind {
        LinkKind::Direct => "",
        LinkKind::Value => " (value)",
        LinkKind::Dispatch => " (dispatch)",
        LinkKind::Guess => " (guess)",
    };
    let links = code.links.iter().map(|l| format!("{} > {}{}", label(l.from), label(l.to), kind(l.kind)));
    let mut out: Vec<String> = links.collect();
    out.sort();
    out.dedup();
    out
}

pub fn has(code: &Code, link: &str) -> bool {
    links(code).iter().any(|l| l == link)
}

pub fn way<'a>(flows: &'a Flows, name: &str) -> &'a Way {
    let names: Vec<&str> = flows.ways.iter().map(|w| w.name.as_str()).collect();
    flows.ways.iter().find(|w| w.name == name).unwrap_or_else(|| panic!("no {name} in {names:?}"))
}

/// Numbers for the folder that each symbol is in.
pub fn folders(code: &Code) -> Vec<usize> {
    let folder = |path: &str| path.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_owned());
    let all: Vec<String> = code.files.iter().map(|file| folder(&file.path)).collect();
    let number = |file: usize| all.iter().position(|folder| *folder == all[file]).unwrap();
    code.symbols.iter().map(|symbol| number(symbol.file)).collect()
}

pub fn follow(code: &Code, flows: &Flows, name: &str) -> Flow {
    flows.follow(code, way(flows, name), &folders(code), false)
}

/// The functions a flow goes to, step by step.
pub fn steps(code: &Code, flow: &Flow) -> Vec<String> {
    flow.steps.iter().map(|s| code.symbols[s.function].label()).collect()
}
