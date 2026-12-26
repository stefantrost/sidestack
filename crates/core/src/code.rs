//! Reads source code: its lines, its functions, and how many decisions each of them takes.

use anyhow::{Context, Result};
use tree_sitter::{Node, Parser, TreeCursor};

use crate::docs::is_noise;

/// A file with code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Relative to the project.
    pub path: String,
    pub language: &'static str,
    /// Whether its functions are known. If not, its comments count as code.
    pub is_parsed: bool,
    /// All of its lines, which is what git counts.
    pub length: usize,
    /// Lines of code, without empty ones, comments and tests.
    pub lines: usize,
    /// Lines of tests, counted the same way.
    pub tests: usize,
    /// In the order of the file, without tests.
    pub functions: Vec<Function>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// With the type it belongs to.
    pub name: String,
    /// Where it begins in the file, from 1.
    pub line: usize,
    /// Lines of code, without those of functions inside it that have a name of their own.
    pub lines: usize,
    /// Its cyclomatic complexity: one more than the decisions it takes.
    pub complexity: usize,
}

struct Language {
    name: &'static str,
    endings: &'static [&'static str],
    /// `None` when only its lines are counted, with comments.
    syntax: Option<Syntax>,
}

/// What to look for in the syntax tree, by kind of node.
struct Syntax {
    grammar: fn() -> tree_sitter::Language,
    functions: &'static [&'static str],
    /// What a function can belong to.
    types: &'static [&'static str],
    /// What stands between a type and its function in a name.
    joint: &'static str,
    /// Each of these is another way through a function.
    decisions: &'static [&'static str],
    /// Those of which one case is always taken, so that it is no decision.
    exhaustive: &'static [&'static str],
    /// Whether a string that stands alone is a comment.
    has_docstrings: bool,
}

const RUST: Syntax = Syntax {
    grammar: || tree_sitter_rust::LANGUAGE.into(),
    functions: &["function_item"],
    types: &["impl_item", "trait_item"],
    joint: "::",
    // Not `?`: like an exception, it only passes on what went wrong.
    decisions: &[
        "if_expression",
        "while_expression",
        "for_expression",
        "loop_expression",
        "match_arm",
        "&&",
        "||",
    ],
    exhaustive: &["match_expression"],
    has_docstrings: false,
};

