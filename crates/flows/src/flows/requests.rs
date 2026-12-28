//! Finds the HTTP requests a project takes, and those it sends to itself.

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};

use super::finder::Finder;
use super::marks::{Hand, Sent, Word, is_method};
use super::{SentRequest, Stretch, Way, WayKind};
use crate::symbols::{Link, LinkKind};
use crate::text::{folder, has_word, last_name, pattern, regex};

pub(super) struct Request<'a> {
    pub(super) way: Way,
    /// The one that hands over the last function.
    pub(super) hand: &'a Hand,
    /// The function with the route in it.
    pub(super) table: usize,
}

/// Takes a path for all methods.
fn takes_any(called: &str) -> bool {
    matches!(called.to_ascii_lowercase().as_str(), "route" | "handle" | "handlefunc" | "all" | "any" | "path")
}

/// `GET /users`
fn whole_route(text: &str) -> Option<String> {
    regex!(r"^(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\s+(/\S*)$")
        .captures(text)
        .map(|m| format!("{} {}", &m[1], &m[2]))
}

/// A method that stands next to the path: `handle("GET", "/users", list)`
fn written_method(words: &[(usize, String)]) -> Option<String> {
    let mut texts = words.iter().map(|(_, text)| text);
    texts.find(|text| is_method(text) && text.bytes().all(|b| b.is_ascii_uppercase())).cloned()
}

/// Parts of a path, with `{}` for those that differ.
fn steps(path: &str) -> Vec<&str> {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(|s| if s.starts_with(['{', ':', '<', '*']) || s.contains("{}") { "{}" } else { s })
        .collect()
}

/// Replaces each `\0name\0`.
fn fill(text: &str, mut with: impl FnMut(&str) -> String) -> String {
    text.split('\0')
        .enumerate()
        .map(|(i, part)| if i % 2 == 1 { with(part) } else { part.to_owned() })
        .collect()
}

/// `if rt.scoped != nil { fn = h.scoped(rt.scoped) }` is not for routes that use another field.
fn is_for_others(line: &str, others: &[&str]) -> bool {
    line.contains('.') && others.iter().any(|key| has_word(line, key) && line.contains(&format!(".{key}")))
}

