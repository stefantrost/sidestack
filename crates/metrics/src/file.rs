//! Reads source code: its lines, its functions, and how many decisions each of them takes.

use std::collections::HashSet;
use std::ops::Range;

use anyhow::{Context, Result};
use tree_sitter::{Node, Parser, Tree, TreeCursor};

use crate::about::about;
use crate::cognitive::{Cost, costs};
use crate::ignored::ignored;
use crate::language::{Syntax, is_test, language};
use crate::syntax;
use crate::text::regex;
use crate::uses::Use;

/// A file with code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub language: &'static str,
    /// Whether its functions are known. If not, its comments count as code.
    pub is_parsed: bool,
    /// The first sentence of the comment at its top. Empty without one, and in languages that have no place for it.
    pub about: String,
    /// All of its lines, which is what git counts.
    pub length: usize,
    /// Lines of code, without empty ones, comments and tests.
    pub lines: usize,
    /// Lines of tests, counted the same way.
    pub tests: usize,
    /// In the order of the file, without tests.
    pub functions: Vec<Function>,
    /// Where something can go wrong and the code goes on without telling anyone, with the beginning of that code.
    /// `None` when it isn't known for the language.
    pub ignored: Option<Vec<Spot>>,
    /// What it takes from other files and from outside, each thing once. `None` when it isn't known for the
    /// language, and for tests.
    pub uses: Option<Vec<Use>>,
    /// Its lines of code, with single spaces. [`copies`](crate::copies()) compares them. In languages of which only
    /// the lines are counted, comments are among them.
    pub code: Vec<Spot>,
}

/// A line, and what is written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    /// From 1.
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Function {
    /// With the type it belongs to.
    pub name: String,
    /// Where it begins and ends in the file, from 1.
    pub line: usize,
    pub end: usize,
    /// Lines of code, without those of functions inside it that have a name of their own.
    pub lines: usize,
    /// Its cyclomatic complexity: one more than the decisions it takes.
    pub complexity: usize,
    /// Its cognitive complexity: how hard it is to follow. Branches inside of others count more, a `match` once.
    pub cognitive: usize,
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
        about: about(language.name, text),
        length: text.lines().count(),
        ..File::default()
    };
    match &language.syntax {
        Some(syntax) => outline(text, syntax, &mut file).with_context(|| format!("can't read {path}"))?,
        None => {
            file.code = text.lines().enumerate().filter_map(|(row, line)| spot(row, line)).collect();
            file.lines = file.code.len();
        }
    }
    if let Some(syntax) = &language.scripts {
        file.uses = Some(in_scripts(text, syntax).with_context(|| format!("can't read {path}"))?);
    }
    if is_test(path) {
        file.tests += std::mem::take(&mut file.lines);
        (file.functions, file.ignored, file.uses, file.code) = Default::default();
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
    /// Lines with a comment.
    commented: Vec<bool>,
    functions: Vec<Function>,
    /// Where each of them is in the text.
    ranges: Vec<Range<usize>>,
    /// For each of them, one more than the decisions seen so far. Less than that for a moment, see
    /// [`Syntax::exhaustive`].
    ways: Vec<isize>,
    /// What the current node is in, with the depth of that.
    around: Vec<(u32, Around<'a>)>,
    /// Depth at which the next node is a test.
    marked: Option<u32>,
}

fn parse(text: &str, syntax: &Syntax) -> Result<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&(syntax.grammar)())?;
    parser.parse(text, None).context("the parser gave up")
}

/// What the scripts in a page use, such as one of Svelte.
fn in_scripts(text: &str, syntax: &Syntax) -> Result<Vec<Use>> {
    let mut found = Vec::new();
    for script in regex!(r"(?s)<script\b[^>]*>(.*?)</script>").captures_iter(text) {
        let (Some(code), Some(read)) = (script.get(1), syntax.uses) else { continue };
        let tree = parse(code.as_str(), syntax)?;
        let above = text[..code.start()].matches('\n').count();
        let uses = read(syntax::Node::new(tree.root_node(), code.as_str())).into_iter();
        found.extend(uses.map(|one| Use { line: one.line + above, ..one }));
    }
    Ok(found)
}

