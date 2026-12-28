//! The Map tab: which part of the code it shows, and what of it stands out.

use std::collections::HashSet;

use anyhow::Result;
use rune::TextEdit;
use sidestack_core::calls::{Flow, Way};
use sidestack_core::describe::flows::ways_with;
use sidestack_core::map::{Map, Picture, Scope};
use sidestack_core::trace::{self, Call, Found, Node, Site};

use super::page::Answer;
use super::river::RiverPage;
use super::{App, News};

/// What there is to see of the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lens {
    #[default]
    Parts,
    /// Where work piles up.
    Hotspots,
    /// What happens on a request or command.
    Flows,
    /// What leads to a function and what it leads to, with the code.
    Trace,
}

#[derive(Default)]
pub struct MapPage {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    /// `None` until the code was read, or why it can't be.
    pub read: Option<Result<Map, String>>,
    pub scope: Scope,
    /// What there is to see of it.
    pub picture: Picture,
    pub lens: Lens,
    /// Whether a flow or a trace is written as a list, and not drawn.
    pub is_list: bool,
    /// Whether a flow goes from file to file, and not from one part of [`MapPage::picture`] to the next. The same for
    /// all of them in [`MapPage::whole`].
    pub is_by_file: bool,
    /// The box that the pointer is on.
    pub pointed: Option<Scope>,
    /// What is typed to find something to start with, and what that finds.
    pub search: TextEdit,
    pub results: Results,
    /// `None` while the user has yet to choose one.
    pub flow: Option<FlowPage>,
    /// The same for a function.
    pub trace: Option<TracePage>,
    /// What a trace is chosen from: all requests, commands and programs with what they lead to. Empty when there are
    /// none, or when only a part of the project is shown.
    pub whole: RiverPage,
    /// Whether each function has a box in a trace from end to end, and not each file.
    pub is_by_function: bool,
}

/// What the text typed is in. The ways and functions go by their places.
#[derive(Default)]
pub struct Results {
    pub ways: Vec<usize>,
    pub functions: Vec<usize>,
    /// Lines, with the function around them.
    pub lines: Vec<(usize, usize)>,
}

pub struct FlowPage {
    pub way: Way,
    pub flow: Flow,
    /// The parts that its steps visit: out of those in [`MapPage::picture`], or files.
    pub picture: Picture,
    /// By step, what its function says about itself, and the name of the file it is in.
    pub about: Vec<String>,
    pub files: Vec<String>,
    /// So many steps are shown, if it has that many.
    pub shown: usize,
    /// Whether it also has what only happens after an error.
    pub errors: bool,
    /// The step that the pointer is on, or all in the file that it is on.
    pub pointed: Vec<usize>,
    /// Whether the files in the drawing are open at first, and those that aren't like that. Each goes by a name that stays
    /// the same when the code changes.
    pub are_open: bool,
    turned: HashSet<String>,
}

impl FlowPage {
    /// Steps of a long flow that are shown at first, and with each click for more.
    const STEPS: usize = 40;
    const MORE: usize = 100;

    fn new(way: Way) -> FlowPage {
        let (flow, picture, about, files) = Default::default();
        let (pointed, turned) = Default::default();
        let (errors, are_open) = (false, false);
        FlowPage { way, flow, picture, about, files, shown: Self::STEPS, errors, pointed, are_open, turned }
    }

    /// How many steps a click for more adds, and how many aren't shown yet.
    pub fn more(&self) -> (usize, usize) {
        let left = self.flow.steps.len().saturating_sub(self.shown);
        (left.min(Self::MORE), left)
    }

    pub fn show_more(&mut self) {
        self.shown += Self::MORE;
    }

    pub fn is_open(&self, file: &str) -> bool {
        self.are_open != self.turned.contains(file)
    }

    /// Opens a file or closes it.
    pub fn turn(&mut self, file: &str) {
        if !self.turned.remove(file) {
            self.turned.insert(file.to_owned());
        }
    }

    pub fn turn_all(&mut self) {
        self.are_open = !self.are_open;
        self.turned.clear();
    }

    /// Whether a step leads to one that is pointed at, or is called by it. All are, while none is.
    pub fn is_near(&self, step: usize) -> bool {
        self.pointed.is_empty() || self.pointed.iter().any(|pointed| self.is_near_to(*pointed, step))
    }

    fn is_near_to(&self, pointed: usize, step: usize) -> bool {
        let from = |step: usize| self.flow.steps.get(step).and_then(|step| step.from);
        from(step) == Some(pointed)
            || std::iter::successors(Some(pointed), |step| from(*step)).any(|at| at == step)
    }

    pub fn point(&mut self, steps: &[usize], is_on: bool) {
        // Another one may have come first.
        if is_on {
            self.pointed = steps.to_vec();
        } else if self.pointed == steps {
            self.pointed.clear();
        }
    }
}