const GO: Syntax = Syntax {
    grammar: || tree_sitter_go::LANGUAGE.into(),
    functions: &["function_declaration", "method_declaration"],
    types: &[],
    joint: ".",
    decisions: &[
        "if_statement",
        "for_statement",
        "expression_case",
        "type_case",
        "communication_case",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
};

const PYTHON: Syntax = Syntax {
    grammar: || tree_sitter_python::LANGUAGE.into(),
    functions: &["function_definition"],
    types: &["class_definition"],
    joint: ".",
    decisions: &[
        "if_statement",
        "elif_clause",
        "for_statement",
        "while_statement",
        "except_clause",
        "case_clause",
        "conditional_expression",
        "for_in_clause",
        "if_clause",
        "boolean_operator",
    ],
    exhaustive: &[],
    has_docstrings: true,
};

const SWIFT: Syntax = Syntax {
    grammar: || tree_sitter_swift::LANGUAGE.into(),
    functions: &["function_declaration", "init_declaration", "property_declaration"],
    types: &["class_declaration", "protocol_declaration"],
    joint: ".",
    decisions: &[
        "if_statement",
        "guard_statement",
        "for_statement",
        "while_statement",
        "repeat_while_statement",
        "switch_entry",
        "catch_block",
        "ternary_expression",
        "&&",
        "||",
    ],
    exhaustive: &["switch_statement"],
    has_docstrings: false,
};

/// JavaScript too: this grammar knows all of it.
const TSX: Syntax = Syntax {
    grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    functions: &[
        "function_declaration",
        "generator_function_declaration",
        "method_definition",
        "variable_declarator",
        "public_field_definition",
        "pair",
    ],
    types: &["class_declaration", "abstract_class_declaration"],
    joint: ".",
    decisions: &[
        "if_statement",
        "for_statement",
        "for_in_statement",
        "while_statement",
        "do_statement",
        "switch_case",
        "catch_clause",
        "ternary_expression",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
};

const TYPESCRIPT: Syntax = Syntax { grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), ..TSX };

const SHELL: Syntax = Syntax {
    grammar: || tree_sitter_bash::LANGUAGE.into(),
    functions: &["function_definition"],
    types: &[],
    joint: ".",
    decisions: &[
        "if_statement",
        "elif_clause",
        "for_statement",
        "c_style_for_statement",
        "while_statement",
        "case_item",
        "&&",
        "||",
    ],
    exhaustive: &[],
    has_docstrings: false,
};

const fn read_in_full(name: &'static str, endings: &'static [&'static str], syntax: Syntax) -> Language {
    Language { name, endings, syntax: Some(syntax) }
}

const fn only_counted(name: &'static str, endings: &'static [&'static str]) -> Language {
    Language { name, endings, syntax: None }
}

static LANGUAGES: [Language; 31] = [
    read_in_full("Rust", &["rs"], RUST),
    read_in_full("Go", &["go"], GO),
    read_in_full("Python", &["py"], PYTHON),
    read_in_full("Swift", &["swift"], SWIFT),
    read_in_full("TypeScript", &["ts", "mts", "cts"], TYPESCRIPT),
    read_in_full("TypeScript", &["tsx"], TSX),
    read_in_full("JavaScript", &["js", "jsx", "mjs", "cjs"], TSX),
    read_in_full("Shell", &["sh", "bash"], SHELL),
    only_counted("Zsh", &["zsh"]),
    only_counted("Svelte", &["svelte"]),
    only_counted("Vue", &["vue"]),
    only_counted("HTML", &["html", "htm"]),
    only_counted("CSS", &["css", "scss", "sass", "less"]),
    only_counted("SQL", &["sql"]),
    only_counted("C", &["c", "h"]),
    only_counted("C++", &["cc", "cpp", "cxx", "hpp", "hh"]),
    only_counted("C#", &["cs"]),
    only_counted("Objective-C", &["m", "mm"]),
    only_counted("Java", &["java"]),
    only_counted("Kotlin", &["kt", "kts"]),
    only_counted("Scala", &["scala"]),
    only_counted("Dart", &["dart"]),
    only_counted("Ruby", &["rb"]),
    only_counted("PHP", &["php"]),
    only_counted("Lua", &["lua"]),
    only_counted("Zig", &["zig"]),
    only_counted("Elixir", &["ex", "exs"]),
    only_counted("Clojure", &["clj", "cljs"]),
    only_counted("Haskell", &["hs"]),
    only_counted("OCaml", &["ml", "mli"]),
    only_counted("R", &["r"]),
];

fn language(path: &str) -> Option<&'static Language> {
    let (_, ending) = path.rsplit('/').next()?.rsplit_once('.')?;
    LANGUAGES.iter().find(|language| language.endings.iter().any(|e| e.eq_ignore_ascii_case(ending)))
}

/// Whether a file with this path has code that is the project's own.
pub fn is_code(path: &str) -> bool {
    language(path).is_some() && !path.split('/').any(is_noise) && !path.contains(".min.")
}

/// Whether a file with this path only has tests, by the names that are usual for them.
pub fn is_test(path: &str) -> bool {
    const FOLDERS: [&str; 7] = ["test", "tests", "__tests__", "spec", "specs", "testdata", "fixtures"];
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", path));
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    folders.split('/').any(|f| FOLDERS.contains(&&*f.to_lowercase()) || f.ends_with("Tests"))
        || ["test", "tests", "conftest"].contains(&name)
        || name.starts_with("test_")
        || ["_test", "_tests", ".test", ".spec", "Test", "Tests"].iter().any(|end| name.ends_with(end))
}

/// Reads the code in a file. `None` when a program wrote it.
pub fn read(path: &str, text: &str) -> Result<Option<File>> {
    let Some(language) = language(path) else { return Ok(None) };
    if text.lines().take(5).any(|line| line.contains("DO NOT EDIT") || line.contains("@generated")) {
        return Ok(None);
    }
    let mut file = File {
        path: path.into(),
        language: language.name,
        is_parsed: language.syntax.is_some(),
        length: text.lines().count(),
        lines: 0,
        tests: 0,
        functions: Vec::new(),
    };
    match &language.syntax {
        Some(syntax) => outline(text, syntax, &mut file).with_context(|| format!("can't read {path}"))?,
        None => file.lines = text.lines().filter(|line| !line.trim().is_empty()).count(),
    }
    if is_test(path) {
        file.tests += std::mem::take(&mut file.lines);
        file.functions.clear();
    }
    Ok(Some(file))
}

/// Something that a part of the tree is in.
#[derive(Clone, Copy, PartialEq)]
enum Around<'a> {
    Type(&'a str),
    /// By its place in the list.
    Function(usize),
    Test,
}

/// What a line is a part of, the innermost of it.
#[derive(Clone, Copy)]
enum Owner {
    File,
    Function(usize),
    Test,
}

/// What is known of a file while its syntax tree is gone through.
struct Outline<'a> {
    text: &'a str,
    syntax: &'a Syntax,
    owners: Vec<Owner>,
    /// The text with spaces in place of comments.
    code: Vec<u8>,
    functions: Vec<Function>,
    /// For each of them, one more than the decisions seen so far. Less than that for a moment, see
    /// [`Syntax::exhaustive`].
    ways: Vec<isize>,
    /// What the current node is in, with the depth of that.
    around: Vec<(u32, Around<'a>)>,
    /// Depth at which the next node is a test.
    marked: Option<u32>,
}

fn outline(text: &str, syntax: &Syntax, file: &mut File) -> Result<()> {
    let mut parser = Parser::new();
    parser.set_language(&(syntax.grammar)())?;
    let tree = parser.parse(text, None).context("the parser gave up")?;
    let mut outline = Outline {
        text,
        syntax,
        owners: vec![Owner::File; text.split('\n').count()],
        code: text.as_bytes().to_vec(),
        functions: Vec::new(),
        ways: Vec::new(),
        around: Vec::new(),
        marked: None,
    };
    outline.walk(tree.walk());
    for (function, ways) in outline.functions.iter_mut().zip(outline.ways) {
        function.complexity = ways.max(1) as usize;
    }
    file.functions = outline.functions;
    count(&outline.code, &outline.owners, file);
    Ok(())
}

impl<'a> Outline<'a> {
    /// Goes through all nodes, each before those inside it. Code can be nested too deeply for a function
    /// that calls itself.
    fn walk(&mut self, mut cursor: TreeCursor) {
        // The cursor would count it anew each time.
        let mut depth = 0;
        loop {
            if self.enter(cursor.node(), depth) && cursor.goto_first_child() {
                depth += 1;
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return;
                }
                depth -= 1;
            }
        }
    }

    /// Notes what `node` is. False when it is a comment, with nothing inside.
    fn enter(&mut self, node: Node, depth: u32) -> bool {
        while self.around.pop_if(|(outer, _)| *outer >= depth).is_some() {}
        if node.kind().ends_with("comment") || self.syntax.has_docstrings && is_docstring(node) {
            let comment = self.code[node.byte_range()].iter_mut();
            comment.filter(|byte| **byte != b'\n').for_each(|byte| *byte = b' ');
            return false;
        }
        if node.kind() == "attribute_item" {
            if marks_test(self.words(node)) {
                self.marked = Some(depth);
            }
            if self.marked == Some(depth) {
                own(&mut self.owners, node, Owner::Test);
            }
        } else if self.marked.take_if(|marked| *marked == depth).is_some() {
            own(&mut self.owners, node, Owner::Test);
            self.around.push((depth, Around::Test));
        } else if !self.around.iter().any(|(_, a)| *a == Around::Test) {
            self.begin(node, depth);
            self.weigh(node);
        }
        true
    }

    fn words(&self, node: Node) -> &'a str {
        self.text.get(node.byte_range()).unwrap_or_default()
    }

    /// Notes the type or the function that `node` is, if it is one.
    fn begin(&mut self, node: Node, depth: u32) {
        if self.syntax.types.contains(&node.kind()) {
            let name = node.child_by_field_name("type").or(node.child_by_field_name("name"));
            self.around.extend(name.map(|name| (depth, Around::Type(plain(name, self.text)))));
        } else if let Some(name) = function(node, self.text, self.syntax) {
            let outer = self.around.iter().rev().find_map(|(_, a)| match a {
                Around::Type(name) => Some(*name),
                _ => None,
            });
            let outer = outer.or_else(|| receiver(node, self.text));
            let name = outer.map_or(name.into(), |outer| format!("{outer}{}{name}", self.syntax.joint));
            let (at, line) = (self.functions.len(), node.start_position().row + 1);
            own(&mut self.owners, node, Owner::Function(at));
            self.around.push((depth, Around::Function(at)));
            self.functions.push(Function { name, line, lines: 0, complexity: 0 });
            self.ways.push(1);
        }
    }

    /// Counts `node` for the function it is in, if it is a decision.
    fn weigh(&mut self, node: Node) {
        let current = self.around.iter().rev().find_map(|(_, a)| match a {
            Around::Function(at) => Some(*at),
            _ => None,
        });
        let Some(at) = current else { return };
        let decides = self.syntax.decisions.contains(&node.kind()) && !is_default(self.words(node));
        let is_exhaustive = self.syntax.exhaustive.contains(&node.kind());
        self.ways[at] += isize::from(decides) - isize::from(is_exhaustive);
    }
}

