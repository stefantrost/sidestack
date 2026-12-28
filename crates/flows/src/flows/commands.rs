//! Finds the commands of programs: the words a switch compares with, from `main` down.

use std::collections::HashSet;

use indexmap::IndexSet;

use super::finder::Finder;
use super::marks::{Branch, Hand, Handed};
use super::programs::program_in;
use super::{Stretch, Way, WayKind, within};
use crate::symbols::LinkKind;
use crate::text::{file_name, folder, pattern, regex};

/// How many calls may lie between a command and its subcommands.
const HOPS: usize = 3;

/// Whether a word can be the name of a command.
fn is_command(word: &str) -> bool {
    word != "help" && regex!(r"(?i)^[a-z][\w.:-]*( [a-z][\w-]*)*$").is_match(word)
}

/// The way to a command, as far as it is known.
#[derive(Clone)]
struct Path<'a> {
    main: usize,
    /// The program, and the words so far.
    words: Vec<&'a str>,
    skip: Vec<Stretch>,
    seen: HashSet<usize>,
    /// Words that have ways of their own. With any, this one is about others that may come further down.
    known: IndexSet<&'a str>,
    /// The functions that know those.
    passed: Vec<usize>,
}

impl Path<'_> {
    /// Nothing without a word: then it is only a program.
    fn end(self) -> Option<Way> {
        let chain = vec![Stretch::whole(self.main)];
        let is_command = self.words.len() > 1 && self.known.is_empty();
        is_command.then(|| command(self.words.join(" "), String::new(), self.words[0], chain, self.skip))
    }
}

impl<'a> Finder<'a> {
    /// Lines of a function that depend on a command word.
    fn branches(&self, function: usize) -> impl Iterator<Item = &Branch> {
        let branches = &self.branches[self.code.symbols[function].file];
        branches.iter().filter(move |b| self.has_lines(function, b.lines))
    }

    fn words(&self, function: usize) -> IndexSet<&str> {
        let words = self.branches(function).filter(|b| !b.not).flat_map(|b| &b.words);
        words.map(String::as_str).filter(|w| is_command(w)).collect()
    }

    /// Lines that do not run for a word.
    fn skipped(&self, function: usize, word: &str) -> impl Iterator<Item = Stretch> {
        self.branches(function)
            .filter(move |b| b.words.iter().any(|w| w == word) == b.not)
            .map(move |b| Stretch { function, lines: Some(b.lines) })
    }

    /// The first function with subcommands that a function leads to.
    fn next(&self, start: usize, path: &mut Path<'_>) -> Option<usize> {
        let mut level = vec![start];
        for _ in 0..HOPS {
            let calls = level.iter().flat_map(|f| &self.from[*f]);
            let calls = calls.filter(|c| c.kind != LinkKind::Value && !Self::is_skipped(&path.skip, c));
            level = calls.map(|c| c.to).filter(|f| !path.seen.contains(f)).collect();
            for function in &level {
                path.seen.insert(*function);
                if !self.words(*function).is_empty() {
                    return Some(*function);
                }
            }
        }
        None
    }