/// Which functions a trace is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// One, with everything from where it begins to what it does in the end.
    #[default]
    Through,
    /// One, with those next to it.
    Around,
    /// What it leads to.
    Down,
    /// What leads to it.
    Up,
}

pub struct TracePage {
    /// By its place in the code.
    pub start: usize,
    pub direction: Direction,
    /// What is looked for along the calls.
    pub text: TextEdit,
    pub found: Found,
    pub river: RiverPage,
    /// Where it started before, for the way back.
    pub past: Vec<usize>,
}

impl TracePage {
    fn new(start: usize, direction: Direction, past: Vec<usize>) -> TracePage {
        let found = Found { roots: vec![Node::new(start)], places: 0 };
        TracePage { start, direction, text: TextEdit::default(), found, river: RiverPage::default(), past }
    }

    fn look(&mut self, map: &Map, is_by_function: bool) {
        let code = &map.calls.code;
        if self.direction == Direction::Through {
            self.river.take(map, self.start, is_by_function);
        }
        self.found = match self.direction {
            Direction::Through | Direction::Around => {
                Found { roots: vec![Node::new(self.shown())], places: 0 }
            }
            Direction::Down => trace::down(code, self.start, &self.text.text),
            Direction::Up => trace::up(code, self.start, &self.text.text),
        };
    }

    /// How to look at the next function. What was looked for only makes sense for this one.
    fn next(&self) -> Direction {
        if self.direction == Direction::Around { Direction::Around } else { Direction::Through }
    }

    /// The function whose code is shown below the picture: of the box that is chosen, if it is only one.
    fn shown(&self) -> usize {
        let chosen = self.river.chosen().filter(|_| self.direction == Direction::Through);
        chosen.and_then(|stop| stop.function()).unwrap_or(self.start)
    }

    /// The same in the code as it is by now. `None` when the function is gone.
    fn again(mut self, before: &Map, now: &Map, is_by_function: bool) -> Option<TracePage> {
        let (old, new) = (&before.calls.code, &now.calls.code);
        let place = |symbol: usize| new.find(&old.key(symbol));
        let start = place(self.start)?;
        self.river.take(now, start, is_by_function);
        let roots = self.found.roots.iter().filter_map(|root| root.again(old, new)).collect();
        Some(TracePage {
            start,
            found: Found { roots, ..self.found },
            past: self.past.into_iter().filter_map(place).collect(),
            ..self
        })
    }
}

impl MapPage {
    fn map(&self) -> Option<&Map> {
        self.read.as_ref()?.as_ref().ok()
    }

    pub fn show(&mut self, scope: Scope) {
        if let Some(Ok(map)) = &self.read {
            // It may be gone since the code was read last.
            self.scope = map.page_of(scope);
            self.picture = map.picture(&self.scope);
            self.pointed = None;
            self.follow_again();
            self.gather();
        }
    }

    /// Puts all requests, commands and programs in one picture.
    fn gather(&mut self) {
        match &self.read {
            Some(Ok(map)) if self.scope == Scope::All => {
                self.whole.take_whole(map, (!self.is_by_file).then_some(&self.picture));
            }
            _ => self.whole = RiverPage::default(),
        }
    }

    /// A name for what is shown that nothing else has.
    pub fn key(&self) -> String {
        let scope = self.scope.key();
        match (self.lens, &self.flow, &self.trace) {
            (Lens::Flows, Some(FlowPage { way, .. }), _) => format!("{scope}/{}/{}", way.group, way.name),
            (Lens::Trace, _, Some(trace)) => format!("trace/{}", trace.start),
            _ => scope,
        }
    }

    pub fn point(&mut self, scope: &Scope, is_on: bool) {
        // Another box may have come first.
        if is_on || self.pointed.as_ref() == Some(scope) {
            self.pointed = is_on.then(|| scope.clone());
        }
    }

    /// Finds what has the text typed.
    pub fn look(&mut self) {
        let Some(Ok(map)) = &self.read else { return };
        let (functions, lines) = trace::search(&map.calls.code, &self.search.text);
        self.results = Results { ways: ways_with(&map.calls, &self.search.text), functions, lines };
    }

    /// Follows a request, command or program, by its place in the list.
    pub fn follow(&mut self, way: usize) {
        self.lens = Lens::Flows;
        self.follow_way(|map| map.calls.flows.ways.get(way).cloned());
    }

    /// Starts at any function: a flow or a trace, whatever is shown.
    pub fn start_at(&mut self, function: usize) {
        if self.lens == Lens::Trace {
            let (direction, past) = self.trace.take().map_or_else(Default::default, |trace| {
                (trace.next(), [trace.past, vec![trace.start]].concat())
            });
            self.trace = Some(TracePage::new(function, direction, past));
            self.change_trace(|_| {});
        } else {
            self.follow_way(|map| Some(Way::from(&map.calls.code, function)));
        }
    }

