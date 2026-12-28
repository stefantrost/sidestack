//! What happens in the code on a request or command, in a few words.

use code_flows::{CallStats, LinkKind, WayKind};

use super::map::{capital, named};
use super::{count, list};
use crate::calls::{Calls, Effect, Flow, Outcome, Step, Way};
use crate::map::{Map, Part, Picture, Scope};
use crate::river::{End, Kind, River, Stop};
use crate::trace::{Found, NEAREST};

/// With so many calls in a hundred that aren't clear, one should know.
const UNCLEAR: usize = 5;

/// What some steps do outside of the code, such as "changes issue, runs git". Empty when it is nothing.
pub fn outcome(outcome: &Outcome) -> String {
    effects(outcome).join(", ")
}

/// The same one by one.
pub fn effects(Outcome { writes, reads, programs, effects }: &Outcome) -> Vec<String> {
    let some = |names: &[String]| named("", names.iter().map(String::as_str));
    let tables = [("changes", writes), ("reads", reads)].into_iter();
    let tables = tables.filter(|(_, names)| !names.is_empty());
    let tables = tables.map(|(verb, names)| format!("{verb} {}", some(names)));
    let effects = effects.iter().map(|effect| match effect {
        Effect::Runs if programs.is_empty() => "runs a program".into(),
        Effect::Runs => format!("runs {}", some(programs)),
        Effect::Database => "opens a database".into(),
        Effect::Network => "uses the network".into(),
        Effect::Writes => "writes files".into(),
        Effect::Reads => "reads files".into(),
    });
    tables.chain(effects).collect()
}

/// The part of it that tells one way from others: what it changes and what it runs.
pub fn changes(Outcome { writes, programs, effects, .. }: &Outcome) -> String {
    let telling = |effect: &Effect| matches!(effect, Effect::Runs | Effect::Writes);
    let effects = effects.iter().copied().filter(telling).collect();
    outcome(&Outcome { writes: writes.clone(), programs: programs.clone(), effects, ..Outcome::default() })
}

/// Ways of the same kind and group, with a title.
pub fn groups(calls: &Calls) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (at, way) in calls.flows.ways.iter().enumerate() {
        let title = title(way);
        match groups.iter_mut().find(|(known, _)| *known == title) {
            Some((_, ways)) => ways.push(at),
            None => groups.push((title, vec![at])),
        }
    }
    groups
}

/// The same with names that fit in a box.
pub fn short_groups(calls: &Calls) -> Vec<(String, Vec<usize>)> {
    let short = |way: &Way| {
        let group = way.group.rsplit('/').next().unwrap_or_default();
        match way.kind {
            WayKind::Request if group.is_empty() => "Requests".into(),
            WayKind::Request => format!("{group} requests"),
            WayKind::Command => format!("{group} commands"),
            WayKind::Program | WayKind::Function => "Programs".into(),
        }
    };
    let groups = groups(calls);
    let names: Vec<String> = groups.iter().map(|(_, ways)| short(&calls.flows.ways[ways[0]])).collect();
    let is_clear = |name: &String| names.iter().filter(|other| *other == name).count() == 1;
    let named = names.iter().zip(&groups);
    let named = named.map(|(name, (title, _))| if is_clear(name) { name.clone() } else { title.clone() });
    named.collect::<Vec<_>>().into_iter().zip(groups.into_iter().map(|(_, ways)| ways)).collect()
}

fn title(way: &Way) -> String {
    match way.kind {
        WayKind::Request if way.group.is_empty() => "Requests".into(),
        WayKind::Request => format!("Requests to {}", way.group),
        WayKind::Command => format!("Commands of {}", way.group),
        WayKind::Program | WayKind::Function => "Programs".into(),
    }
}

/// How many there are of each kind, such as "2 requests".
fn kinds<'a>(ways: impl Iterator<Item = &'a Way> + Clone) -> Vec<String> {
    let of = |kind: WayKind| ways.clone().filter(|way| way.kind == kind).count();
    let kinds = [(WayKind::Request, "request"), (WayKind::Command, "command"), (WayKind::Program, "program")];
    let kinds = kinds.map(|(kind, name)| (of(kind), name)).into_iter().filter(|(n, _)| *n > 0);
    kinds.map(|(n, name)| count(n, name)).collect()
}

/// What there is to follow.
pub fn ways(calls: &Calls) -> String {
    let kinds = kinds(calls.flows.ways.iter());
    match kinds.is_empty() {
        true => {
            "No requests, commands or programs were found here. Any function can be followed: type its name."
                .into()
        }
        false => format!(
            "{} found. Choose one to see which parts of the code it passes, or type the name of any function.",
            list(&kinds)
        ),
    }
}

