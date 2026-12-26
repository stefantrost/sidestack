//! Follows a way through the code, step by step.

use std::collections::{HashMap, HashSet};

use indexmap::IndexSet;

use super::{Call, Flows, Stretch, Way, within};
use crate::code::Code;
use crate::symbols::LinkKind;

/// All that can happen on a way, in the order of the code. One run may skip steps or repeat them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    /// The first one is where it starts.
    pub steps: Vec<Step>,
    /// How many calls and touches were left out because they only happen after an error.
    pub left_out: usize,
}

/// A visit to one part of the code: the function it starts with, and all that happens before the way leads on or back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub function: usize,
    /// The part, as the caller numbered them.
    pub part: usize,
    /// Place in [`Flow::steps`] of the step that leads here.
    pub from: Option<usize>,
    /// The kind of call that leads here.
    pub kind: LinkKind,
    /// In how many places it is called from there.
    pub times: usize,
    /// Place in [`Flow::steps`] where it was shown in full before.
    pub same: Option<usize>,
    /// Functions it runs through without leaving the part.
    pub inner: Vec<Inner>,
    /// Tables it changes.
    pub writes: IndexSet<String>,
    /// Tables it reads.
    pub reads: IndexSet<String>,
    /// Requests it sends to this same project, as places in [`Flows::ways`].
    pub sends: IndexSet<usize>,
    /// Files, databases, the network and other programs it uses, as places in [`Flows::outside`].
    pub outside: IndexSet<usize>,
}

/// A function inside of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inner {
    pub function: usize,
    /// How many calls it is away from the start of the step.
    pub depth: usize,
}

/// A step while it is being put together, with places in the order it was found.
struct Draft {
    step: Step,
    next: Vec<usize>,
    /// Functions already seen in this step.
    known: HashSet<usize>,
}

/// A function to go to, and which part of the chain comes next there.
#[derive(Clone, Copy)]
struct Go<'w> {
    function: usize,
    kind: LinkKind,
    lines: Option<(usize, usize)>,
    rest: &'w [Stretch],
}

impl<'w> Go<'w> {
    fn to(function: usize, kind: LinkKind) -> Go<'w> {
        Go { function, kind, lines: None, rest: &[] }
    }

    fn along(chain: &'w [Stretch]) -> Option<Go<'w>> {
        let (Stretch { function, lines }, rest) = chain.split_first()?;
        Some(Go { function: *function, kind: LinkKind::Direct, lines: *lines, rest })
    }
}

/// A function whose calls are being followed.
struct Frame<'w> {
    step: usize,
    depth: usize,
    /// In reverse, so that the next one can be taken from the end.
    open: Vec<Go<'w>>,
}

struct Walk<'w> {
    code: &'w Code,
    flows: &'w Flows,
    way: &'w Way,
    parts: &'w [usize],
    errors: bool,
    steps: Vec<Draft>,
    /// By function, the step that shows it in full.
    first: HashMap<usize, usize>,
    left_out: usize,
}

impl Flows {
    /// Follows all calls from a way in. `parts` says for each symbol which part of the code it is in, by any numbers:
    /// a step is a visit to one of them. With `errors`, also calls that only happen after something went wrong.
    pub fn follow(&self, code: &Code, way: &Way, parts: &[usize], errors: bool) -> Flow {
        let Some(go) = Go::along(&way.chain) else { return Flow::default() };
        let (steps, first) = (Vec::new(), HashMap::new());
        let mut walk = Walk { code, flows: self, way, parts, errors, steps, first, left_out: 0 };
        walk.begin(go.function, LinkKind::Direct, None);
        let mut frames = vec![walk.run(0, 0, go)];
        // With a list of its own: calls can go deeper than the stack of a thread allows.
        while let Some(frame) = frames.last_mut() {
            let (step, depth) = (frame.step, frame.depth);
            match frame.open.pop() {
                Some(go) => frames.extend(walk.go(step, depth, go)),
                None => {
                    frames.pop();
                }
            }
        }
        walk.finish()
    }
}

impl<'w> Walk<'w> {
    fn begin(&mut self, function: usize, kind: LinkKind, from: Option<usize>) -> usize {
        let place = self.steps.len();
        let same = self.first.get(&function).copied();
        self.first.entry(function).or_insert(place);
        let step = Step {
            function,
            part: self.parts[function],
            from,
            kind,
            times: 1,
            same,
            inner: Vec::new(),
            writes: IndexSet::new(),
            reads: IndexSet::new(),
            sends: IndexSet::new(),
            outside: IndexSet::new(),
        };
        self.steps.push(Draft { step, next: Vec::new(), known: HashSet::from([function]) });
        place
    }

