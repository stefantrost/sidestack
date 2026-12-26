//! All code of a project, and who calls whom in there.

use indexmap::IndexMap;

use crate::comments::{describe, file_comment, first_sentence};
use crate::facts::{Facts, Import};
use crate::language::{Family, Grammar, is_manifest, is_test, language_of};
use crate::modules::{Manifest, Modules};
use crate::parallel;
use crate::resolve::{Unit, resolve};
use crate::symbols::{CallStats, Link, Symbol, SymbolKind};
use crate::syntax;
use crate::text::{clean, dirname, file_name, lines};

/// A file as it is on disk.
#[derive(Clone, Debug)]
pub struct Source {
    /// From the top of the project, always with `/`.
    pub path: String,
    pub text: String,
}

/// All code of a project, with the calls in it worked out. Files and symbols go by their places in the lists here.
#[derive(Debug, Default)]
pub struct Code {
    pub files: Vec<SourceFile>,
    /// Functions and types, and one for each file for the code outside of them.
    pub symbols: Vec<Symbol>,
    /// Who uses whom.
    pub links: Vec<Link>,
    /// How many calls could be linked.
    pub calls: CallStats,
    /// By symbol, the calls it makes, in the order of the code, and those that lead to it. Without tests.
    pub(crate) from: Vec<Vec<Link>>,
    pub(crate) into: Vec<Vec<Link>>,
    pub(crate) manifests: Vec<Manifest>,
}

/// A file with code.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub path: String,
    /// "go", "rust", "python", "typescript", "javascript", "sql", or "" for others.
    pub lang: &'static str,
    /// Whether it is there for tests, going by its path.
    pub test: bool,
    /// Whether the functions, types and calls in it are known.
    pub parsed: bool,
    /// What is in it, with `\n` at the end of each line except for the last.
    pub text: String,
    /// What it takes from others, by the name it has here.
    pub(crate) imports: IndexMap<String, Import>,
}

impl Code {
    /// Reads the files of a project. Those that [`is_manifest`] is true for have to be among them, or it isn't known
    /// what an import means. Files in other languages can be searched, but not followed.
    pub fn read(sources: Vec<Source>) -> Code {
        let (manifests, sources): (Vec<_>, Vec<_>) = sources.into_iter().partition(|s| is_manifest(&s.path));
        let manifests = manifests.into_iter().map(|Source { path, text }| Manifest { path, text }).collect();
        let sources = sources.into_iter().map(|Source { path, text }| Source { path, text: clean(&text) });
        let sources: Vec<_> = sources.filter(|source| !source.text.trim().is_empty()).collect();
        let facts = parallel::map(&sources, facts);
        let mut code = link(&sources, &facts, manifests);
        code.files = sources.into_iter().zip(facts).map(|(source, facts)| file(source, facts)).collect();
        code.connect();
        code
    }

    /// Finds out what calls and what is called.
    fn connect(&mut self) {
        (self.from, self.into) = (vec![Vec::new(); self.symbols.len()], vec![Vec::new(); self.symbols.len()]);
        for link in &self.links {
            let is_call = self.symbols[link.to].kind == SymbolKind::Function
                && self.symbols[link.from].kind != SymbolKind::Type;
            if is_call && !self.is_test(link.from) && !self.is_test(link.to) {
                self.from[link.from].push(*link);
                self.into[link.to].push(*link);
            }
        }
        self.from.iter_mut().for_each(|calls| calls.sort_by_key(|call| call.line));
    }

    /// What a function calls, in the order of the code. Tests are left out.
    pub fn calls(&self, symbol: usize) -> &[Link] {
        &self.from[symbol]
    }

    /// What calls a function. Tests are left out.
    pub fn callers(&self, symbol: usize) -> &[Link] {
        &self.into[symbol]
    }

    /// A name for a symbol that stays the same when other code changes, unlike its place in the list.
    pub fn key(&self, symbol: usize) -> String {
        format!("{}:{}", self.path_of(symbol), self.symbols[symbol].label())
    }

    /// The place of the symbol with this [key](Self::key).
    pub fn find(&self, key: &str) -> Option<usize> {
        (0..self.symbols.len()).find(|i| self.key(*i) == key)
    }

    /// The function that begins in this line of a file, from 0.
    pub fn function_at(&self, path: &str, line: usize) -> Option<usize> {
        let is_there =
            |s: &Symbol| s.kind == SymbolKind::Function && s.start == line && self.files[s.file].path == path;
        self.symbols.iter().position(is_there)
    }

    /// What the comment above a function or type says, or its docstring in Python, in one sentence. For the code
    /// outside of functions, what the file says about itself. Empty without one.
    pub fn about(&self, symbol: usize) -> String {
        let s = &self.symbols[symbol];
        let SourceFile { text, lang, .. } = &self.files[s.file];
        match s.kind {
            SymbolKind::File => first_sentence(&file_comment(&lines(text), lang), ""),
            _ => describe(&lines(text), s.start, lang, &s.name),
        }
    }

    pub fn path_of(&self, symbol: usize) -> &str {
        &self.files[self.symbols[symbol].file].path
    }

    /// Whether a symbol is in a test, or in a file with tests.
    pub fn is_test(&self, symbol: usize) -> bool {
        self.symbols[symbol].test || self.files[self.symbols[symbol].file].test
    }

    /// By file, its symbols.
    pub(crate) fn symbols_by_file(&self) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.files.len()];
        for (i, s) in self.symbols.iter().enumerate() {
            out[s.file].push(i);
        }
        out
    }

    /// By file, its lines.
    pub(crate) fn lines(&self) -> Vec<Vec<&str>> {
        self.files.iter().map(|f| lines(&f.text)).collect()
    }
}

/// `None` for a language that isn't taken apart, and for code that is nested too deeply.
fn facts(source: &Source) -> Option<Facts> {
    let grammar = Grammar::of(&source.path)?;
    let (name, count) = (file_name(&source.path), lines(&source.text).len());
    syntax::parse(grammar, &source.text, |root| {
        Facts::read(root, grammar.family(), name, count, is_test(&source.path))
    })
}

fn file(source: Source, facts: Option<Facts>) -> SourceFile {
    let Source { path, text } = source;
    SourceFile {
        lang: language_of(&path),
        test: is_test(&path),
        parsed: facts.is_some(),
        imports: facts.map(|facts| facts.imports).unwrap_or_default(),
        path,
        text,
    }
}

/// Links all names to what they mean. The files are still missing.
fn link(sources: &[Source], facts: &[Option<Facts>], manifests: Vec<Manifest>) -> Code {
    let paths: Vec<&str> = sources.iter().map(|s| s.path.as_str()).collect();
    let unit = |(file, facts)| {
        let (path, facts): (&str, &Option<Facts>) = (paths[file], facts);
        let family = Grammar::of(path)?.family();
        let scope = if family == Family::Go { dirname(path) } else { path };
        Some(Unit { file, family, facts: facts.as_ref()?, scope })
    };
    let units: Vec<Unit> = facts.iter().enumerate().filter_map(unit).collect();
    let mut found = resolve(&units, &Modules::new(&paths, &manifests));
    // Others can still be searched.
    let others = sources.iter().enumerate().filter(|(file, _)| facts[*file].is_none());
    found.symbols.extend(others.map(|(file, source)| Symbol {
        name: file_name(&source.path).to_owned(),
        owner: None,
        kind: SymbolKind::File,
        file,
        start: 0,
        end: lines(&source.text).len() - 1,
        test: is_test(&source.path),
        bodiless: false,
    }));
    Code { symbols: found.symbols, links: found.links, calls: found.calls, manifests, ..Code::default() }
}
