//! Functions with their code, and in it the code of those they call. See decision 61.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

pub use code_flows::{Code, LinkKind, Symbol};
use code_flows::{Hit, Link, SymbolKind};

/// Longer functions show only the lines that lead on, until the user wants to see the others.
const LONG: usize = 60;
/// So many places are shown, the nearest first.
pub const NEAREST: usize = 12;

/// A place in the code of a function that leads to another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// From 0, in the file.
    pub line: usize,
    /// The bytes of the name in this line.
    pub name: Range<usize>,
    /// Several when it isn't clear before it runs.
    pub to: Vec<usize>,
    /// The least certain one.
    pub kind: LinkKind,
}

/// A function in a trace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    /// By its place in [`Code::symbols`].
    pub symbol: usize,
    /// Lines that have what was looked for.
    pub marks: BTreeSet<usize>,
    /// Lines on the way to that. With them, all others are left out at first.
    leads: Option<BTreeSet<usize>>,
    /// The calls that are open, by their line and what they lead to.
    pub open: BTreeMap<Call, Node>,
    /// Whether all lines are shown.
    pub is_whole: bool,
}

/// A line, and the function that is called there.
pub type Call = (usize, usize);

/// What a function shows from top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line(usize),
    /// Lines that are left out.
    More(Range<usize>),
}

/// What a search in the code around a function came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub roots: Vec<Node>,
    /// How many places there are, also those that aren't shown.
    pub places: usize,
}

impl Node {
    pub fn new(symbol: usize) -> Node {
        Node { symbol, ..Node::default() }
    }

    /// The function at the end of these calls.
    pub fn at(&mut self, way: &[Call]) -> Option<&mut Node> {
        way.iter().try_fold(self, |node, call| node.open.get_mut(call))
    }

    /// Opens what a place leads to, or closes it.
    pub fn toggle(&mut self, site: &Site) {
        let calls: Vec<Call> = site.to.iter().map(|to| (site.line, *to)).collect();
        if calls.iter().any(|call| self.open.contains_key(call)) {
            calls.iter().for_each(|call| {
                self.open.remove(call);
            });
        } else {
            self.open.extend(calls.into_iter().map(|call| (call, Node::new(call.1))));
        }
    }

    /// The same for a single function, wherever it is called from here.
    pub fn switch(&mut self, call: Call) {
        let open: Vec<Call> = self.open.keys().filter(|(_, to)| *to == call.1).copied().collect();
        open.iter().for_each(|call| drop(self.open.remove(call)));
        if open.is_empty() {
            self.open.insert(call, Node::new(call.1));
        }
    }

    /// Whether it only shows what leads to something that was looked for.
    pub fn is_on_way(&self) -> bool {
        self.leads.is_some() && !self.is_whole
    }

    /// Opens the calls of a way, and returns the function where it ends.
    fn follow(&mut self, code: &Code, way: &[Link]) -> &mut Node {
        way.iter().fold(self, |node, link| {
            let call = (place_of(code, link), link.to);
            node.open.entry(call).or_insert_with(|| Node::new(link.to))
        })
    }

    /// Whether it is too long to be shown in full at once.
    fn is_long(&self, code: &Code) -> bool {
        let symbol = &code.symbols[self.symbol];
        symbol.end - symbol.start >= LONG
    }

    /// The lines to show. A long function shows where it leads on, and one that was found only what matters.
    pub fn rows(&self, code: &Code) -> Vec<Row> {
        let symbol = &code.symbols[self.symbol];
        let all = symbol.start..symbol.end + 1;
        if self.is_whole || self.leads.is_none() && !self.is_long(code) {
            return all.map(Row::Line).collect();
        }
        let mut shown = BTreeSet::from([symbol.start]);
        shown.extend(self.marks.iter().chain(self.open.keys().map(|(line, _)| line)));
        match &self.leads {
            Some(leads) => shown.extend(leads),
            None => shown.extend(sites(code, self.symbol).iter().map(|site| site.line)),
        }
        let (mut rows, mut next) = (Vec::new(), all.start);
        for line in shown.into_iter().chain([all.end]) {
            match line - next {
                0 => {}
                // The words for a single one would take as much room.
                1 => rows.push(Row::Line(next)),
                _ => rows.push(Row::More(next..line)),
            }
            rows.extend((line < all.end).then_some(Row::Line(line)));
            next = line + 1;
        }
        rows
    }