    /// Whether the way doesn't come through this line.
    fn passes(&self, go: &Go<'w>, line: usize) -> bool {
        go.lines.is_some_and(|lines| !within(line, lines))
            || self.way.skip.iter().any(|stretch| stretch.has_line(go.function, line))
    }

    /// Adds what a function does itself to a step, and says where to go from there.
    fn run(&mut self, step: usize, depth: usize, go: Go<'w>) -> Frame<'w> {
        self.reach_out(step, &go);
        let mut open = Vec::new();
        for call in &self.flows.calls[go.function] {
            // The next one in the chain has its turn at the end.
            if self.passes(&go, call.line) || go.rest.iter().any(|stretch| stretch.function == call.to) {
                continue;
            }
            if call.after_error && !self.errors {
                self.left_out += 1;
                continue;
            }
            self.enter(call, &mut open);
        }
        open.extend(Go::along(go.rest));
        open.reverse();
        Frame { step, depth, open }
    }

    /// Goes to the function called, or to the code behind it when it is only announced.
    fn enter(&self, call: &Call, open: &mut Vec<Go<'w>>) {
        if !self.code.symbols[call.to].bodiless {
            open.push(Go::to(call.to, call.kind));
            return;
        }
        let behind = self.flows.calls[call.to].iter().filter(|c| c.kind == LinkKind::Dispatch);
        let behind: Vec<usize> = behind.map(|c| c.to).collect();
        let kind = if behind.len() > 1 { LinkKind::Dispatch } else { call.kind };
        open.extend(behind.into_iter().map(|function| Go::to(function, kind)));
    }

    /// Adds the tables, requests and things outside that a function uses itself.
    fn reach_out(&mut self, step: usize, go: &Go<'w>) {
        let flows = self.flows;
        let sends = flows.sends_of[go.function].iter().map(|place| &flows.sends[*place]);
        let sends: Vec<usize> =
            sends.filter(|send| !self.passes(go, send.line)).map(|send| send.way).collect();
        let outside = flows.outside_of[go.function].iter().copied();
        let outside = outside.filter(|place| !self.passes(go, flows.outside[*place].line));
        let (outside, left_out): (Vec<usize>, Vec<usize>) =
            outside.partition(|place| self.errors || !flows.outside[*place].after_error);
        self.left_out += left_out.len();
        let step = &mut self.steps[step].step;
        step.writes.extend(flows.tables.writes(go.function).iter().cloned());
        step.reads.extend(flows.tables.reads(go.function).iter().cloned());
        step.sends.extend(sends);
        step.outside.extend(outside);
    }

    fn go(&mut self, step: usize, depth: usize, go: Go<'w>) -> Option<Frame<'w>> {
        let draft = &mut self.steps[step];
        // The heart of a way gets a step of its own, even if the way stays in the part.
        if self.parts[go.function] == draft.step.part && !self.way.own.contains(&go.function) {
            if !draft.known.insert(go.function) && go.lines.is_none() {
                return None;
            }
            draft.step.inner.push(Inner { function: go.function, depth: depth + 1 });
            return Some(self.run(step, depth + 1, go));
        }
        // What was shown before is not followed again.
        if draft.step.same.is_some() {
            return None;
        }
        let next = draft.next.clone();
        if let Some(again) = next.into_iter().find(|i| self.steps[*i].step.function == go.function) {
            self.steps[again].step.times += 1;
            return None;
        }
        let to = self.begin(go.function, go.kind, Some(step));
        self.steps[step].next.push(to);
        Some(self.run(to, 0, go))
    }

    /// Puts the steps in the order they happen.
    fn finish(self) -> Flow {
        let (mut order, mut open) = (Vec::with_capacity(self.steps.len()), vec![0]);
        while let Some(step) = open.pop() {
            order.push(step);
            open.extend(self.steps[step].next.iter().rev());
        }
        let mut place = vec![0; self.steps.len()];
        for (at, step) in order.iter().enumerate() {
            place[*step] = at;
        }
        let mut steps: Vec<(usize, Step)> =
            self.steps.into_iter().enumerate().map(|(at, draft)| (place[at], draft.step)).collect();
        steps.sort_by_key(|(at, _)| *at);
        let placed = |(_, step): (usize, Step)| Step {
            from: step.from.map(|i| place[i]),
            same: step.same.map(|i| place[i]),
            ..step
        };
        Flow { steps: steps.into_iter().map(placed).collect(), left_out: self.left_out }
    }
}
