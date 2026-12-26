//! Which functions change and read which tables of a database. They are found from the SQL in quotes, and the tables
//! from `CREATE TABLE`, in SQL files and in quotes, in the order of the file names. SQL that is put together while the
//! program runs can be missed, and so are tables that are defined through a library.

use std::collections::HashMap;
use std::sync::LazyLock;

use indexmap::IndexSet;
use regex::{Captures, Regex};

use crate::code::Code;
use crate::strings::strings;
use crate::symbols::{Symbol, SymbolKind};
use crate::text::{folder, pattern, regex};

/// A name, with or without quotes and the schema in front.
const NAME: &str = r#"((?:["\x60\[]?\w+["\x60\]]?\.)?["\x60\[]?\w+["\x60\]]?)"#;

fn with_name(text: &str) -> Regex {
    pattern(&text.replace("NAME", NAME)).expect("the pattern is valid")
}

/// Groups: 1 created, 2 gets another name, which is 3, 4 dropped.
static STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
    with_name(
        r"(?i)\bcreate\s+table\s+(?:if\s+not\s+exists\s+)?NAME\s*\(|\balter\s+table\s+(?:if\s+exists\s+)?(?:only\s+)?NAME\s+rename\s+to\s+NAME|\bdrop\s+table\s+(?:if\s+exists\s+)?NAME",
    )
});
/// Groups: 1 what is done, 2 the table, 3 another name for it or `set`, 4 `set`.
static TOUCH: LazyLock<Regex> = LazyLock::new(|| {
    with_name(
        r"(?i)\b(insert\s+into|delete\s+from|update(?:\s+only)?|from|join)\s+NAME(\s+(?:as\s+)?\w+)?(\s+set\b)?",
    )
});

/// By function, the tables it changes and those it reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tables {
    writes: HashMap<usize, IndexSet<String>>,
    reads: HashMap<usize, IndexSet<String>>,
}

struct Table {
    name: String,
    /// The file it is created in.
    path: String,
}

impl Tables {
    pub(crate) fn new(code: &Code) -> Tables {
        // Migrations are named so that they run in the right order.
        let mut files: Vec<_> =
            code.files.iter().filter(|f| !f.test && !f.path.ends_with(".down.sql")).collect();
        files.sort_by_key(|file| &file.path);
        let mut all = Vec::new();
        files.into_iter().for_each(|file| read_file(&file.path, file.lang, &file.text, &mut all));
        let mut tables = Tables::default();
        if !all.is_empty() {
            tables.find_queries(code, &all);
        }
        tables
    }

    pub(crate) fn writes(&self, function: usize) -> &IndexSet<String> {
        static NONE: LazyLock<IndexSet<String>> = LazyLock::new(IndexSet::new);
        self.writes.get(&function).unwrap_or(&NONE)
    }

    pub(crate) fn reads(&self, function: usize) -> &IndexSet<String> {
        static NONE: LazyLock<IndexSet<String>> = LazyLock::new(IndexSet::new);
        self.reads.get(&function).unwrap_or(&NONE)
    }

    /// Finds the functions whose SQL names a table.
    fn find_queries(&mut self, code: &Code, all: &[Table]) {
        for (f, symbols) in code.files.iter().zip(code.symbols_by_file()) {
            if f.test || !f.parsed || !has_query(&f.text) {
                continue;
            }
            let quoted = strings(&f.text, f.lang);
            let own: Vec<(usize, &Symbol)> = symbols.iter().map(|i| (*i, &code.symbols[*i])).collect();
            let is_function = |s: &Symbol| !s.test && !s.bodiless && s.kind != SymbolKind::Type;
            for (symbol, s) in own.iter().filter(|(_, s)| is_function(s)) {
                for (table, writes) in touched(&sql_of(s, &own, &quoted), all, &f.path) {
                    let of = if writes { &mut self.writes } else { &mut self.reads };
                    of.entry(*symbol).or_default().insert(table.to_owned());
                }
            }
        }
    }
}

/// What is in quotes in a function, or in a file outside of its functions and types.
fn sql_of(s: &Symbol, all: &[(usize, &Symbol)], quoted: &[String]) -> String {
    let is_inside = |line| all.iter().any(|(_, o)| o.kind != SymbolKind::File && o.has_line(line));
    let is_own = |line: usize| s.kind != SymbolKind::File || !is_inside(line);
    let lines = (s.start..=s.end).filter(|line| is_own(*line)).map(|line| quoted[line].as_str());
    lines.collect::<Vec<_>>().join("\n")
}

fn has_query(text: &str) -> bool {
    regex!(r"(?i)\b(select|insert|update|delete)\b").is_match(text)
}

/// The name of a table without quotes and what is in front.
fn bare(name: &str) -> String {
    name.rsplit('.').next().unwrap_or(name).replace(['"', '`', '[', ']'], "")
}

/// Spaces at the same length, so that positions stay right.
fn spaces(text: &str) -> String {
    text.bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }).collect()
}

