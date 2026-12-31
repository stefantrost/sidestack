//! What a pull request does to each part of the insights, in a sentence.

use super::insights::{lines, number, share};
use super::{count, list};
use crate::effect::{Changed, Effect, Scale};
use crate::trend::{Change, Measure};

/// Whether a part gets better or worse, and how. There is none for a part that stays as it is.
pub type Said = Option<(Change, String)>;

/// All in one line. `parts` have their titles.
pub fn overall(parts: &[(&str, Change)]) -> String {
    let named = |wanted: Change, what: &str| {
        let parts = parts.iter().filter(|(_, change)| *change == wanted);
        let titles: Vec<String> = parts.enumerate().map(|(i, (title, _))| within(title, i > 0)).collect();
        (!titles.is_empty()).then(|| format!("{what}: {}.", list(&titles)))
    };
    let said = [named(Change::Worse, "Worse"), named(Change::Better, "Better")];
    let said: Vec<String> = said.into_iter().flatten().collect();
    match (said.is_empty(), parts.is_empty()) {
        (_, true) => "It changes nothing that the insights measure.".into(),
        (true, _) => "Nothing gets better or worse.".into(),
        _ => said.join(" "),
    }
}

/// A title in the middle of a sentence.
fn within(title: &str, is_within: bool) -> String {
    if is_within { title.to_lowercase() } else { title.into() }
}

/// How a value changes. `None` where there is none.
pub fn step(values: [Option<String>; 2]) -> String {
    match values {
        [Some(before), Some(after)] => format!("{before} → {after}"),
        [None, Some(after)] => format!("new, {after}"),
        [Some(before), None] => format!("gone, {before}"),
        [None, None] => String::new(),
    }
}

pub fn size(effect: &Effect) -> Said {
    let code = effect.code.each_ref().map(|code| code.lines);
    if effect.files.is_empty() && effect.tests[0] == effect.tests[1] {
        return None;
    }
    let same = "As many lines";
    let difference = match [code, effect.tests].map(difference) {
        [code, Some(tests)] => format!("{} of code and {tests} of tests", code.as_deref().unwrap_or(same)),
        [code, None] => {
            format!("{} of code, and as many of tests as before", code.as_deref().unwrap_or(same))
        }
    };
    Some((Change::Neither, format!("{difference}. That makes {} of code.", lines(code[1]))))
}

/// `None` when it is the same.
fn difference([before, after]: [usize; 2]) -> Option<String> {
    let sign = if after > before { "+" } else { "−" };
    (after != before).then(|| format!("{sign}{}", lines(before.abs_diff(after))))
}

pub fn functions(effect: &Effect, scale: &Scale) -> Said {
    let changed = effect.changed(scale);
    if changed.is_empty() {
        return None;
    }
    let limit = scale.limits[1];
    let (over, grows, shrinks) = match scale.measure {
        Measure::Long => (format!("more than {limit} lines"), "longer", "shorter"),
        Measure::Complex => (format!("a complexity above {limit}"), "more complex", "simpler"),
        _ => (format!("a cognitive complexity above {limit}"), "harder to follow", "easier to follow"),
    };
    let sizes = |changed: &&&Changed| changed.sizes(scale.of).map(Option::unwrap_or_default);
    let worse = changed.iter().filter(|one| sizes(one)[1] > sizes(one)[0].max(limit)).count();
    let better = changed.iter().filter(|one| sizes(one)[0] > sizes(one)[1].max(limit)).count();
    let up = match worse {
        0 if better > 0 => None,
        0 => Some(format!("No function with {over} is new or gets {grows}.")),
        1 => Some(format!("1 function with {over} is new or gets {grows}.")),
        n => Some(format!("{} functions with {over} are new or get {grows}.", number(n))),
    };
    let down = match better {
        0 => None,
        1 => Some(format!("1 function with {over} gets {shrinks} or is gone.")),
        n => Some(format!("{} functions with {over} get {shrinks} or are gone.", number(n))),
    };
    let shares = shares(effect, scale.measure).map(|[before, after]| {
        format!("Of the code in functions, {after} is in such ones, before {before}.")
    });
    Some((verdict(worse, better, effect.change(scale.measure)), sentences([up, down, shares])))
}