/// Notes what the lines of `node` belong to. What is inside comes later and takes its lines from it.
fn own(owners: &mut [Owner], node: Node, owner: Owner) {
    owners[node.start_position().row..=node.end_position().row].fill(owner);
}

fn count(code: &[u8], owners: &[Owner], file: &mut File) {
    let lines = code.split(|byte| *byte == b'\n').zip(owners);
    for (_, owner) in lines.filter(|(line, _)| !line.trim_ascii().is_empty()) {
        match owner {
            Owner::Test => file.tests += 1,
            Owner::File => file.lines += 1,
            Owner::Function(at) => {
                file.lines += 1;
                file.functions[*at].lines += 1;
            }
        }
    }
    // One that shares its only line with the next.
    file.functions.iter_mut().for_each(|function| function.lines = function.lines.max(1));
}

/// The name of the function that `node` is. `None` when it isn't one, or has no name.
fn function<'a>(node: Node, text: &'a str, syntax: &Syntax) -> Option<&'a str> {
    if !syntax.functions.contains(&node.kind()) {
        return None;
    }
    let name = match node.kind() {
        "variable_declarator" | "public_field_definition" | "pair" => {
            let value = node.child_by_field_name("value")?.kind();
            let is_function =
                ["arrow_function", "function_expression", "generator_function"].contains(&value);
            node.child_by_field_name("name").or(node.child_by_field_name("key")).filter(|_| is_function)
        }
        // A Swift property with code, such as the `body` of a view.
        "property_declaration" => {
            node.child_by_field_name("computed_value").and_then(|_| node.child_by_field_name("name"))
        }
        _ => node.child_by_field_name("name"),
    };
    Some(plain(name?, text))
}