fn outline(text: &str, syntax: &Syntax, file: &mut File) -> Result<()> {
    let tree = parse(text, syntax)?;
    let length = text.split('\n').count();
    let mut outline = Outline {
        text,
        syntax,
        owners: vec![Owner::File; length],
        code: text.as_bytes().to_vec(),
        commented: vec![false; length],
        functions: Vec::new(),
        ranges: Vec::new(),
        ways: Vec::new(),
        around: Vec::new(),
        marked: None,
    };
    outline.walk(tree.walk());
    let root = syntax::Node::new(tree.root_node(), text);
    outline.add_up(&costs(root, syntax.forks));
    file.ignored = (!syntax.checks.is_empty()).then(|| outline.ignored(root));
    file.uses = syntax.uses.map(|read| outline.uses(read(root)));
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
            self.commented[node.start_position().row..=node.end_position().row].fill(true);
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
            let end = node.end_position().row + 1;
            self.functions.push(Function { name, line, end, ..Function::default() });
            self.ranges.push(node.byte_range());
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

    /// Gives each function its complexities.
    fn add_up(&mut self, costs: &[Cost]) {
        for (function, ways) in self.functions.iter_mut().zip(&self.ways) {
            function.complexity = (*ways).max(1) as usize;
        }
        for cost in costs {
            // They are in the order they begin, so the innermost one is the last.
            if let Some(at) = self.ranges.iter().rposition(|range| range.contains(&cost.at)) {
                self.functions[at].cognitive += cost.points;
            }
        }
    }

    /// Without tests, and where a comment says why.
    fn ignored(&self, root: syntax::Node) -> Vec<Spot> {
        let is_explained = |(first, last): (usize, usize)| {
            self.commented[first.saturating_sub(1)..=last].iter().any(|has_comment| *has_comment)
        };
        let nodes = ignored(root, self.syntax.checks).into_iter();
        let nodes = nodes.filter(|node| {
            let rows = node.rows();
            !matches!(self.owners[rows.0], Owner::Test) && !is_explained(rows)
        });
        let spot = |node: syntax::Node| Spot { line: node.rows().0 + 1, text: one_line(node.text()) };
        let mut spots: Vec<Spot> = nodes.map(spot).collect();
        spots.dedup_by_key(|spot| spot.line);
        spots
    }

    /// Without those of tests, and only the first of the same.
    fn uses(&self, mut uses: Vec<Use>) -> Vec<Use> {
        let mut known = HashSet::new();
        uses.retain(|one| {
            !matches!(self.owners[one.line - 1], Owner::Test)
                && known.insert((one.path.clone(), one.passes_on.clone()))
        });
        uses
    }
}

/// Notes what the lines of `node` belong to. What is inside comes later and takes its lines from it.
fn own(owners: &mut [Owner], node: Node, owner: Owner) {
    owners[node.start_position().row..=node.end_position().row].fill(owner);
}

/// A line with single spaces. `None` when it is empty.
fn spot(row: usize, line: &str) -> Option<Spot> {
    let text = single_spaces(line);
    (!text.is_empty()).then_some(Spot { line: row + 1, text })
}