/// Those with all of these words in their name, or in what they do. By their places.
pub fn ways_with(calls: &Calls, words: &str) -> Vec<usize> {
    let words = words.to_lowercase();
    let has_all = |(way, outcome): (&Way, &Outcome)| {
        let text = format!("{} {} {}", way.name, way.about, self::outcome(outcome)).to_lowercase();
        words.split_whitespace().all(|word| text.contains(word))
    };
    let ways = calls.flows.ways.iter().zip(&calls.outcomes).enumerate();
    ways.filter(|(_, way)| has_all(*way)).map(|(at, _)| at).collect()
}

/// In how many places a function is called.
pub fn called(places: usize) -> String {
    match places {
        0 => "no call found".into(),
        n => format!("called in {}", count(n, "place")),
    }
}

/// How far a flow goes. `passed` has only the parts on the way, and `whole` all that there are.
pub fn flow(flow: &Flow, passed: &Picture, whole: &Picture) -> String {
    let is_known = |part: &&Part| whole.parts.iter().any(|other| other.scope == part.scope);
    let known = passed.parts.iter().filter(is_known).count();
    let beyond = match passed.parts.len() - known {
        0 => String::new(),
        n => format!(" and {n} outside of it"),
    };
    let (steps, parts) = (count(flow.steps.len(), "step"), count(whole.parts.len(), "part"));
    format!("{steps} through {known} of the {parts}{beyond}.{}", inner(flow, "part"))
}

/// The same when each file is a part.
pub fn flow_by_file(flow: &Flow, passed: &Picture) -> String {
    let (steps, files) = (count(flow.steps.len(), "step"), count(passed.parts.len(), "file"));
    format!("{steps} through {files}.{}", inner(flow, "file"))
}

fn inner(flow: &Flow, what: &str) -> String {
    match flow.steps.iter().map(|step| step.inner.len()).sum() {
        0_usize => String::new(),
        1 => format!(" 1 more call stays inside of a {what}."),
        n => format!(" {n} more calls stay inside of a {what}."),
    }
}

/// How to read the drawing of a flow.
pub fn columns(passed: &Picture) -> &'static str {
    let are_all = |is_one: fn(&Scope) -> bool| passed.parts.iter().all(|part| is_one(&part.scope));
    if are_all(|scope| matches!(scope, Scope::File(_))) {
        "Each box is a file, and what it calls in other files is further to the right. Click a file to see the functions \
         in it that run, from top to bottom."
    } else if are_all(|scope| matches!(scope, Scope::Package(_))) {
        "Each column is a package, with boxes for its files. Click a file to see the functions in it that run, from top \
         to bottom."
    } else {
        "Each column is a part of the code, with boxes for its files. Click a file to see the functions in it that run, \
         from top to bottom."
    }
}

/// What comes behind the steps that a box stands for.
pub fn visits(map: &Map, steps: &[(usize, &Step)]) -> String {
    let label = |step: &Step| map.calls.code.symbols[step.function].label();
    let mut names: Vec<String> = steps.iter().map(|(_, step)| label(step)).collect();
    names.dedup();
    let outcome = outcome(&done(map, steps.iter().map(|(_, step)| *step)));
    let names = named("", names.iter().map(String::as_str));
    if outcome.is_empty() { names } else { format!("{names} · {outcome}") }
}

/// The numbers of the steps in a box, such as "2 and 3 more". Its name needs the room.
pub fn numbers(steps: &[(usize, &Step)]) -> String {
    match steps {
        [] => String::new(),
        [(at, _)] => (at + 1).to_string(),
        [(first, _), (second, _)] => format!("{} and {}", first + 1, second + 1),
        [(first, _), others @ ..] => format!("{} and {} more", first + 1, others.len()),
    }
}

/// What one has to know about a step besides its name.
pub fn step(map: &Map, step: &Step) -> String {
    let outcome = outcome(&done(map, std::iter::once(step)));
    let words = [inside(step), outcome].into_iter().filter(|words| !words.is_empty());
    words.collect::<Vec<_>>().join(" · ")
}

/// What some steps do outside of the code.
pub fn done<'a>(map: &Map, steps: impl Iterator<Item = &'a Step> + Clone) -> Outcome {
    Outcome::new(&map.calls.flows, steps)
}

/// How much a step stands for: how often it is called, and what it runs through.
pub fn inside(step: &Step) -> String {
    let inside = match step.inner.len() {
        _ if step.same.is_some() => String::new(),
        0 => String::new(),
        n => format!("+{n} inside"),
    };
    let same = step.same.map(|same| format!("like step {}", same + 1)).unwrap_or_default();
    let times = if step.times > 1 { format!("{}×", step.times) } else { String::new() };
    let words = [times, inside, same];
    words.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// What the dashed lines of a drawing are.
pub const DASHED: &str = "A dashed line isn't certain: a function is handed over to be called later, is one of several, or was found by its \
     name only.";

/// Why it isn't certain that a call leads there. Empty when it is.
pub fn doubt(kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Direct => "",
        LinkKind::Value => "Handed over, to be called later.",
        LinkKind::Dispatch => "One of several that can run in its place.",
        LinkKind::Guess => "Found by its name only.",
    }
}