pub fn copies(effect: &Effect) -> Said {
    let [before, after] = effect.code.each_ref().map(|code| code.copied);
    if effect.copies.is_empty() && before == after {
        return None;
    }
    let (new, gone) = (effect.copies.new.len(), effect.copies.gone.len());
    let up = match new {
        0 => None,
        1 => Some("1 piece of code gets a copy.".into()),
        n => Some(format!("{} pieces of code get a copy.", number(n))),
    };
    let down = match gone {
        0 => None,
        1 => Some("1 piece of code has no copy anymore, or fewer.".into()),
        n => Some(format!("{} pieces of code have no copy anymore, or fewer.", number(n))),
    };
    let copied =
        (before != after).then(|| format!("Exact copies have {}, before {}.", lines(after), number(before)));
    let change = match (new, gone) {
        // The same pieces have more or fewer lines.
        (0, 0) => by_number(before, after),
        _ => verdict(new, gone, by_number(before, after)),
    };
    Some((change, sentences([up, down, copied])))
}

pub fn ignored(effect: &Effect) -> Said {
    let new = |n: usize| match n {
        1 => "1 new place goes on after an error without a word.".into(),
        n => format!("{} new places go on after an error without a word.", number(n)),
    };
    let gone = |n: usize| match n {
        1 => "1 place doesn't go on after an error without a word anymore.".into(),
        n => format!("{} places don't go on after an error without a word anymore.", number(n)),
    };
    turnover([effect.ignored.new.len(), effect.ignored.gone.len()], new, gone)
}

pub fn loops(effect: &Effect) -> Said {
    let [before, after] = effect.code.each_ref().map(|code| code.shape.looped);
    let said = match (before, after) {
        _ if before == after => return None,
        (0, _) => format!("{} need each other, before none.", count(after, "module")),
        (_, 0) => format!("No modules need each other anymore, before {}.", number(before)),
        _ => format!("{} need each other, before {}.", count(after, "module"), number(before)),
    };
    Some((by_number(before, after), said))
}

pub fn rules(effect: &Effect) -> Said {
    let new = |n: usize| match n {
        1 => "1 new place breaks a rule or reaches past a boundary.".into(),
        n => format!("{} new places break a rule or reach past a boundary.", number(n)),
    };
    let gone = |n: usize| match n {
        1 => "1 place doesn't break a rule or reach past a boundary anymore.".into(),
        n => format!("{} places don't break a rule or reach past a boundary anymore.", number(n)),
    };
    turnover([effect.breaches.new.len(), effect.breaches.gone.len()], new, gone)
}

pub fn links(effect: &Effect) -> Said {
    if effect.links.is_empty() {
        return None;
    }
    let (new, gone) = (effect.links.new.len(), effect.links.gone.len());
    let links = match (new, gone) {
        (0, 1) => "1 link between modules is gone.".into(),
        (0, n) => format!("{} links between modules are gone.", number(n)),
        (1, 0) => "1 link between modules is new.".into(),
        (n, 0) => format!("{} links between modules are new.", number(n)),
        (n, gone) => format!("Of the links between modules, {} new and {} gone.", are(n), are(gone)),
    };
    let average = effect.code.each_ref().map(|code| code.get(Measure::Linked).map(|n| format!("{n:.1}")));
    let average = match average {
        [Some(before), Some(after)] if before != after => {
            Some(format!("On average, a module uses {after} others, before {before}."))
        }
        [_, Some(after)] => Some(format!("On average, a module uses {after} others.")),
        _ => None,
    };
    Some((effect.change(Measure::Linked), sentences([Some(links), average])))
}

fn are(n: usize) -> String {
    if n == 1 { "1 is".into() } else { format!("{} are", number(n)) }
}