    /// The same in the code as it is by now, without what is gone.
    pub fn again(&self, before: &Code, now: &Code) -> Option<Node> {
        let symbol = now.find(&before.key(self.symbol))?;
        let sites = sites(now, symbol);
        let mut again = Node { is_whole: self.is_whole, ..Node::new(symbol) };
        for ((line, _), node) in &self.open {
            let Some(node) = node.again(before, now) else { continue };
            let within = line - before.symbols[self.symbol].start + now.symbols[symbol].start;
            let same = sites.iter().filter(|site| site.to.contains(&node.symbol));
            let nearest = same.min_by_key(|site| site.line.abs_diff(within));
            again.open.extend(nearest.map(|site| ((site.line, node.symbol), node)));
        }
        Some(again)
    }
}

/// Everything that a function leads to and that has this text in its code or name, in one tree.
pub fn down(code: &Code, start: usize, text: &str) -> Found {
    let hits = code.down(start, text);
    let mut root = Node::new(start);
    for hit in hits.iter().take(NEAREST) {
        let end = root.follow(code, &hit.way);
        end.marks.extend(marks(code, hit));
    }
    lead_on(&mut root);
    Found { places: hits.len(), roots: if hits.is_empty() { Vec::new() } else { vec![root] } }
}

/// The same for what leads to a function. Without a text, it is everything where that begins.
pub fn up(code: &Code, start: usize, text: &str) -> Found {
    let hits = if text.trim().is_empty() { code.starts(start) } else { code.up(start, text) };
    let root = |hit: &Hit| {
        let mut root = Node { marks: marks(code, hit), ..Node::new(hit.symbol) };
        root.follow(code, &hit.way);
        lead_on(&mut root);
        root
    };
    Found { places: hits.len(), roots: hits.iter().take(NEAREST).map(root).collect() }
}

/// The lines with what was looked for, or the first one when it is only in the name. None without a text.
fn marks(code: &Code, hit: &Hit) -> BTreeSet<usize> {
    if hit.lines.is_empty() {
        BTreeSet::from([code.symbols[hit.symbol].start])
    } else {
        hit.lines.iter().copied().collect()
    }
}

/// Has the functions on a way show only what leads on.
fn lead_on(node: &mut Node) {
    node.leads = Some(node.open.keys().map(|(line, _)| *line).collect());
    node.open.values_mut().for_each(lead_on);
}

/// Where a function leads to others, in the order of the code.
pub fn sites(code: &Code, symbol: usize) -> Vec<Site> {
    let mut sites: Vec<Site> = Vec::new();
    for link in code.calls(symbol).iter().filter(|link| link.to != symbol) {
        let Some((line, name)) = written(code, link) else { continue };
        match sites.iter_mut().find(|site| (site.line, &site.name) == (line, &name)) {
            Some(site) => {
                site.to.push(link.to);
                site.kind = site.kind.max(link.kind);
            }
            None => sites.push(Site { line, name, to: vec![link.to], kind: link.kind }),
        }
    }
    sites.sort_by_key(|site| (site.line, site.name.start));
    // Each byte can only lead to one place.
    sites.dedup_by(|next, site| next.line == site.line && next.name.start < site.name.end);
    sites
}

/// The line with the name of what is called, or where the call begins when it goes by another name.
fn place_of(code: &Code, link: &Link) -> usize {
    written(code, link).map_or(link.line, |(line, _)| line)
}

/// Where the name of what is called is written. A call can go over several lines.
fn written(code: &Code, link: &Link) -> Option<(usize, Range<usize>)> {
    let (from, to) = (&code.symbols[link.from], &code.symbols[link.to]);
    let is_made = ["__init__", "constructor"].contains(&to.name.as_str());
    let name = to.owner.as_ref().filter(|_| is_made).unwrap_or(&to.name);
    let lines = code.files[from.file].text.split('\n').enumerate();
    let lines = lines.skip(link.line).take((from.end + 1).saturating_sub(link.line));
    let find = |is_call| lines.clone().find_map(|(at, line)| Some((at, word(line, name, is_call)?)));
    // In `let order = shop.order();`, the second one leads there.
    let called = if link.kind == LinkKind::Value { None } else { find(true) };
    called.or_else(|| find(false))
}