    /// The first function from `function` on that compares with words the path doesn't know yet, and these words.
    fn next_with_new_words<'b>(
        &'b self,
        mut function: Option<usize>,
        path: &mut Path<'b>,
    ) -> Option<(usize, IndexSet<&'b str>)> {
        loop {
            let current = function?;
            let mut words = self.words(current);
            words.retain(|word| !path.known.contains(word));
            if !words.is_empty() {
                return Some((current, words));
            }
            function = self.next(current, path);
        }
    }

    /// Adds all commands that go through `function`.
    fn add_commands<'b>(&'b self, function: Option<usize>, mut path: Path<'b>, out: &mut Vec<Way>) {
        let Some((current, mut words)) = self.next_with_new_words(function, &mut path) else {
            return out.extend(path.end());
        };
        // The same word can be looked at again further down.
        if let Some(same) = path.words.last().copied().filter(|last| words.contains(last)) {
            path.skip.extend(self.skipped(current, same));
            let next = self.next(current, &mut path);
            return self.add_commands(next, path, out);
        }
        for word in &words {
            let mut path = path.clone();
            path.known.clear();
            let deciding = std::mem::take(&mut path.passed).into_iter().chain([current]);
            path.skip.extend(deciding.flat_map(|function| self.skipped(function, word)));
            path.words.push(word);
            let next = self.next(current, &mut path);
            self.add_commands(next, path, out);
        }
        path.skip.extend(self.skipped(current, ""));
        path.known.append(&mut words);
        path.passed.push(current);
        let next = self.next(current, &mut path);
        self.add_commands(next, path, out);
    }

    /// What a program is called: by its manifest, or else by its folder.
    fn program_name(&self, file: usize, project: &str) -> String {
        let f = &self.code.files[file];
        let own = folder(&f.path);
        let named = match f.lang {
            "python" => return file_name(&f.path).to_owned(),
            "rust" => self.crate_name(&f.path),
            _ => self.go_module(own),
        };
        named.unwrap_or_else(|| if own.is_empty() { project.to_owned() } else { file_name(own).to_owned() })
    }

    fn crate_name(&self, path: &str) -> Option<String> {
        let manifests = self.code.manifests.iter().filter(|m| file_name(&m.path) == "Cargo.toml");
        manifests.into_iter().find_map(|m| {
            let inside = path.strip_prefix(folder(&m.path))?.trim_start_matches('/');
            // Cargo names these programs after their files.
            let named = ["src/bin/", "examples/", "benches/"].iter().find_map(|at| inside.strip_prefix(at));
            if let Some(name) = named {
                return Some(name.trim_end_matches("/main.rs").trim_end_matches(".rs").to_owned());
            }
            inside.strip_prefix("src/")?;
            let name = regex!(r#"(?ms)^\[package\][^\[]*?^name\s*=\s*"([^"]+)""#).captures(&m.text)?;
            Some(name[1].to_owned())
        })
    }

    /// The last name of the module that begins in this folder.
    fn go_module(&self, own: &str) -> Option<String> {
        let is_here = |path: &str| file_name(path) == "go.mod" && folder(path) == own;
        let manifest = self.code.manifests.iter().find(|m| is_here(&m.path))?;
        let name = regex!(r"(?m)^module\s+(\S+)").captures(&manifest.text)?;
        Some(file_name(&name[1]).to_owned())
    }

    /// What a usage text or parser says about a command. Empty when neither does.
    fn usage(&self, file: usize, name: &str) -> String {
        let text = &self.code.files[file].text;
        said_by_parser(text, name).or_else(|| said_in_usage(text, name)).unwrap_or_default()
    }

    /// Commands and programs. Adds the functions that commands start with to `handlers`.
    pub(super) fn commands(&self, project: &str, handlers: &mut HashSet<usize>) -> Vec<Way> {
        let mut out = Vec::new();
        for (file, _) in self.live_files() {
            let Some(main) = program_in(self.code, &self.in_file[file], file) else { continue };
            let program = self.program_name(file, project);
            let mut own = Vec::new();
            let words = vec![program.as_str()];
            let seen = HashSet::from([main]);
            let (known, passed) = (IndexSet::new(), Vec::new());
            let path = Path { main, words, skip: Vec::new(), seen, known, passed };
            self.add_commands(Some(main), path, &mut own);
            own.extend(self.python_commands(file, main, &program));
            handlers.extend(own.iter().flat_map(|way| &way.own));
            if own.is_empty() {
                own.push(self.program(file, main, program));
            }
            out.extend(own);
        }
        out
    }

    /// One without commands.
    fn program(&self, file: usize, main: usize, name: String) -> Way {
        let about = Some(self.about(main)).filter(|about| !about.is_empty());
        let about = about.unwrap_or_else(|| self.code.about(self.in_file[file][0]));
        let path = &self.code.files[file].path;
        let chain = vec![Stretch::whole(main)];
        Way { kind: WayKind::Program, ..command(name, about, path, chain, Vec::new()) }
    }

    /// `commands = {"run": cmd_run}`, or `@cli.command()` above a function
    fn python_commands(&self, file: usize, main: usize, program: &str) -> Vec<Way> {
        let hands = self.found[file].iter().flat_map(|(marks, _)| &marks.hands);
        let way = |hand: &Hand| {
            let start = self.given(file, hand)?;
            let word = match (hand.words.first(), &hand.what) {
                (Some(word), _) => word.text.clone(),
                (None, Handed::Function(name)) => name.replace('_', "-"),
                (None, Handed::Lines(_)) => return None,
            };
            let chain = vec![Stretch::whole(main), start];
            let about = self.usage(file, &word);
            let way = command(format!("{program} {word}"), about, program, chain, Vec::new());
            Some(Way { own: vec![start.function], ..way })
        };
        hands.filter(|hand| self.is_python_command(file, hand)).filter_map(way).collect()
    }

    fn is_python_command(&self, file: usize, hand: &Hand) -> bool {
        if regex!(r"^@\w+\.command$").is_match(&hand.to) {
            return true;
        }
        let holds_commands = regex!(r"(?i)command|cmd|action").is_match(&hand.to);
        self.code.files[file].lang == "python"
            && holds_commands
            && hand.key.is_none()
            && matches!(hand.words.as_slice(), [word] if is_command(&word.text) || word.text == "help")
    }

    /// Fills in what only a command calls, and what it does.
    pub(super) fn describe(&self, ways: &mut [Way]) {
        for way in ways.iter_mut().filter(|way| !way.skip.is_empty()) {
            let deciding: IndexSet<usize> = way.skip.iter().map(|s| s.function).collect();
            let own: IndexSet<usize> =
                deciding.into_iter().flat_map(|function| self.own_calls(way, function)).collect();
            way.own = own.into_iter().collect();
        }
        for way in ways.iter_mut().filter(|w| w.about.is_empty() && w.kind == WayKind::Command) {
            way.about = self.about_command(way);
        }
    }

    /// The calls of a function in the narrowest branches for the last word of a command.
    fn own_calls(&self, way: &Way, function: usize) -> Vec<usize> {
        let is_last =
            |word: &String| way.name.strip_suffix(word.as_str()).is_some_and(|before| before.ends_with(' '));
        let mine: Vec<&Branch> =
            self.branches(function).filter(|b| !b.not && b.words.iter().any(is_last)).collect();
        let narrow = mine.iter().map(|b| b.words.len()).min();
        let is_in = |line| mine.iter().any(|b| Some(b.words.len()) == narrow && within(line, b.lines));
        let calls = self.from[function].iter().filter(|c| is_in(c.line) && !Self::is_skipped(&way.skip, c));
        calls.map(|c| c.to).collect()
    }

    /// A command is described by the usage text, or by the function that is called like it.
    fn about_command(&self, way: &Way) -> String {
        let plain = |text: &str| {
            text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
        };
        let deciding: IndexSet<usize> = way.skip.iter().rev().map(|s| s.function).collect();
        let files: IndexSet<usize> = deciding.iter().map(|f| self.code.symbols[*f].file).collect();
        if let Some(usage) = files.iter().map(|f| self.usage(*f, &way.name)).find(|usage| !usage.is_empty()) {
            return usage;
        }
        let words: Vec<&str> = way.name.split(' ').skip(1).collect();
        let names: Vec<String> = (0..words.len()).map(|i| plain(&words[i..].concat())).collect();
        let mut calls = deciding.iter().flat_map(|f| &self.from[*f]);
        let same = calls.find(|c| {
            names.contains(&plain(&self.code.symbols[c.to].name)) && !Self::is_skipped(&way.skip, c)
        });
        same.map_or_else(String::new, |c| self.about(c.to))
    }
}