pub fn reach(effect: &Effect) -> Said {
    if effect.reaches.is_empty() {
        return None;
    }
    let said = match (shares(effect, Measure::Reach), effect.code[1].get(Measure::Reach).and_then(share)) {
        (Some([before, after]), _) => {
            format!("On average, a change to one module can reach {after} of its package, before {before}.")
        }
        (None, after) => {
            let after = after.unwrap_or_default();
            format!("On average, a change to one module can reach {after} of its package, as before.")
        }
    };
    Some((effect.change(Measure::Reach), said))
}

pub fn hotspots(effect: &Effect) -> Said {
    let hot = effect.hotspots();
    let sizes = |changed: &&&Changed| changed.sizes(|f| f.cognitive).map(Option::unwrap_or_default);
    let harder = hot.iter().filter(|one| sizes(one)[1] > sizes(one)[0]).count();
    let easier = hot.iter().filter(|one| sizes(one)[1] < sizes(one)[0]).count();
    let touched = match hot.len() {
        0 => return None,
        1 => "It changes 1 function that is hard to follow and was changed again and again.".into(),
        n => format!(
            "It changes {} functions that are hard to follow and were changed again and again.",
            number(n)
        ),
    };
    let get = |n: usize, how: &str| match n {
        0 => None,
        1 => Some(format!("1 gets {how} to follow")),
        n => Some(format!("{} get {how} to follow", number(n))),
    };
    let how: Vec<String> = [get(harder, "harder"), get(easier, "easier")].into_iter().flatten().collect();
    let how = if how.is_empty() { "None gets harder or easier.".into() } else { format!("{}.", list(&how)) };
    Some((verdict(harder, easier, Change::Neither), sentences([Some(touched), Some(how)])))
}

/// `[new, gone]` are how many there are, each with its sentence.
fn turnover([new, gone]: [usize; 2], came: impl Fn(usize) -> String, went: impl Fn(usize) -> String) -> Said {
    let said = [(new > 0).then(|| came(new)), (gone > 0).then(|| went(gone))];
    (new + gone > 0).then(|| (verdict(new, gone, by_number(gone, new)), sentences(said)))
}

/// `otherwise` is for when there is some of both.
fn verdict(worse: usize, better: usize, otherwise: Change) -> Change {
    match (worse, better) {
        (0, 0) => Change::Neither,
        (_, 0) => Change::Worse,
        (0, _) => Change::Better,
        _ => otherwise,
    }
}

fn by_number(before: usize, after: usize) -> Change {
    match after.cmp(&before) {
        std::cmp::Ordering::Less => Change::Better,
        std::cmp::Ordering::Equal => Change::Neither,
        std::cmp::Ordering::Greater => Change::Worse,
    }
}

/// Before and after. `None` when one wouldn't see a difference.
fn shares(effect: &Effect, measure: Measure) -> Option<[String; 2]> {
    let said = |value: f32| share(value).unwrap_or_else(|| "0 %".into());
    let [before, after] = effect.code.each_ref().map(|code| code.get(measure).map(said));
    let both = [before?, after?];
    (both[0] != both[1]).then_some(both)
}