/// Where a name stands in a line, not only as a part of a longer one. For a call, with what it is given behind it.
fn word(line: &str, name: &str, is_call: bool) -> Option<Range<usize>> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut found = line.match_indices(name).map(|(at, name)| at..at + name.len());
    found.find(|at| {
        let rest = &line[at.end..];
        let is_given = rest.starts_with(['(', '<']) || rest.starts_with("::<");
        !line[..at.start].ends_with(is_name) && !rest.starts_with(is_name) && (is_given || !is_call)
    })
}

/// Functions with this text in their name, the shortest first, and lines of functions that have it in their code.
pub fn search(code: &Code, text: &str) -> (Vec<usize>, Vec<(usize, usize)>) {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return Default::default();
    }
    let functions = code.symbols.iter().enumerate();
    let functions = functions.filter(|(at, s)| s.kind == SymbolKind::Function && !code.is_test(*at));
    let mut by_file: Vec<Vec<(usize, &Symbol)>> = vec![Vec::new(); code.files.len()];
    functions.for_each(|(at, symbol)| by_file[symbol.file].push((at, symbol)));
    let is_named = |symbol: &Symbol| symbol.label().to_lowercase().contains(&text);
    let named = by_file.iter().flatten().filter(|(_, symbol)| is_named(symbol));
    let mut named: Vec<usize> = named.map(|(at, _)| *at).collect();
    named.sort_by_key(|at| code.symbols[*at].name.len());
    let places = by_file.iter().zip(&code.files).flat_map(|(own, file)| {
        let lines = file.text.split('\n').enumerate();
        let found = lines.filter(|(_, line)| !own.is_empty() && line.to_lowercase().contains(&text));
        found.filter_map(|(at, _)| {
            let around = own.iter().find(|(_, symbol)| (symbol.start..=symbol.end).contains(&at))?;
            Some((around.0, at))
        })
    });
    (named, places.collect())
}

#[cfg(test)]
mod tests {
    use code_flows::Source;

    use super::*;

    fn read(text: &str) -> Code {
        Code::read(vec![Source { path: "a.go".into(), text: text.into() }])
    }

    const SHOP: &str = "package a\n\nfunc main() {\n\tlog()\n\tlog()\n\tbuy()\n}\n\nfunc buy() {\n\tlog(\n\t\tcheck(save()))\n\trest()\n\trest()\n}\n\nfunc save() {\n\texec(\"INSERT a\")\n\tx()\n\tx()\n\texec(\"INSERT b\")\n}\n\nfunc log() {}\nfunc check() {}\n";

    fn at(code: &Code, name: &str) -> usize {
        code.symbols.iter().position(|symbol| symbol.name == name).unwrap()
    }

    /// What is shown from top to bottom, with lines from 1.
    fn shown(code: &Code, node: &Node) -> Vec<String> {
        let mut all = Vec::new();
        for row in node.rows(code) {
            match row {
                Row::More(lines) => all.push(format!("{} more", lines.len())),
                Row::Line(line) => {
                    all.push((line + 1).to_string());
                    let open = node.open.iter().filter(|((at, _), _)| *at == line);
                    open.for_each(|(_, node)| {
                        all.extend(shown(code, node).iter().map(|row| format!("> {row}")))
                    });
                }
            }
        }
        all
    }