    pub fn trace(&mut self, function: usize) {
        self.lens = Lens::Trace;
        self.start_at(function);
    }

    fn follow_way(&mut self, way: impl FnOnce(&Map) -> Option<Way>) {
        if let Some(way) = self.map().and_then(way) {
            self.flow = Some(FlowPage::new(way));
            self.follow_again();
        }
    }

    /// Follows the same way once more, because something about it is different.
    fn follow_again(&mut self) {
        if let (Some(Ok(map)), Some(page)) = (&self.read, &mut self.flow) {
            let parts = (!self.is_by_file).then_some(&self.picture);
            (page.flow, page.picture) = map.follow(&page.way, parts, page.errors);
            page.files = map.file_names(&map.calls.files_of(&page.flow));
            page.pointed.clear();
            page.about = page.flow.steps.iter().map(|step| map.calls.code.about(step.function)).collect();
        }
    }

    pub fn go_by_file(&mut self, is_by_file: bool) {
        self.is_by_file = is_by_file;
        self.follow_again();
        self.whole = RiverPage::default();
        self.gather();
    }

    pub fn toggle_errors(&mut self) {
        if let Some(page) = &mut self.flow {
            page.errors = !page.errors;
        }
        self.follow_again();
    }

    /// Changes what is looked for in a trace.
    pub fn change_trace(&mut self, change: impl FnOnce(&mut TracePage)) {
        if let (Some(Ok(map)), Some(trace)) = (&self.read, &mut self.trace) {
            change(trace);
            trace.look(map, self.is_by_function);
        }
    }

    /// The picture that is shown: of the function traced, or else of the whole project.
    pub fn river(&mut self) -> &mut RiverPage {
        self.trace.as_mut().map_or(&mut self.whole, |trace| &mut trace.river)
    }

    /// Marks what is on the way through a box, and shows what is behind it.
    pub fn choose(&mut self, stop: Option<&str>) {
        self.river().choose(stop);
        self.change_trace(|_| {});
    }

    /// Has a box for each function on the way, or for each file.
    pub fn trace_by_function(&mut self, is_by_function: bool) {
        self.is_by_function = is_by_function;
        self.change_trace(|trace| trace.river = RiverPage::default());
    }

    /// Changes a function in a trace. `way` are the calls that lead there from the root with this place.
    pub fn change_node(&mut self, root: usize, way: &[Call], change: impl FnOnce(&mut Node)) {
        let root = self.trace.as_mut().and_then(|trace| trace.found.roots.get_mut(root));
        if let Some(node) = root.and_then(|root| root.at(way)) {
            change(node);
        }
    }

    /// Starts where the function shown is called, with that call opened.
    pub fn trace_caller(&mut self, caller: usize) {
        let Some(callee) = self.trace.as_ref().map(|trace| trace.start) else { return };
        self.start_at(caller);
        let sites = self.map().map(|map| trace::sites(&map.calls.code, caller));
        let site = sites.into_iter().flatten().find(|site: &Site| site.to.contains(&callee));
        if let Some(site) = site {
            self.change_node(0, &[], |node| node.toggle(&site));
        }
    }

    /// Goes to where the trace started before.
    pub fn trace_back(&mut self) {
        self.trace = self.trace.take().and_then(|mut trace| {
            let (start, direction) = (trace.past.pop()?, trace.next());
            Some(TracePage::new(start, direction, trace.past))
        });
        self.change_trace(|_| {});
    }

    fn take(&mut self, read: Result<Map, String>) {
        let before = self.read.replace(read);
        let pointed = self.pointed.take();
        if let (Some(Ok(before)), Some(Ok(now))) = (&before, &self.read) {
            let way = |page: FlowPage| {
                Some(FlowPage { way: now.calls.again(&page.way, &before.calls.code)?, ..page })
            };
            self.flow = self.flow.take().and_then(way);
            let is_by_function = self.is_by_function;
            self.trace = self.trace.take().and_then(|trace| trace.again(before, now, is_by_function));
        }
        self.show(self.scope.clone());
        self.look();
        self.pointed = pointed;
    }
}

impl App {
    /// Reads how the code of the project shown is divided. Until that is done, the page stays as it is.
    pub(super) fn read_map(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.insights.get_or_insert_default().map.request = request;
        self.background("read the code", move || {
            Some(News::Answered(Answer::Map { request, read: sidestack.map(&facts).map(Box::new) }))
        });
    }

    pub(super) fn take_map(&mut self, request: u32, read: Result<Box<Map>>) {
        if let Some(page) = self.insights.as_mut().filter(|page| page.map.request == request) {
            page.map.take(read.map(|read| *read).map_err(|e| format!("{e:#}")));
        }
    }

    /// Changes what the Map tab shows.
    pub fn change_map(&mut self, change: impl FnOnce(&mut MapPage)) {
        if let Some(page) = &mut self.insights {
            change(&mut page.map);
        }
    }
}