fn without_comments(sql: &str) -> String {
    regex!(r"--.*|/\*(?s:.)*?\*/").replace_all(sql, |m: &Captures<'_>| spaces(&m[0])).into_owned()
}

/// Migration tools keep the way back in the same file: from `-- +goose Down` to the next `Up`.
fn without_way_back(sql: &str) -> String {
    let mut back = None;
    let lines = sql.split_inclusive('\n').map(|line| {
        if let Some(mark) = regex!(r"(?i)^-- \+(goose|migrate) (down|up)").captures(line) {
            let tool = mark[1].to_lowercase();
            if mark[2].eq_ignore_ascii_case("down") {
                back.get_or_insert(tool);
            } else if back.as_ref() == Some(&tool) {
                back = None;
            }
        }
        if back.is_some() { spaces(line) } else { line.to_owned() }
    });
    lines.collect()
}

/// The one of several tables with a name that is nearest to a file: projects in one repo can use the same names.
fn nearest(all: &[Table], name: &str, path: &str) -> Option<usize> {
    let common = |other: &str| other.bytes().zip(path.bytes()).take_while(|(a, b)| a == b).count();
    let named = all.iter().enumerate().filter(|(_, table)| table.name == name);
    // Of two that are as near, the first one.
    named.rev().max_by_key(|(_, table)| common(&table.path)).map(|(i, _)| i)
}

/// Brings the tables up to date with what the SQL in a file does to them.
fn read_file(path: &str, lang: &str, text: &str, all: &mut Vec<Table>) {
    let is_sql = lang == "sql";
    if !regex!(r"(?i)\b(create|alter|drop)\s+table\b").is_match(text) {
        return;
    }
    // Elsewhere, `--` can be anything.
    let sql = if is_sql { without_comments(&without_way_back(text)) } else { strings(text, lang).join("\n") };
    for statement in STATEMENT.captures_iter(&sql) {
        let name = |group: usize| statement.get(group).map(|name| bare(name.as_str()));
        let known = |name: String| nearest(all, &name, path);
        if let Some(name) = name(1) {
            let is_same = |table: &Table| table.name == name && folder(&table.path) == folder(path);
            if !all.iter().any(is_same) {
                all.push(Table { name, path: path.to_owned() });
            }
        } else if let Some((table, new)) = name(2).and_then(known).zip(name(3)) {
            all[table].name = new;
        } else if let Some(table) = name(4).and_then(known) {
            all.remove(table);
        }
    }
}

/// The tables some SQL uses, and whether it changes them.
fn touched<'a>(sql: &str, all: &'a [Table], path: &str) -> IndexSet<(&'a str, bool)> {
    if !has_query(sql) {
        return IndexSet::new();
    }
    let read = |touch: Captures<'_>| {
        let verb = touch[1].to_lowercase();
        // "update issue failed" is a message, not a query.
        let sets = touch.get(4).is_some()
            || touch.get(3).is_some_and(|m| m.as_str().trim().eq_ignore_ascii_case("set"));
        if verb.starts_with("update") && !sets {
            return None;
        }
        let table = nearest(all, &bare(&touch[2]), path)?;
        Some((all[table].name.as_str(), !matches!(verb.as_str(), "from" | "join")))
    };
    let after = |touch: &Captures<'_>| touch.get(2).map_or(sql.len(), |table| table.end());
    // What follows a table can be the next one: `from a join b`.
    let next = |touch: &Captures<'_>| TOUCH.captures_at(sql, after(touch));
    std::iter::successors(TOUCH.captures(sql), next).filter_map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_what_happens_to_tables() {
        let mut all = Vec::new();
        let first = "create table a (x int);\nCREATE TABLE IF NOT EXISTS public.\"b\" (y int); create table c (z int);";
        read_file("db/1.sql", "sql", first, &mut all);
        read_file("db/2.sql", "sql", "alter table a rename to d; -- drop table b\ndrop table c;", &mut all);
        read_file("a.go", "go", "// create table no (x int)\ne(`create table e (x int)`)", &mut all);
        let names: Vec<&str> = all.iter().map(|table| table.name.as_str()).collect();
        assert_eq!(names, ["d", "b", "e"]);
        let sql = "insert into d select * from b join e; update d failed";
        let expected = IndexSet::from([("d", true), ("b", false), ("e", false)]);
        assert_eq!(touched(sql, &all, "a.go"), expected);
        assert_eq!(touched("update public.b x set y = 1", &all, "a.go"), IndexSet::from([("b", true)]));
    }

    #[test]
    fn leaves_out_the_way_back() {
        let sql = "-- +goose Up\ncreate table a (x int);\n-- +goose Down\ndrop table a;\n-- +goose Up\ncreate table b (x int);";
        let kept = without_way_back(sql);
        assert_eq!(kept.len(), sql.len());
        assert!(kept.contains("table a") && !kept.contains("drop") && kept.contains("table b"));
    }
}