/// How much is missing because it isn't clear what a call leads to. `None` when that is little.
pub fn unclear(CallStats { resolved, guessed, ambiguous, .. }: CallStats) -> Option<String> {
    let all = resolved + guessed + ambiguous;
    let share = ambiguous * 100 / all.max(1);
    (share >= UNCLEAR).then(|| {
        format!(
            "For {share} % of the calls, it isn't clear which of several functions they lead to. They are left out, so \
             something can be missing."
        )
    })
}

/// How much a function is connected with.
pub fn reached([down, up]: [usize; 2]) -> String {
    let functions = |n: usize| if n == 0 { "no other function".into() } else { count(n, "function") };
    format!("{} can run because of it, and {} can lead to it.", capital(&functions(down)), functions(up))
}

/// How to read the picture of a function from end to end.
pub const RIVER: &str = "A wider band leads to more of the places where it begins, or of what it does in the end. A pale band isn't certain.";

/// The same for the whole project.
pub const WHOLE: &str = "A wider band has more of them. A pale band isn't certain. Click a box to see what goes through it, and from there to the \
     trace of a function.";

/// What there is in the picture of the whole project.
pub fn whole(calls: &Calls) -> String {
    let ways = &calls.flows.ways;
    let [begin, does] = if ways.len() == 1 { ["it begins", "it does"] } else { ["they begin", "they do"] };
    let kinds = list(&kinds(ways.iter()));
    format!("{kinds}, from where {begin} on the left to what {does} on the right.")
}

/// How much isn't in there. `None` when it has everything.
pub fn beside(map: &Map) -> Option<String> {
    let [beside, all] = map.beside();
    let what = if beside == 1 {
        "isn't in it: nothing that leads to it"
    } else {
        "aren't in it: nothing that leads to them"
    };
    (beside > 0).then(|| format!("{beside} of {} {what} was found.", count(all, "function")))
}

/// What a function begins with, and what comes of it in the end.
pub fn river(calls: &Calls, river: &River) -> String {
    let all: Vec<&Kind> = river.stops.iter().flat_map(|stop| each(&stop.kind)).collect();
    let name = river.stops[0].functions.first().map(|at| calls.code.symbols[*at].label()).unwrap_or_default();
    let begins = match begins(calls, river, &all) {
        kinds if kinds.is_empty() => format!("Nothing else calls {name}, so it begins here."),
        kinds => format!("{name} begins with {}.", list(&kinds)),
    };
    format!("{begins} {}", done_by(&all))
}

/// All that share a box, or what is in one alone.
fn each(kind: &Kind) -> Vec<&Kind> {
    if let Kind::Others(kinds) = kind { kinds.iter().collect() } else { vec![kind] }
}

/// The requests and such that lead to the function, by how many there are of each kind.
fn begins(calls: &Calls, river: &River, all: &[&Kind]) -> Vec<String> {
    let ways = all.iter().flat_map(|kind| ways_of(kind)).map(|way| &calls.flows.ways[way]);
    let ways: Vec<&Way> = ways.collect();
    let mut kinds = kinds(ways.into_iter());
    let starts = river.stops.iter().skip(1).filter(|stop| stop.column == 0 && river.stops[0].column > 0);
    let functions = starts.flat_map(|stop| each(&stop.kind));
    match functions.filter(|kind| matches!(kind, Kind::Function(_) | Kind::File(_))).count() {
        0 => {}
        1 => kinds.push("code that nothing else calls".into()),
        n => kinds.push(format!("{n} places that nothing else calls")),
    }
    kinds
}

/// The requests and commands that a box stands for.
pub fn ways_of(kind: &Kind) -> Vec<usize> {
    match kind {
        Kind::Way(way) => vec![*way],
        Kind::Ways(_, ways) => ways.clone(),
        Kind::Others(kinds) => kinds.iter().flat_map(ways_of).collect(),
        _ => Vec::new(),
    }
}

fn done_by(all: &[&Kind]) -> String {
    let mut done = Outcome::default();
    for kind in all {
        match kind {
            Kind::End(End::Changes(table)) => done.writes.push(table.clone()),
            Kind::End(End::Reads(table)) => done.reads.push(table.clone()),
            Kind::End(End::Runs(program)) => {
                done.programs.extend(program.clone());
                done.effects.push(Effect::Runs);
            }
            Kind::End(End::Does(effect)) => done.effects.push(*effect),
            _ => {}
        }
    }
    done.reads.retain(|table| !done.writes.contains(table));
    done.effects.sort_unstable();
    done.effects.dedup();
    match effects(&done) {
        done if done.is_empty() => "It does nothing outside of the code.".into(),
        done => format!("In the end, it {}.", list(&done)),
    }
}

