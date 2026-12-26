//! Go's cobra: every command is a value with its name and the function to run.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use indexmap::IndexMap;

use super::commands::command;
use super::finder::Finder;
use super::marks::{Hand, Marks};
use super::{Stretch, Way};
use crate::text::{folder, regex};

/// How deep commands can be nested.
const MAX_LEVELS: usize = 6;

struct Known<'a> {
    name: &'a str,
    about: String,
    start: Option<Stretch>,
}

/// Text up to the brace that closes the one right before it.
fn inside(text: &str) -> &str {
    let mut depth = 1;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &text[..i];
        }
    }
    text
}

/// The function that a command runs, handed over in these lines.
fn run_in(marks: &Marks, lines: RangeInclusive<usize>) -> Option<&Hand> {
    marks.hands.iter().find(|h| {
        matches!(h.to.as_str(), "cobra.Command" | "&cobra.Command")
            && matches!(h.key.as_deref(), Some("Run" | "RunE"))
            && lines.contains(&h.line)
    })
}

/// Variables of commands, each with the one it is added to.
fn nested(text: &str) -> Vec<(&str, &str)> {
    let added = regex!(r"(\w+)\.AddCommand\(([^)]*)\)").captures_iter(text);
    let added = added.filter_map(|found| Some((found.get(1)?.as_str(), found.get(2)?.as_str())));
    added
        .flat_map(|(parent, children)| children.split(',').map(move |child| (child.trim(), parent)))
        .collect()
}

impl Finder<'_> {
    pub(super) fn cobra(&self) -> Vec<Way> {
        // Both by folder and variable.
        let mut known: IndexMap<(&str, &str), Known<'_>> = IndexMap::new();
        let mut parents: HashMap<(&str, &str), (&str, &str)> = HashMap::new();
        for (file, (marks, _)) in self.live_files() {
            let f = &self.code.files[file];
            let scope = folder(&f.path);
            let commands = self.cobra_commands(file, marks).into_iter();
            known.extend(commands.map(|(variable, command)| ((scope, variable), command)));
            let nested = nested(&f.text).into_iter();
            parents.extend(nested.map(|(child, parent)| ((scope, child), (scope, parent))));
        }
        let ways = known.iter().filter_map(|(key, k)| {
            let above = std::iter::successors(Some(key), |key| parents.get(key))
                .map_while(|key| known.get(key))
                .take(MAX_LEVELS);
            let mut names: Vec<&str> = above.map(|k| k.name).collect();
            names.reverse();
            Some(command(names.join(" "), k.about.clone(), names[0], vec![k.start?], Vec::new()))
        });
        ways.collect()
    }

    /// The commands written in a file, by their variables.
    fn cobra_commands(&self, file: usize, marks: &Marks) -> Vec<(&str, Known<'_>)> {
        let text: &str = &self.code.files[file].text;
        let written = regex!(r"(\w+)\s*:?=\s*&cobra\.Command\{").captures_iter(text);
        let commands = written.filter_map(|found| {
            let (whole, variable) = (found.get(0)?, found.get(1)?);
            let body = inside(&text[whole.end()..]);
            let name = regex!(r#"\bUse:\s*["`]([^\s"`]+)"#).captures(body)?.get(1)?.as_str();
            let about = regex!(r#"\bShort:\s*"([^"]+)""#)
                .captures(body)
                .map_or_else(String::new, |m| m[1].to_owned());
            let line = text[..whole.start()].matches('\n').count();
            let end = line + whole.as_str().matches('\n').count() + body.matches('\n').count() + 1;
            let start = run_in(marks, line..=end).and_then(|h| self.given(file, h));
            Some((variable.as_str(), Known { name, about, start }))
        });
        commands.collect()
    }
}