/// `add_parser("run", help="Does this and that")`
fn said_by_parser(text: &str, name: &str) -> Option<String> {
    let last = regex::escape(name.split(' ').next_back()?);
    let parser = pattern(&format!(r#"add_parser\(\s*["']{last}["'][^)]*?help\s*=\s*["']([^"']+)"#)).ok()?;
    Some(parser.captures(text)?[1].to_owned())
}

/// Usage texts: `  run  [flags]   does this and that`
fn said_in_usage(text: &str, name: &str) -> Option<String> {
    let words: Vec<String> = name.split(' ').map(regex::escape).collect();
    let (last, above) = words.split_last()?;
    let above = match above {
        [] => String::new(),
        [.., parent] => format!("(?:{} |{parent} )?", above.join(" ")),
    };
    let line = format!(r#"(?im)^[ \t]{{0,8}}{above}{last}\b[^\n"`]*?[ ]{{2,}}([a-z]+ [a-z]+[^\n"`]*)$"#);
    let said = &pattern(&line).ok()?.captures(text)?[1];
    Some(regex!(r"\s*\(.*$|;\s.*$").replace(said, "").trim().to_owned())
}

pub(super) fn command(
    name: String,
    about: String,
    group: &str,
    chain: Vec<Stretch>,
    skip: Vec<Stretch>,
) -> Way {
    let (own, around) = (Vec::new(), Vec::new());
    Way { kind: WayKind::Command, name, about, group: group.to_owned(), chain, skip, own, around }
}