impl<'a> Finder<'a> {
    pub(super) fn requests(&self) -> Vec<Request<'a>> {
        let mut out = Vec::new();
        for (file, (marks, _)) in self.live_files() {
            // Several functions for one path: all but the last run before it.
            let mut groups: IndexMap<(Vec<&str>, &str), Vec<&'a Hand>> = IndexMap::new();
            for hand in &marks.hands {
                let words = hand.words.iter().map(|w| w.text.as_str()).collect();
                groups.entry((words, hand.to.as_str())).or_default().push(hand);
            }
            out.extend(groups.into_values().filter_map(|group| self.request(file, &group)));
        }
        out
    }

    fn request(&self, file: usize, group: &[&'a Hand]) -> Option<Request<'a>> {
        let hand = *group.last()?;
        let name = self.route_name(file, hand)?;
        let chain: Vec<Stretch> = group.iter().filter_map(|h| self.given(file, h)).collect();
        let last = *chain.last()?;
        let about = if last.lines.is_none() { self.about(last.function) } else { String::new() };
        let group = folder(&self.code.files[file].path).to_owned();
        let way = Way {
            kind: WayKind::Request,
            name,
            about,
            group,
            chain,
            skip: Vec::new(),
            own: vec![last.function],
            around: Vec::new(),
        };
        Some(Request { way, hand, table: self.at(file, hand.line)? })
    }

    /// `GET /users`, put together from the words next to a function. Nothing if they are no route.
    pub(super) fn route_name(&self, file: usize, hand: &Hand) -> Option<String> {
        let spelled = |w: &Word| fill(&w.text, |name| self.constant(file, name)).trim().to_owned();
        let words: Vec<(usize, String)> = hand.words.iter().map(|w| (w.at, spelled(w))).collect();
        if let Some(whole) = words.iter().find_map(|(_, text)| whole_route(text)) {
            return Some(whole);
        }
        let called = last_name(hand.to.trim_start_matches('@'));
        let (at, path) = words.iter().find(|(_, text)| text.starts_with('/'))?;
        let method = written_method(&words).or_else(|| is_method(called).then(|| called.to_uppercase()));
        if method.is_none() && !takes_any(called) {
            return None;
        }
        let method = method.map_or_else(String::new, |m| m + " ");
        Some(format!("{method}{}{path}", self.prefix(file, called, *at)))
    }

    /// What a local helper puts in front of the path:
    /// `route := func(method, path string) { mux.HandleFunc(method+" "+prefix+path) }`
    fn prefix(&self, file: usize, helper: &str, which: usize) -> String {
        let find = || {
            let text = self.code.files[file].text.as_ref();
            let head =
                pattern(&format!(r"\b{}\s*:?=\s*(?:func|function)?\s*\(([^)]*)", regex::escape(helper)))
                    .ok()?
                    .captures(text)?;
            let name = head[1]
                .split(',')
                .nth(which)?
                .trim()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()?
                .to_owned();
            let rest = &text[head.get(0)?.end()..];
            let body: String = rest.chars().take(400).skip_while(|c| *c != '{').collect();
            let before = pattern(&format!(r"(\w+)\s*\+\s*{}\b", regex::escape(&name)))
                .ok()
                .filter(|_| !name.is_empty())?
                .captures(&body)?;
            Some(self.constant(file, &before[1]))
        };
        find().unwrap_or_default()
    }

    /// The same route can be there twice, for a setup where it is switched off. One of each, by place in the list.
    pub(super) fn routes(&self, requests: &[Request<'_>]) -> Vec<usize> {
        let is_whole = |r: &Request<'_>| r.way.chain.last().is_some_and(|s| s.lines.is_none());
        let mut by_name: IndexMap<(&str, &str), usize> = IndexMap::new();
        for (i, request) in requests.iter().enumerate() {
            let known = by_name.entry((&request.way.group, &request.way.name)).or_insert(i);
            if !is_whole(&requests[*known]) && is_whole(request) {
                *known = i;
            }
        }
        by_name.into_values().collect()
    }

    pub(super) fn with_wrappers(&self, requests: &[Request<'_>], routes: &[usize]) -> Vec<Way> {
        let mut keys: HashMap<usize, HashSet<&str>> = HashMap::new();
        for request in requests {
            keys.entry(request.table).or_default().extend(request.hand.key.as_deref());
        }
        let types = self.needed_by_type();
        let ways = routes.iter().map(|i| {
            let Request { way, hand, table } = &requests[*i];
            let others: Vec<&str> =
                keys[table].iter().copied().filter(|k| Some(*k) != hand.key.as_deref()).collect();
            let chain = self
                .before(*table, hand, &others)
                .into_iter()
                .map(Stretch::whole)
                .chain(way.chain.iter().copied())
                .collect();
            let around = self.around(self.code.symbols[*table].file, hand, &types);
            Way { chain, around, ..way.clone() }
        });
        ways.collect()
    }

    /// Go: functions that get a handler and give one back run before it.
    fn wraps(&self, symbol: usize) -> bool {
        let s = &self.code.symbols[symbol];
        if self.code.files[s.file].lang != "go" {
            return false;
        }
        let lines = &self.lines[s.file];
        let head = lines[s.start..lines.len().min(s.start + 6)].join(" ");
        let head = head.split('{').next().unwrap_or_default();
        let gets_one = head.match_indices('(').any(|(at, _)| {
            let inside = head[at + 1..].split(')').next().unwrap_or_default();
            inside.contains("http.Handler") || inside.contains("func(")
        });
        gets_one && regex!(r"\)\s*http\.Handler(Func)?\s*$").is_match(head)
    }

    /// What runs before the function of a route, from the outside in. `others` are fields that belong to other routes.
    fn before(&self, table: usize, hand: &Hand, others: &[&str]) -> Vec<usize> {
        let router = hand.to.rsplit_once('.').map(|(router, _)| router);
        let router = router.and_then(|r| pattern(&format!(r"[(,]\s*{}\s*[,)]", regex::escape(r))).ok());
        let line_of = |c: &Link| self.lines[self.code.symbols[c.from].file][c.line];
        let by_helper = is_word(&hand.to);
        // Next to the route itself, only what is around it or in the helper that adds it.
        let is_near = |c: &Link| {
            c.from != table
                || c.line == hand.line
                || by_helper
                || router.as_ref().is_some_and(|r| r.is_match(line_of(c)))
        };
        let counts = |c: &&Link| {
            c.kind == LinkKind::Direct && self.wraps(c.to) && is_near(c) && !is_for_others(line_of(c), others)
        };
        let (mut out, mut seen, mut level) = (Vec::new(), HashSet::from([table]), vec![table]);
        while !level.is_empty() {
            for function in &level {
                let mut here: Vec<&Link> = self.from[*function].iter().filter(counts).collect();
                // What is wrapped later runs first. On one line, the outer call comes first.
                here.sort_by_key(|c| std::cmp::Reverse(c.line));
                out.splice(0..0, here.into_iter().map(|c| c.to));
            }
            level = self.callers(&level).filter(|f| seen.insert(*f)).collect();
        }
        out.into_iter().collect::<IndexSet<_>>().into_iter().collect()
    }

    /// Who calls these functions, except for `main`.
    fn callers(&self, functions: &[usize]) -> impl Iterator<Item = usize> {
        let calls = functions.iter().flat_map(|f| &self.into[*f]);
        calls
            .filter(|c| c.kind == LinkKind::Direct && self.code.symbols[c.from].name != "main")
            .map(|c| c.from)
    }

    /// Requests to routes of this project. `ways` are the routes.
    pub(super) fn sends(&self, requests: &[Request<'_>], ways: &[Way]) -> Vec<SentRequest> {
        let routes: Vec<Route<'_>> =
            ways.iter().enumerate().filter_map(|(way, w)| Route::new(way, w)).collect();
        let mut out = Vec::new();
        for (file, (marks, _)) in self.live_files() {
            let taken: Vec<&Hand> =
                requests.iter().filter(|r| self.code.symbols[r.table].file == file).map(|r| r.hand).collect();
            let sends = marks.sends.iter().filter(|s| !taken.iter().any(|h| is_taken_by(s, h)));
            let sent = sends.flat_map(|send| self.candidates(file, send, &routes)).collect();
            for (line, route) in most_likely(sent) {
                if let Some(from) = self.at(file, line).filter(|f| self.is_live(*f)) {
                    out.push(SentRequest { from, line, way: route.way });
                }
            }
        }
        out
    }

    /// The routes that a request can go to, for each path it can have.
    fn candidates<'r, 'w>(
        &self,
        file: usize,
        send: &Sent,
        routes: &'r [Route<'w>],
    ) -> Vec<Candidates<'r, 'w>> {
        let value = |name: &str| {
            Some(self.constant(file, name))
                .filter(|c| !c.is_empty() && is_word(name))
                .unwrap_or_else(|| "{}".to_owned())
        };
        let fitting = |path: String| {
            let path = fill(&path, value);
            let wanted = steps(&path);
            (send.line, routes.iter().filter(|r| r.fits(&send.method, &wanted)).collect())
        };
        self.paths(file, send).into_iter().map(fitting).collect()
    }

    /// What a path can be: `path := "/issues"` can stand earlier in the function.
    fn paths(&self, file: usize, Sent { line, path, .. }: &Sent) -> Vec<String> {
        let Some((name, rest)) =
            path.strip_prefix('\0').and_then(|p| p.split_once('\0')).filter(|(name, _)| is_word(name))
        else {
            return vec![path.clone()];
        };
        let Some(function) = self.at(file, *line) else { return Vec::new() };
        let before = self.lines[file][self.code.symbols[function].start..*line].join("\n");
        let set = pattern(&format!(r#"\b{name}\s*:?=\s*["'`](/[^"'`]*)"#)).ok();
        set.iter().flat_map(|set| set.captures_iter(&before)).map(|m| format!("{}{rest}", &m[1])).collect()
    }
}

fn is_word(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// `app.get("/users", show)` looks like it sends a request, but takes one.
fn is_taken_by(sent: &Sent, hand: &Hand) -> bool {
    hand.words.iter().any(|w| w.text == sent.path) && (sent.line..=sent.line + 3).contains(&hand.line)
}

/// The line of a request that is sent, and the routes it can go to.
type Candidates<'r, 'w> = (usize, Vec<&'r Route<'w>>);

/// Picks one route for each request of a file. A client mostly talks to one group of routes.
fn most_likely<'r, 'w>(sent: Vec<Candidates<'r, 'w>>) -> Vec<(usize, &'r Route<'w>)> {
    let mut votes: HashMap<&str, usize> = HashMap::new();
    for route in sent.iter().flat_map(|(_, fits)| fits) {
        *votes.entry(route.group).or_default() += 1;
    }
    let best = |(line, fits): Candidates<'r, 'w>| {
        let best = fits.into_iter().min_by_key(|r| (std::cmp::Reverse(votes[r.group]), r.path.len()))?;
        Some((line, best))
    };
    sent.into_iter().filter_map(best).collect()
}

/// A request that is taken.
struct Route<'w> {
    way: usize,
    group: &'w str,
    method: &'w str,
    path: Vec<&'w str>,
}

impl<'w> Route<'w> {
    fn new(way: usize, w: &'w Way) -> Option<Self> {
        let at = w.name.find('/')?;
        Some(Self { way, group: &w.group, method: w.name.split(' ').next()?, path: steps(&w.name[at..]) })
    }

    /// The client may not know what is in front.
    fn fits(&self, method: &str, wanted: &[&str]) -> bool {
        self.method == method && !wanted.is_empty() && self.path.ends_with(wanted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_paths_by_their_steps() {
        assert_eq!(steps("/api/users/{id}?x=1"), ["api", "users", "{}"]);
        assert_eq!(steps("/a/:id/b-{}"), ["a", "{}", "{}"]);
        assert_eq!(fill("/a/\0id\0/b", |name| name.to_uppercase()), "/a/ID/b");
    }
}