/// The type of a method in Go, which is in front of its name.
fn receiver<'a>(node: Node, text: &'a str) -> Option<&'a str> {
    let receiver = text.get(node.child_by_field_name("receiver")?.byte_range())?;
    let name = receiver.trim_matches(['(', ')', ' ']).rsplit([' ', '*']).next()?;
    name.split('[').next()
}

/// A name without the types it takes and on one line.
fn plain<'a>(name: Node, text: &'a str) -> &'a str {
    let name = text.get(name.byte_range()).unwrap_or_default();
    name.split(['<', '\n']).next().unwrap_or_default().trim()
}

/// Whether an attribute in Rust is `#[test]`, `#[cfg(test)]` or the like.
fn marks_test(attribute: &str) -> bool {
    let mut words = attribute.split(|c: char| !c.is_alphanumeric() && c != '_');
    words.any(|word| word == "test") && !attribute.contains("not(test") && !attribute.contains("feature")
}

/// Whether a case is taken when no other is. Other languages have a kind of node for that.
fn is_default(case: &str) -> bool {
    case.starts_with("case _:") || case.starts_with("*)")
}

fn is_docstring(node: Node) -> bool {
    let is_string = || node.named_child(0).is_some_and(|child| child.kind() == "string");
    node.kind() == "expression_statement" && node.named_child_count() == 1 && is_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The functions, and the lines of code and tests.
    fn outline(path: &str, text: &str) -> (Vec<Function>, usize, usize) {
        let file = read(path, text).unwrap().unwrap();
        (file.functions, file.lines, file.tests)
    }

    fn function(name: &str, line: usize, lines: usize, complexity: usize) -> Function {
        Function { name: name.into(), line, lines, complexity }
    }

    #[test]
    fn rust_functions_have_their_type_and_no_tests() {
        let text = r#"//! About
use a::b; // why

impl<'a> App<'a> {
    /// What it does.
    fn go(&self, x: Option<u8>) -> Result<u8> {
        let y = match x {
            Some(1) => 1,
            /* two
               lines */
            Some(_) if a && b => read()?,
            None => 3,
        };

        let f = || if let Some(a) = x && a > 1 { 1 } else { 0 };
        fn inner() -> u8 {
            1
        }
        Ok("a
        // no comment
        b")
    }
}
impl fmt::Display for Foo<u8> {
    fn fmt(&self) { loop { break } }
}
trait Shape { fn area(&self) -> f32; }
#[cfg(not(test))]
fn real() {}
#[cfg(all(test, unix))]
#[allow(unused)]
mod tests {
    // Not counted.
    #[test]
    fn a() { if x {} }
}
"#;
        let (functions, lines, tests) = outline("src/app.rs", text);
        let expected = [
            // Two of three arms, `&&`, `if` and `&&` again.
            function("App::go", 6, 11, 6),
            function("App::inner", 16, 3, 1),
            function("Foo::fmt", 25, 1, 2),
            function("real", 29, 1, 1),
        ];
        assert_eq!(functions, expected);
        assert_eq!((lines, tests), (23, 6));
    }

    #[test]
    fn each_language_has_its_functions_and_decisions() {
        let go = "package a\n\n// Doc\nfunc (s *Server[T]) Run(a int) error {\n\tif a > 1 && a < 3 || a == 9 {\n\t\treturn nil\n\t}\n\
                  \tswitch a {\n\tcase 1, 2:\n\tdefault:\n\t}\n\tgo func() {\n\t\tfor {\n\t\t}\n\t}()\n\treturn nil\n}\n\
                  func main() {}\n";
        let expected = [function("Server.Run", 4, 14, 6), function("main", 18, 1, 1)];
        assert_eq!(outline("a.go", go), (expected.into(), 16, 0));

        let python = "class A(B):\n    \"\"\"Doc\n\n    more\"\"\"\n    @property\n    def b(self):\n        \"\"\"Doc\"\"\"\n        \
                      x = [i for i in y if i and z]\n        try:\n            pass\n        except E:\n            pass\n        \
                      match x:\n            case 1: pass\n            case _: pass\n        text = \"\"\"a\n\n        b\"\"\"\n        \
                      def c(): return 1 if a else 2\n        return c\n";
        // `for`, `if`, `and`, `except` and the first case.
        let expected = [function("A.b", 6, 12, 6), function("A.c", 19, 1, 2)];
        assert_eq!(outline("a.py", python), (expected.into(), 15, 0));

        let swift = "extension Foo: View {\n    // c\n    var body: some View {\n        if a && b { Text(\"x\") } else if let q = q { }\n    }\n    \
                     var plain = 1\n    init(x: Int) { }\n    func go(_ a: Int) -> Int {\n        guard let b else { return 1 }\n        \
                     switch a { case 1: return 2\n        default: return a > 1 ? 1 : 2 }\n    }\n}\n";
        let expected =
            [function("Foo.body", 3, 3, 4), function("Foo.init", 7, 1, 1), function("Foo.go", 8, 5, 4)];
        assert_eq!(outline("a.swift", swift), (expected.into(), 12, 0));

        let script = "export const run = async (a) => {\n  if (a && b) return a ? 1 : 2;\n  const inner = () => 1;\n};\n\
                      class A {\n  x = () => 1;\n  go() { switch (a) { case 1: default: } }\n}\nconst n = 1;\n\
                      const o = { p: function () { try {} catch {} } };\napp.get(\"/\", (c) => { if (c) {} });\n";
        let expected = [
            function("run", 1, 3, 4),
            function("inner", 3, 1, 1),
            function("A.x", 6, 1, 1),
            function("A.go", 7, 1, 2),
            function("p", 10, 1, 2),
        ];
        for path in ["a.ts", "a.tsx", "a.js"] {
            assert_eq!(outline(path, script), (expected.clone().into(), 11, 0), "{path}");
        }

        let shell = "#!/bin/sh\n# c\ngo() {\n  if [ a ] && [ b ]; then x; elif y; then z; fi\n  case $a in\n    a) b ;;\n    \
                     *) c ;;\n  esac\n}\ngo\n";
        assert_eq!(outline("a.sh", shell), ([function("go", 3, 7, 5)].into(), 8, 0));
        assert_eq!(outline("a.css", "a {\n\n  b: c;\n}\n"), (Vec::new(), 3, 0));
    }

    #[test]
    fn tests_are_told_by_their_path_and_foreign_code_is_left_out() {
        for path in [
            "crates/core/tests/traces.rs",
            "src/tests.rs",
            "a_test.go",
            "test_a.py",
            "src/a.test.ts",
            "a.spec.js",
            "AppTests/Model.swift",
            "ModelTests.swift",
            "conftest.py",
        ] {
            assert!(is_code(path) && is_test(path), "{path}");
        }
        for path in ["src/latest.rs", "src/contest.py", "attest/a.go", "src/testing.rs"] {
            assert!(is_code(path) && !is_test(path), "{path}");
        }
        for path in ["README.md", "Makefile", ".hidden/a.rs", "web/node_modules/a.js", "a.min.js", "rs"] {
            assert!(!is_code(path), "{path}");
        }
        assert_eq!(outline("a_test.go", "package a\n\nfunc TestA() {}\n"), (Vec::new(), 0, 2));
        assert!(read("a.pb.go", "// Code generated by protoc. DO NOT EDIT.\npackage a\n").unwrap().is_none());
    }

    #[test]
    fn broken_and_empty_code_is_read_as_far_as_it_goes() {
        assert_eq!(outline("a.rs", ""), (Vec::new(), 0, 0));
        assert_eq!(outline("a.rs", "\r\n// ä\r\nfn a() {}\r\n").0, [function("a", 3, 1, 1)]);
        assert_eq!(outline("a.rs", "fn a() {}\nfn b( {{{ ä\n").0[0], function("a", 1, 1, 1));
        let deep = format!("fn a() {{ {}1{} }}", "(".repeat(20_000), ")".repeat(20_000));
        assert_eq!(outline("a.rs", &deep).0, [function("a", 1, 1, 1)]);
    }
}
