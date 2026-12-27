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
pub fn starts(calls: &Calls) -> Vec<(String, Vec<usize>)> {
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

/// What there is to follow.
pub fn ways(calls: &Calls) -> String {
    if calls.flows.ways.is_empty() {
        return "No requests, commands or programs were found here. Any function can be followed: type its name.".into();
    }
    format!(
        "{} found. Choose one to see which parts of the code it passes, or type the name of any function.",
        kinds(calls.flows.ways.iter())
    )
}

/// How many there are of each kind, such as "2 requests and 1 program".
fn kinds<'a>(ways: impl Iterator<Item = &'a Way> + Clone) -> String {
    let of = |kind: WayKind| ways.clone().filter(|way| way.kind == kind).count();
    let kinds = [(WayKind::Request, "request"), (WayKind::Command, "command"), (WayKind::Program, "program")];
    let kinds = kinds.map(|(kind, name)| (of(kind), name)).into_iter().filter(|(n, _)| *n > 0);
    list(&kinds.map(|(n, name)| count(n, name)).collect::<Vec<_>>())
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

/// What all flows together show, and how to read it.
pub fn river(calls: &Calls, river: &River) -> String {
    let kinds = kinds(river.ways.iter().map(|at| &calls.flows.ways[*at]));
    format!(
        "{kinds} in one picture, from where they begin on the left to what they do in the end. The wider a band, the more \
         of them go that way. Click a box to see which ones pass it."
    )
}

/// What a box in there is.
pub fn stop(stop: &Stop) -> String {
    let words = match stop.kind {
        Kind::Start(_) | Kind::Part(_) => return stop.name.clone(),
        Kind::Others => return format!("{} more", stop.things.len()),
        Kind::End(End::Changes) => "Changes tables",
        Kind::End(End::Reads) => "Reads tables",
        Kind::End(End::Sends) => "Own API",
        Kind::End(End::Does(effect)) => match effect {
            Effect::Runs => "Runs programs",
            Effect::Database => "Database",
            Effect::Network => "Network",
            Effect::Writes => "Writes files",
            Effect::Reads => "Reads files",
        },
    };
    words.into()
}

/// All that is known about it.
pub fn stop_help(river: &River, stop: &Stop) -> String {
    let things: Vec<&str> = stop.things.iter().map(String::as_str).collect();
    let lines = [self::stop(stop), passes(river, stop), named("", things.into_iter())];
    lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

/// How many pass it.
pub fn passes(river: &River, stop: &Stop) -> String {
    match (stop.ways.len(), river.ways.len()) {
        (n, all) if n == all => "All of them pass here.".into(),
        (1, all) => format!("1 of {all} passes here."),
        (n, all) => format!("{n} of {all} pass here."),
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