/// By stop, what it is, and what else there is to know in a second line.
pub fn stops(map: &Map, river: &River) -> Vec<[String; 2]> {
    let all = river.stops.iter().flat_map(|stop| each(&stop.kind));
    let mut files: Vec<usize> = all.filter_map(|kind| file_of(map, kind)).collect();
    files.sort_unstable();
    files.dedup();
    let names = map.file_names(&files);
    let file = |kind: &Kind| {
        let at = file_of(map, kind).and_then(|file| files.binary_search(&file).ok());
        at.map(|at| names[at].clone()).unwrap_or_default()
    };
    let stop = |stop: &Stop| {
        let [name, second] = self::stop(map, stop, file);
        let is_code = matches!(stop.kind, Kind::Function(_) | Kind::File(_) | Kind::Part(_) | Kind::End(_));
        // Next to all others, it says more how many pass there than which functions they pass.
        let is_counted = river.middle.is_none() && is_code;
        [name, if is_counted { share(river, stop) } else { second }]
    };
    river.stops.iter().map(stop).collect()
}

/// How many of the requests, commands and programs in the whole project pass a stop, such as "3 of 5".
pub fn share(river: &River, stop: &Stop) -> String {
    let all = river.stops.iter().map(|stop| ways_of(&stop.kind).len()).sum::<usize>();
    format!("{} of {all}", stop.count)
}

fn file_of(map: &Map, kind: &Kind) -> Option<usize> {
    match kind {
        Kind::Function(at) => Some(map.calls.code.symbols[*at].file),
        Kind::File(file) => Some(*file),
        _ => None,
    }
}

fn stop(map: &Map, stop: &Stop, file: impl Fn(&Kind) -> String) -> [String; 2] {
    let some = |names: Vec<String>| named("", names.iter().map(String::as_str));
    let second = match &stop.kind {
        Kind::Function(_) => file(&stop.kind),
        Kind::File(_) | Kind::Part(_) | Kind::End(_) => {
            some(stop.functions.iter().map(|at| map.calls.code.symbols[*at].label()).collect())
        }
        Kind::Way(way) => match map.calls.flows.ways[*way].kind {
            WayKind::Request => "Request".into(),
            WayKind::Command => "Command".into(),
            WayKind::Program | WayKind::Function => "Program".into(),
        },
        Kind::Ways(_, ways) => ways.len().to_string(),
        Kind::Others(kinds) => some(kinds.iter().map(|kind| name(map, kind, &file)).collect()),
        Kind::Past => String::new(),
    };
    [name(map, &stop.kind, file), second]
}

fn name(map: &Map, kind: &Kind, file: impl Fn(&Kind) -> String) -> String {
    match kind {
        Kind::Function(at) => map.calls.code.symbols[*at].label(),
        Kind::File(_) => file(kind),
        Kind::Part(name) | Kind::Ways(name, _) => name.clone(),
        Kind::Way(way) => map.calls.flows.ways[*way].name.clone(),
        Kind::End(end) => self::end(end),
        Kind::Others(kinds) => format!("{} more", kinds.len()),
        Kind::Past => String::new(),
    }
}

/// Something outside of the code, such as "Changes orders".
fn end(end: &End) -> String {
    let done = match end.clone() {
        End::Changes(table) => Outcome { writes: vec![table], ..Outcome::default() },
        End::Reads(table) => Outcome { reads: vec![table], ..Outcome::default() },
        End::Runs(program) => Outcome {
            programs: program.into_iter().collect(),
            effects: vec![Effect::Runs],
            ..Outcome::default()
        },
        End::Does(effect) => Outcome { effects: vec![effect], ..Outcome::default() },
        End::Sends => return "Calls its own API".into(),
    };
    capital(&outcome(&done))
}

/// What a search along the calls came to.
pub fn found(found: &Found, text: &str, down: bool) -> String {
    let text = text.trim();
    let what = match (text.is_empty(), down) {
        (true, _) => "where it all begins".to_owned(),
        (_, true) => format!("with “{text}” that it leads to"),
        (_, false) => format!("with “{text}” that lead to it"),
    };
    match found.places {
        0 if text.is_empty() => "Nothing else calls it, so it all begins here.".into(),
        0 => format!("There are no functions {what}."),
        n if n > NEAREST => format!("{n} functions {what}. These are the {NEAREST} nearest."),
        n => format!("{} {what}.", count(n, "function")),
    }
}
