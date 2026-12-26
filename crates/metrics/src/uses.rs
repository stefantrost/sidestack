//! What a file takes from elsewhere, as it is written there. Which file that means is found in `resolve`.

use std::collections::HashMap;

use crate::syntax::Node;
use crate::text::{last_name, regex};

/// Something that a file takes from elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// From 1.
    pub line: usize,
    /// As it is written, with the one thing it takes at the end: `crate::a::B`, `pkg.a.b` or `./a`.
    pub path: String,
    /// The name by which others get it from here, such as with `export … from`. `*` stands for all there is. In
    /// Rust, each `use` does that, at least for the modules inside.
    pub passes_on: Option<String>,
}

/// Finds all of them in a syntax tree.
pub(crate) type Reader = fn(Node<'_>) -> Vec<Use>;

impl Use {
    fn new(node: Node<'_>, path: impl Into<String>) -> Use {
        Use { line: node.rows().0 + 1, path: path.into(), passes_on: None }
    }
}

pub(crate) fn go(root: Node<'_>) -> Vec<Use> {
    let paths = root.find_all(&["import_spec"]).into_iter().filter_map(|spec| spec.field("path"));
    paths.map(|path| Use::new(path, unquoted(path))).collect()
}

pub(crate) fn python(root: Node<'_>) -> Vec<Use> {
    let taken = |statement: Node<'_>| {
        let names = statement.fields().into_iter().filter(|(_, field)| *field == "name");
        // One with another name here has the real one inside.
        let mut names: Vec<_> =
            names.map(|(name, _)| (name, compact(name.field("name").unwrap_or(name)))).collect();
        if let Some(module) = statement.field("module_name") {
            let module = compact(module);
            let joint = if module.ends_with('.') { "" } else { "." };
            names.iter_mut().for_each(|(_, name)| *name = format!("{module}{joint}{name}"));
            if names.is_empty() {
                names.push((statement, module));
            }
        }
        names.into_iter().map(|(node, path)| Use::new(node, path)).collect::<Vec<_>>()
    };
    root.find_all(&["import_statement", "import_from_statement"]).into_iter().flat_map(taken).collect()
}

/// TypeScript and JavaScript.
pub(crate) fn script(root: Node<'_>) -> Vec<Use> {
    let taken = |node: Node<'_>| {
        let source = match node.kind() {
            "call_expression" => {
                let function = node.field("function")?;
                let loads = function.kind() == "import" || function.text() == "require";
                node.field("arguments").filter(|_| loads)?.kids().into_iter().next()
            }
            _ => node.field("source").or_else(|| node.kids().into_iter().find_map(|kid| kid.field("source"))),
        };
        let source = source.filter(|source| source.kind() == "string")?;
        let passes_on = (node.kind() == "export_statement").then(|| "*".to_owned());
        Some(Use { passes_on, ..Use::new(node, unquoted(source)) })
    };
    let kinds = ["import_statement", "export_statement", "call_expression"];
    root.find_all(&kinds).into_iter().filter_map(taken).collect()
}

/// Also paths in the code, such as `crate::a::run()`, or `a::run()` when there is a `use` for `a`.
pub(crate) fn rust(root: Node<'_>) -> Vec<Use> {
    let kinds = ["mod_item", "use_declaration", "scoped_identifier", "scoped_type_identifier"];
    let (mut taken, mut paths) = (Vec::new(), Vec::new());
    // The modules written inside of this file that the node is in, with their ends.
    let mut around: Vec<(usize, &str)> = Vec::new();
    // What begins before that is a part of something that was read already.
    let mut done = 0;
    for node in root.find_all(&kinds) {
        around.retain(|(end, _)| *end > node.start());
        if node.kind() == "mod_item" {
            let name = node.field("name").filter(|_| node.field("body").is_some());
            around.extend(name.map(|name| (node.end(), name.text())));
        } else if node.start() < done {
            continue;
        } else if node.kind() == "use_declaration" {
            done = node.end();
            let names = node.field("argument").into_iter().flat_map(names);
            taken.extend(names.map(|one| inside(one, &around)));
        } else if let Some(path) = plain_path(node) {
            done = node.end();
            paths.push(inside(Use::new(node, path), &around));
        }
    }
    spell_out(&mut paths, &taken);
    taken.append(&mut paths);
    taken
}

/// Makes paths that begin with a name that was taken go on from there.
fn spell_out(paths: &mut [Use], taken: &[Use]) {
    let known: HashMap<&str, &str> =
        taken.iter().filter_map(|one| Some((one.passes_on.as_deref()?, &*one.path))).collect();
    for one in paths {
        let whole = one.path.split_once("::").and_then(|(first, rest)| Some((known.get(first)?, rest)));
        if let Some((start, rest)) = whole {
            one.path = format!("{start}::{rest}");
        }
    }
}

/// Each name in the tree of a `use`.
fn names(argument: Node<'_>) -> Vec<Use> {
    let mut found = Vec::new();
    let mut open = vec![(argument, String::new())];
    while let Some((node, before)) = open.pop() {
        let mut add = |path: String, name: &str| {
            found.push(Use { passes_on: Some(name.to_owned()), ..Use::new(node, path) });
        };
        match node.kind() {
            "use_list" => open.extend(node.kids().into_iter().rev().map(|kid| (kid, before.clone()))),
            "scoped_use_list" => {
                let before = joined(&before, node.field("path"));
                open.extend(node.field("list").map(|list| (list, before)));
            }
            "use_wildcard" => add(joined(&before, node.kids().into_iter().next()), "*"),
            "use_as_clause" => {
                let name = node.field("alias").map_or("_", Node::text);
                add(joined(&before, node.field("path")), name);
            }
            kind if kind.ends_with("comment") => {}
            _ => {
                let path = joined(&before, Some(node));
                let name = last_name(&path).to_owned();
                add(path, &name);
            }
        }
    }
    found
}