fn sentences<const N: usize>(all: [Option<String>; N]) -> String {
    all.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::{HARDNESS, LENGTH, Turnover};
    use crate::insights::{Function, Place, Spot};
    use crate::trend::Numbers;

    fn change(sizes: [Option<[usize; 2]>; 2]) -> Changed {
        let [before, after] = sizes.map(|sizes| {
            let [lines, cognitive] = sizes?;
            let function = Function { lines, cognitive, ..Function::default() };
            Some((Place { path: "a.rs".into(), function }, 3))
        });
        Changed { before, after }
    }

    #[test]
    fn functions_only_count_above_the_limit() {
        let effect = |functions: Vec<Changed>, long: [usize; 2]| Effect {
            functions,
            code: long.map(|long| Numbers { lengths: [100 - long, 0, long, 0], ..Numbers::default() }),
            ..Effect::default()
        };
        assert_eq!(functions(&effect(vec![], [0, 0]), &LENGTH), None);
        let small = effect(vec![change([Some([10, 0]), Some([25, 0])])], [0, 0]);
        let none = "No function with more than 30 lines is new or gets longer.".to_owned();
        assert_eq!(functions(&small, &LENGTH), Some((Change::Neither, none)));
        let worse =
            effect(vec![change([Some([40, 0]), Some([41, 0])]), change([None, Some([31, 0])])], [5, 8]);
        let said = "2 functions with more than 30 lines are new or get longer. Of the code in functions, 8 % is in such ones, \
                    before 5 %.";
        assert_eq!(functions(&worse, &LENGTH), Some((Change::Worse, said.into())));
        let better = effect(vec![change([Some([40, 0]), None])], [5, 5]);
        let said = "1 function with more than 30 lines gets shorter or is gone.".to_owned();
        assert_eq!(functions(&better, &LENGTH), Some((Change::Better, said)));
        // With some of both, the whole decides.
        let both = |long| effect(vec![change([Some([40, 0]), None]), change([None, Some([35, 0])])], long);
        let verdict = |long| functions(&both(long), &LENGTH).unwrap().0;
        assert_eq!(verdict([5, 5]), Change::Neither);
        assert_eq!(verdict([20, 10]), Change::Better);
        let hard = effect(vec![change([Some([9, 15]), Some([9, 16])])], [0, 0]);
        let said =
            "1 function with a cognitive complexity above 15 is new or gets harder to follow.".to_owned();
        assert_eq!(functions(&hard, &HARDNESS), Some((Change::Worse, said)));
    }

    #[test]
    fn hotspots_tell_whether_they_get_simpler() {
        let effect = |functions| Effect { functions, ..Effect::default() };
        assert_eq!(hotspots(&effect(vec![change([Some([9, 2]), Some([9, 3])])])), None, "not hard to follow");
        let some = effect(vec![
            change([Some([9, 9]), Some([9, 7])]),
            change([Some([9, 9]), None]),
            change([Some([9, 9]), Some([9, 12])]),
            change([Some([9, 9]), Some([9, 9])]),
        ]);
        let said = "It changes 4 functions that are hard to follow and were changed again and again. 1 gets harder to follow and \
                    2 get easier to follow.";
        assert_eq!(hotspots(&some), Some((Change::Neither, said.into())));
    }

    #[test]
    fn what_comes_and_goes_is_counted() {
        let code = |lines, copied| Numbers { lines, copied, ..Numbers::default() };
        let spot = |line| ("a.rs".to_owned(), Spot { line, text: "f().ok();".into() });
        let effect = Effect {
            code: [code(1000, 20), code(1200, 26)],
            tests: [50, 40],
            files: vec![("a.rs".into(), [0, 200])],
            ignored: Turnover { new: vec![spot(1)], gone: vec![spot(2), spot(3)] },
            ..Effect::default()
        };
        let said = "+200 lines of code and −10 lines of tests. That makes 1,200 lines of code.";
        assert_eq!(size(&effect), Some((Change::Neither, said.into())));
        assert_eq!(copies(&effect), Some((Change::Worse, "Exact copies have 26 lines, before 20.".into())));
        let said = "1 new place goes on after an error without a word. 2 places don't go on after an error without a word \
                    anymore.";
        assert_eq!(ignored(&effect), Some((Change::Better, said.into())));
        assert_eq!((loops(&effect), rules(&effect), links(&effect)), (None, None, None));
        assert_eq!(reach(&effect), None);
        let steps = [[Some("7"), Some("3")], [None, Some("5")], [Some("5"), None]];
        let steps = steps.map(|values| step(values.map(|value| value.map(str::to_owned))));
        assert_eq!(steps, ["7 → 3", "new, 5", "gone, 5"]);
    }

    #[test]
    fn all_parts_fit_in_one_line() {
        use Change::{Better, Neither, Worse};
        let parts =
            [("Size", Neither), ("Function length", Worse), ("Hotspots", Better), ("Complexity", Worse)];
        assert_eq!(overall(&parts), "Worse: Function length and complexity. Better: Hotspots.");
        assert_eq!(overall(&parts[..1]), "Nothing gets better or worse.");
        assert_eq!(overall(&[]), "It changes nothing that the insights measure.");
    }
}
