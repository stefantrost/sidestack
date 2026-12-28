//! Who calls whom in the code of a project, and what happens on a request or command. Why it is shown this way is in
//! `docs/decisions.md`, number 61.

use anyhow::Result;
use code_flows::{Source, WayKind};

use crate::facts::Facts;
use crate::insights;
use crate::parallel;
use crate::scope;

pub use code_flows::{Code, Effect, Flow, Flows, Step, SymbolKind, Touch, Way};

#[derive(Debug, Default)]
pub struct Calls {
    pub code: Code,
    pub flows: Flows,
    /// By way, what comes of it.
    pub outcomes: Vec<Outcome>,
}

/// What some steps do outside of the code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Tables that change.
    pub writes: Vec<String>,
    /// Tables that are only read.
    pub reads: Vec<String>,
    /// Programs that run, as far as the code tells their names.
    pub programs: Vec<String>,
    /// Each once, the most telling first.
    pub effects: Vec<Effect>,
}

impl Outcome {
    pub fn new<'a>(flows: &Flows, steps: impl Iterator<Item = &'a Step> + Clone) -> Outcome {
        let sorted = |mut names: Vec<String>| {
            names.sort_unstable();
            names.dedup();
            names
        };
        let writes = sorted(steps.clone().flat_map(|step| step.writes.iter().cloned()).collect());
        let mut reads = sorted(steps.clone().flat_map(|step| step.reads.iter().cloned()).collect());
        reads.retain(|table| !writes.contains(table));
        let touches: Vec<&Touch> =
            steps.flat_map(|step| &step.outside).map(|place| &flows.outside[*place]).collect();
        let programs = sorted(touches.iter().flat_map(|touch| touch.programs.iter().cloned()).collect());
        let mut effects: Vec<Effect> = touches.iter().map(|touch| touch.effect).collect();
        effects.sort_unstable();
        effects.dedup();
        Outcome { writes, reads, programs, effects }
    }
}

impl Calls {
    pub(crate) fn new(name: &str, sources: Vec<Source>) -> Calls {
        let code = Code::read(sources);
        let flows = Flows::new(&code, name);
        // Without parts, the functions of a way are in few steps.
        let whole = vec![0; code.symbols.len()];
        let outcome = |way| Outcome::new(&flows, flows.follow(&code, way, &whole, false).steps.iter());
        let outcomes = flows.ways.iter().map(outcome).collect();
        Calls { code, flows, outcomes }
    }

    /// By step, the file that its function is in, by its place in the code.
    pub fn files_of(&self, flow: &Flow) -> Vec<usize> {
        flow.steps.iter().map(|step| self.code.symbols[step.function].file).collect()
    }

    /// The same way in the code as it is by now. `None` when it is gone.
    pub fn again(&self, way: &Way, before: &Code) -> Option<Way> {
        if way.kind == WayKind::Function {
            let function = self.code.find(&before.key(way.chain[0].function))?;
            return Some(Way::from(&self.code, function));
        }
        let is_same = |one: &&Way| (one.kind, &one.group, &one.name) == (way.kind, &way.group, &way.name);
        self.flows.ways.iter().find(is_same).cloned()
    }
}

/// Reads all code of the project that calls can be followed in.
pub(crate) fn read(facts: &Facts) -> Result<Calls> {
    let paths = facts.files()?;
    let names = paths.iter().filter_map(|path| path.to_str());
    let is_wanted = |name: &&str| scope::is_code(name) || scope::is_manifest(name);
    let names: Vec<&str> = names.filter(is_wanted).collect();
    let texts = parallel::map(&names, |name| insights::read_text(facts, name))?;
    let source =
        |(name, text): (&&str, Option<String>)| Some(Source { path: (*name).to_owned(), text: text? });
    Ok(Calls::new(&facts.project.name, names.iter().zip(texts).filter_map(source).collect()))
}