/// The path of `part` in a `use`, with what stands before the list it is in.
fn joined(before: &str, part: Option<Node<'_>>) -> String {
    match part {
        Some(part) if before.is_empty() => compact(part),
        // The module itself, in a list of what is in there.
        Some(part) if part.kind() != "self" => format!("{before}::{}", compact(part)),
        _ => before.to_owned(),
    }
}

/// Makes a path that starts at its own module start at the file.
fn inside(mut one: Use, around: &[(usize, &str)]) -> Use {
    if !around.is_empty() && regex!(r"^(self|super)\b").is_match(&one.path) {
        let modules: String = around.iter().map(|(_, name)| format!("{name}::")).collect();
        one.path = format!("self::{modules}{}", one.path);
    }
    one
}

/// `None` for what belongs to a type, such as `Vec::new`, and for paths with types in between.
fn plain_path(node: Node<'_>) -> Option<String> {
    let path = compact(node);
    let is_plain = regex!(r"^(::)?(r#)?[a-z_][a-z0-9_]*(::(r#)?[A-Za-z_][A-Za-z0-9_]*)+$").is_match(&path);
    is_plain.then_some(path)
}

fn compact(node: Node<'_>) -> String {
    node.text().split_whitespace().collect()
}

fn unquoted(node: Node<'_>) -> &str {
    node.text().trim_matches(['"', '\'', '`'])
}

#[cfg(test)]
mod tests {
    use crate::file::read;

    /// Each line with what is taken there, and the name it is passed on by.
    fn uses(path: &str, text: &str) -> Vec<String> {
        let uses = read(path, text).unwrap().unwrap().uses.unwrap();
        let shown = |name: Option<String>| name.map(|name| format!(" as {name}")).unwrap_or_default();
        uses.into_iter().map(|one| format!("{} {}{}", one.line, one.path, shown(one.passes_on))).collect()
    }

    #[test]
    fn rust_has_uses_and_paths_in_the_code() {
        let text = "use crate::a::{self, B, c::{D as E, *}};\npub(crate) use super::x;\nfn f(p: crate::t::T<other::U>) {\n    \
                    a::run(); x::y();\n    crate::g::go::<u8>(Vec::new(), Status::Gone);\n    crate::g::go();\n}\n\
                    mod inner {\n    use super::super::up;\n    mod deep { fn f() { self::z::z() } }\n}\nfn g() { super::last() }\n\
                    #[cfg(test)]\nmod tests { use crate::only_tests; }\n";
        let expected = [
            "1 crate::a as a",
            "1 crate::a::B as B",
            "1 crate::a::c::D as E",
            "1 crate::a::c as *",
            "2 super::x as x",
            "9 self::inner::super::super::up as up",
            "3 crate::t::T",
            "3 other::U",
            "4 crate::a::run",
            "4 super::x::y",
            "5 crate::g::go",
            "10 self::inner::deep::self::z::z",
            "12 super::last",
        ];
        assert_eq!(uses("a.rs", text), expected);
    }

    #[test]
    fn each_language_has_its_imports() {
        let go = "package a\nimport \"fmt\"\nimport (\n\tx \"a.org/b/c\"\n\t_ `d`\n)\n";
        assert_eq!(uses("a.go", go), ["2 fmt", "4 a.org/b/c", "5 d"]);
        let python = "import a.b, c as d\nfrom . import e\nfrom ..f import (g,\n    h as i)\nfrom j import *\n\
                      from __future__ import annotations\ndef k():\n    from l import m\n";
        let expected = ["1 a.b", "1 c", "2 .e", "3 ..f.g", "4 ..f.h", "5 j", "8 l.m"];
        assert_eq!(uses("a.py", python), expected);
        let script = "import a, { b } from './a';\nimport \"./b.css\";\nexport * from \"./c\";\nexport { d } from './d';\n\
                      export const e = require('./e');\nconst f = () => import('./f');\nimport(name);\nother('./g');\n";
        let expected = ["1 ./a", "2 ./b.css", "3 ./c as *", "4 ./d as *", "5 ./e", "6 ./f"];
        for path in ["a.ts", "a.tsx", "a.js"] {
            assert_eq!(uses(path, script), expected, "{path}");
        }
        assert_eq!(uses("a.ts", "import g = require('./g');\n"), ["1 ./g"]);
        let page = "<script module>\n  import './a';\n</script>\n<p>import './no'</p>\n<script lang=\"ts\">\n  import type { B } from '$lib/b';\n\
                    </script>\n";
        for path in ["a.svelte", "a.vue"] {
            assert_eq!(uses(path, page), ["2 ./a", "6 $lib/b"], "{path}");
        }
    }

    #[test]
    fn it_is_known_when_a_language_cannot_tell() {
        for path in ["a.swift", "a.sh", "a.css", "tests/a.rs"] {
            assert_eq!(read(path, "").unwrap().unwrap().uses, None, "{path}");
        }
        let deep = format!("use {}a{};\n", "a::{".repeat(5_000), "}".repeat(5_000));
        assert_eq!(uses("a.rs", &deep).len(), 1);
    }
}