    #[test]
    fn calls_are_found_where_their_name_is_written() {
        let code = read(SHOP);
        let found: Vec<_> =
            sites(&code, at(&code, "buy")).into_iter().map(|site| (site.line, site.name)).collect();
        // Also in another line than the one the whole call begins in.
        assert_eq!(found, [(9, 1..4), (10, 2..7), (10, 8..12)]);
        // A variable with the same name isn't the call.
        let same = read("package a\n\nfunc a() {\n\tb := b()\n\tuse(b)\n}\n\nfunc b() int {}\n");
        let found = sites(&same, at(&same, "a"));
        assert_eq!((found.len(), found[0].line, &found[0].name), (1, 3, &(6..7)));
        let mut node = Node::new(at(&code, "main"));
        let site = &sites(&code, node.symbol)[2];
        node.toggle(site);
        assert_eq!(shown(&code, &node)[3..6], ["6", "> 9", "> 10"]);
        node.toggle(site);
        assert_eq!(shown(&code, &node), ["3", "4", "5", "6", "7"]);
    }

    #[test]
    fn a_function_is_open_once_when_it_is_next_to_the_one_that_calls_it() {
        let code = read(SHOP);
        let mut node = Node::new(at(&code, "main"));
        let log = at(&code, "log");
        node.switch((3, log));
        assert_eq!(node.open.keys().collect::<Vec<_>>(), [&(3, log)]);
        // From another line, it is the same one.
        node.switch((4, log));
        assert!(node.open.is_empty());
        assert!(!node.is_on_way());
        let mut way = down(&code, node.symbol, "insert").roots.remove(0);
        assert!(way.is_on_way());
        way.is_whole = true;
        assert!(!way.is_on_way(), "then it shows all it calls");
    }

    #[test]
    fn a_way_shows_only_what_leads_on() {
        let code = read(SHOP);
        let found = down(&code, at(&code, "main"), "insert");
        assert_eq!((found.places, found.roots.len()), (1, 1));
        let way =
            ["3", "2 more", "6", "> 9", "> 10", "> 11", "> > 16", "> > 17", "> > 2 more", "> > 20", "> > 21"];
        assert_eq!(shown(&code, &found.roots[0]), [&way[..], &["> 3 more", "7"]].concat());
        assert_eq!(found.roots[0].marks.len(), 0);

        let begins = up(&code, at(&code, "save"), " ");
        assert_eq!(begins.places, 1);
        let shown = shown(&code, &begins.roots[0]);
        assert_eq!(shown.last().map(String::as_str), Some("7"));
        assert!(shown.contains(&"> > 5 more".into()), "{shown:?}");
        assert_eq!(up(&code, at(&code, "save"), "nowhere"), Found::default());
    }

    #[test]
    fn a_trace_stays_when_the_code_around_it_changes() {
        let before = read(SHOP);
        let mut node = Node::new(at(&before, "main"));
        for name in [0, 2] {
            let site = sites(&before, node.symbol)[name].clone();
            node.toggle(&site);
        }
        let now = read(
            &SHOP
                .replace("package a\n", "package a\n\nfunc first() {}\n")
                .replace("\tlog()\n\tbuy()", "\tbuy()"),
        );
        let again = node.again(&before, &now).unwrap();
        let open: Vec<_> = again.open.keys().map(|(line, to)| (*line, &*now.symbols[*to].name)).collect();
        assert_eq!(open, [(5, "log"), (6, "buy")]);
        assert_eq!(node.again(&before, &read("package a\n")), None);
        let without = read(&SHOP.replace("func log() {}", ""));
        assert_eq!(node.again(&before, &without).unwrap().open.len(), 1);
    }

    #[test]
    fn a_long_function_shows_where_it_leads_on() {
        let code = read(&SHOP.replace("\tbuy()\n", &format!("{}\tbuy()\n", "\tx = 1\n".repeat(LONG))));
        let mut node = Node::new(at(&code, "main"));
        assert_eq!(shown(&code, &node), ["3", "4", "5", "60 more", "66", "67"]);
        node.is_whole = true;
        assert_eq!(shown(&code, &node).len(), LONG + 5);
    }

    #[test]
    fn a_search_finds_functions_and_lines_in_them() {
        let code = read(SHOP);
        let (functions, lines) = search(&code, "SAVE");
        assert_eq!((functions, lines.len()), (vec![at(&code, "save")], 2));
        assert_eq!(search(&code, "insert").1, [(at(&code, "save"), 16), (at(&code, "save"), 19)]);
        assert_eq!(search(&code, " "), (vec![], vec![]));
    }
}