fn single_spaces(code: &str) -> String {
    code.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The beginning of some code, on one line.
fn one_line(code: &str) -> String {
    const LONGEST: usize = 100;
    let line = single_spaces(code);
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn count(code: &[u8], owners: &[Owner], file: &mut File) {
    let lines = code.split(|byte| *byte == b'\n').zip(owners).enumerate();
    for (row, (line, owner)) in lines {
        let Some(spot) = spot(row, &String::from_utf8_lossy(line)) else { continue };
        if let Owner::Test = owner {
            file.tests += 1;
            continue;
        }
        if let Owner::Function(at) = owner {
            file.functions[*at].lines += 1;
        }
        file.lines += 1;
        file.code.push(spot);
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

    /// The functions without their end and cognitive complexity, and the lines of code and tests.
    fn outline(path: &str, text: &str) -> (Vec<Function>, usize, usize) {
        let file = read(path, text).unwrap().unwrap();
        let functions = file.functions.into_iter().map(|f| function(&f.name, f.line, f.lines, f.complexity));
        (functions.collect(), file.lines, file.tests)
    }

    fn function(name: &str, line: usize, lines: usize, complexity: usize) -> Function {
        Function { name: name.into(), line, lines, complexity, ..Function::default() }
    }

    /// Cognitive complexity of each function.
    fn cognitive(path: &str, text: &str) -> Vec<usize> {
        read(path, text).unwrap().unwrap().functions.iter().map(|function| function.cognitive).collect()
    }

    /// Lines where an error is ignored.
    fn ignored(path: &str, text: &str) -> Vec<usize> {
        read(path, text).unwrap().unwrap().ignored.unwrap().iter().map(|spot| spot.line).collect()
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
    fn tests_and_code_that_a_program_wrote_are_left_out() {
        assert_eq!(outline("a_test.go", "package a\n\nfunc TestA() {}\n"), (Vec::new(), 0, 2));
        assert!(read("a.pb.go", "// Code generated by protoc. DO NOT EDIT.\npackage a\n").unwrap().is_none());
    }

    #[test]
    fn branches_inside_of_others_are_harder_to_follow() {
        // The first example of SonarSource's paper, and the second: a switch counts once.
        let go = "package a\nfunc sum(max int) int {\n\ttotal := 0\nOUT:\n\tfor i := 1; i <= max; i++ {\n\t\tfor j := 2; j < i; j++ {\n\t\t\t\
                  if i%j == 0 {\n\t\t\t\tcontinue OUT\n\t\t\t}\n\t\t}\n\t\ttotal += i\n\t}\n\treturn total\n}\n\
                  func words(n int) string {\n\tswitch n {\n\tcase 1:\n\t\treturn \"one\"\n\tcase 2:\n\t\treturn \"a couple\"\n\tdefault:\n\t\t\
                  return \"lots\"\n\t}\n}\nfunc f(a, b, c, d bool) {\n\tif a && b && c || d {\n\t}\n}\n";
        assert_eq!(cognitive("a.go", go), [7, 1, 3]);
        // `else` and `elif` cost one, but an `if` inside of `else` two.
        let python = "def f(a, b):\n    if a:\n        pass\n    elif b:\n        pass\n    else:\n        if a:\n            pass\n";
        assert_eq!(cognitive("a.py", python), [5]);
        let rust = "fn f(a: Option<u8>) -> u8 {\n    let Some(a) = a else { return 0 };\n    match a {\n        1 if a > 0 => 1,\n        _ => 3,\n    }\n}\n\
                    fn g() {\n    if a { } else if b { } else { if c {} }\n    x.map(|x| if x { 1 } else { 2 });\n    'a: loop { break 'a }\n}\n";
        assert_eq!(cognitive("a.rs", rust), [2, 1 + 1 + 1 + 2 + 2 + 1 + 2]);
        let script =
            "function f() {\n  try { a() } catch (e) { if (a) {} }\n  return a ? (b ? 1 : 2) : 3;\n}\n";
        assert_eq!(cognitive("a.ts", script), [1 + 2 + 1 + 2]);
    }

    #[test]
    fn swift_and_shell_are_followed_like_the_others() {
        let swift = "func f() {\n  if a && b || c { x() } else if let q = q { y() } else { if d { z() } }\n  guard let b = c else { return }\n  \
                     do { try g() } catch { if a { } }\n  switch a { case 1: x()\n default: y() }\n  let t = a ? 1 : 2\n  l.map { x in if x { y() } }\n}\n";
        // The first line has `if`, two runs, `else if`, `else` and the `if` in there.
        assert_eq!(cognitive("a.swift", swift), [(1 + 2 + 1 + 1 + 2) + 1 + (1 + 2) + 1 + 1 + 2]);
        let shell = "go() {\n  if a && b; then x; elif y; then z; else w; fi\n  for i in 1 2; do\n    while a; do x; done\n  done\n  \
                     case $a in 1) x;; *) y;; esac\n  [ a ] && b\n}\n";
        assert_eq!(cognitive("a.sh", shell), [(1 + 1 + 1 + 1) + (1 + 2) + 1 + 1]);
    }

    #[test]
    fn a_function_takes_the_points_inside_of_it_but_not_those_of_a_named_one_in_there() {
        let text = "fn a() {\n    fn b() { if x {} }\n    if y {}\n}\n#[cfg(test)]\nmod tests { fn t() { if z {} } }\n";
        let functions = read("a.rs", text).unwrap().unwrap().functions;
        let functions: Vec<_> = functions.iter().map(|f| (&*f.name, f.line, f.end, f.cognitive)).collect();
        assert_eq!(functions, [("a", 1, 4, 1), ("b", 2, 2, 2)]);
    }

    #[test]
    fn errors_that_nobody_hears_of_are_found() {
        let go = "package a\nfunc f() {\n\t_ = g()\n\tb, _ := os.ReadFile(p)\n\tn, _ := count()\n\t_ = file.Close()\n\tif err != nil {\n\t\treturn nil\n\t}\n\t\
                  if err := g(); err != nil {\n\t\treturn err\n\t}\n\t// Not important.\n\t_ = g()\n}\n";
        assert_eq!(ignored("a.go", go), [3, 4, 7]);
        let python = "try:\n    f()\nexcept Exception:\n    pass\ntry:\n    f()\nexcept KeyError:\n    pass\ntry:\n    f()\nexcept:\n    raise\n";
        assert_eq!(ignored("a.py", python), [3]);
        let rust = "fn f() {\n    let _ = g();\n    let _ = tx.send(1);\n    g().ok();\n    if let Ok(x) = g() { h(x); }\n    \
                    match g() { Ok(_) => h(), Err(_) => {} }\n    let Ok(x) = g() else { return Err(e) };\n}\n\
                    #[test]\nfn t() { let _ = g(); }\n";
        assert_eq!(ignored("a.rs", rust), [2, 4, 5, 6]);
        let script = "try { f() } catch {}\ng().catch(() => {});\ntry { f() } catch (e) { log(e) }\n";
        assert_eq!(ignored("a.ts", script), [1, 2]);
        assert_eq!(read("a.sh", "a || true\n").unwrap().unwrap().ignored, None);
        let go = "package a\nfunc f() {\n\tif err != nil {\n\t\treturn nil\n\t}\n}\n";
        let text = |go: &str| read("a.go", go).unwrap().unwrap().ignored.unwrap().remove(0).text;
        assert_eq!(text(go), "if err != nil { return nil }");
        let long = text(&go.replace("return nil", &format!("return \"{}\"", "ü".repeat(200))));
        assert!(long.chars().count() == 101 && long.ends_with("ü…"), "{long}");
    }

    #[test]
    fn lines_of_code_are_kept_without_comments_and_indentation() {
        let file = read("a.rs", "// About\nfn a() {\n    b(1,   2); // why\n}\n").unwrap().unwrap();
        let code: Vec<_> = file.code.iter().map(|spot| (spot.line, &*spot.text)).collect();
        assert_eq!(code, [(2, "fn a() {"), (3, "b(1, 2);"), (4, "}")]);
        // Also of a language whose functions aren't read. There, comments can't be told apart.
        let file = read("a.css", "/* About */\n\na {\n  color:  red;\n}\n").unwrap().unwrap();
        let code: Vec<_> = file.code.iter().map(|spot| (spot.line, &*spot.text)).collect();
        assert_eq!((file.lines, &code[..2]), (4, &[(1, "/* About */"), (3, "a {")][..]));
    }

    #[test]
    fn broken_and_empty_code_is_read_as_far_as_it_goes() {
        assert_eq!(outline("a.rs", ""), (Vec::new(), 0, 0));
        assert_eq!(outline("a.rs", "\r\n// ä\r\nfn a() {}\r\n").0, [function("a", 3, 1, 1)]);
        assert_eq!(outline("a.rs", "fn a() {}\nfn b( {{{ ä\n").0[0], function("a", 1, 1, 1));
        let deep = format!("fn a() {{ {}1{} }}", "(".repeat(20_000), ")".repeat(20_000));
        assert_eq!(outline("a.rs", &deep).0, [function("a", 1, 1, 1)]);
        let deep = format!("fn a() {{ if {} {{}} }}", vec!["a"; 20_000].join(" && "));
        assert_eq!(cognitive("a.rs", &deep), [2]);
    }
}
