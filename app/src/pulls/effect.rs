//! What a pull request does to the insights: the parts that change, each with what changes in there. See decision 85.

use rune::{Color, El, col};
use rune_kit::Kit;
use sidestack_core::describe::effect::{self as words, Said};
use sidestack_core::describe::insights::{lines, number};
use sidestack_core::describe::list;
use sidestack_core::effect::{COMPLEXITY, Changed, Effect, HARDNESS, LENGTH, Scale, Turnover};
use sidestack_core::insights::{MOST, Place};
use sidestack_core::scope::class;
use sidestack_core::trend::Change;

use crate::insights::architecture::{breach_entry, link_entry, loop_entry, module_entry};
use crate::insights::{Entry, Open, class_colors, copy, entries, part, share, spot_entry};
use crate::state::{InsightsPage, OpenedPull};
use crate::view::{paragraph, reading, small};

const ABOUT: &str = "This compares the code before and after the pull request. The bars show in color what changes: what is added \
                     in blue, or in yellow and red where that makes it worse, and what goes away in green. A click leads to \
                     the change.";
/// Why some parts of the insights are missing.
const LEFT_OUT: &str = "Relative churn, past bug fixes, change coupling, modules that change together and focus come from \
                        commits and not from the code, so they aren't compared.";

/// One part of the insights.
struct Part {
    title: &'static str,
    said: Said,
    list: El,
}

pub fn view(opened: &OpenedPull, page: &InsightsPage, k: &Kit) -> El {
    reading(&opened.comparison.read, "the code before and after", k, |effect| all(effect, page, k))
}

fn all(effect: &Effect, page: &InsightsPage, k: &Kit) -> El {
    if !effect.has_code {
        return paragraph("There is no code here in a language that Sidestack knows.", k.c.text_muted, k);
    }
    let (changed, same): (Vec<Part>, Vec<Part>) =
        parts(effect, page, k).into_iter().partition(|part| part.said.is_some());
    let titles: Vec<(&str, Change)> =
        changed.iter().filter_map(|part| Some((part.title, part.said.as_ref()?.0))).collect();
    let overall = paragraph(&words::overall(&titles), k.c.text_base, k).key("effect");
    let about = (!changed.is_empty()).then(|| small(ABOUT, k));
    let overall = col().w_full().gap(4.0).child(overall).children(about);
    let same: Vec<&str> = same.iter().map(|part| part.title).collect();
    let same = (!same.is_empty()).then(|| small(&format!("As before: {}.", list(&same)), k));
    let rest = col().w_full().gap(4.0).children(same).child(small(LEFT_OUT, k));
    let changed = changed.into_iter().map(|part| section(part, k));
    col().w_full().gap(36.0).child(overall).children(changed).child(rest)
}

fn section(Part { title, said, list }: Part, k: &Kit) -> El {
    let (change, said) = said.unwrap_or((Change::Neither, String::new()));
    let said = match change {
        Change::Better => format!("Better: {said}"),
        Change::Worse => format!("Worse: {said}"),
        Change::Neither => said,
    };
    part(title, &said, "", [list], k)
}

/// In the order of the Insights tab.
fn parts(effect: &Effect, page: &InsightsPage, k: &Kit) -> Vec<Part> {
    let part = |title, key, said, mut list: Vec<Entry>| {
        list.truncate(MOST);
        Part { title, said, list: entries(key, list, page, k) }
    };
    let of_functions = |title, key, scale: &Scale| {
        part(title, key, words::functions(effect, scale), functions(effect, scale, k))
    };
    vec![
        part("Size", "effect-size", words::size(effect), files(effect, k)),
        of_functions("Function length", "effect-length", &LENGTH),
        of_functions("Complexity", "effect-complexity", &COMPLEXITY),
        of_functions("Cognitive complexity", "effect-hardness", &HARDNESS),
        part("Duplicated code", "effect-copies", words::copies(effect), copies(effect, k)),
        part("Ignored errors", "effect-ignored", words::ignored(effect), ignored(effect, k)),
        part("Dependency loops", "effect-loops", words::loops(effect), loops(effect, k)),
        part("Rule violations", "effect-rules", words::rules(effect), rules(effect, k)),
        part("Links in and out", "effect-links", words::links(effect), links(effect, k)),
        part("Propagation cost", "effect-reach", words::reach(effect), reaches(effect, k)),
        part("Hotspots", "effect-hotspots", words::hotspots(effect), hotspots(effect, k)),
    ]
}

/// Draws how something changes: up to the smaller value in gray, and from there to the larger one in color. `worse` is the
/// one for more.
fn grown(entry: Entry, [before, after]: [usize; 2], most: usize, worse: Color, k: &Kit) -> Entry {
    let color = if after > before { worse } else { k.c.success.icon };
    let more = share(before.abs_diff(after), most);
    Entry { share: share(before.min(after), most), color: k.c.icon_muted, more: Some((more, color)), ..entry }
}

fn most(all: impl Iterator<Item = [usize; 2]>) -> usize {
    all.flatten().max().unwrap_or(0)
}

fn files(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let most = most(effect.files.iter().map(|(_, sizes)| *sizes));
    let entry = |(path, sizes): &(String, [usize; 2])| {
        let value = words::step(sizes.map(|size| (size > 0).then(|| number(size))));
        let about = format!("{path}\nLines of code: {value}");
        let open = Open::Change { places: vec![(path.clone(), 1..=usize::MAX)], is_old: false };
        let entry = Entry { value, about, open, ..Entry::file(path, 0.0, k) };
        grown(entry, *sizes, most, k.c.icon_accent, k)
    };
    effect.files.iter().map(entry).collect()
}

fn functions(effect: &Effect, scale: &Scale, k: &Kit) -> Vec<Entry> {
    let changed = effect.changed(scale);
    let sizes = |changed: &Changed| changed.sizes(scale.of).map(Option::unwrap_or_default);
    let most = most(changed.iter().map(|changed| sizes(changed)));
    let entry = |changed: &Changed| {
        let color = match class(sizes(changed)[1], scale.limits) {
            0 | 1 => k.c.icon_accent,
            class => class_colors(k)[class],
        };
        let value = words::step(changed.sizes(scale.of).map(|size| size.map(number)));
        Some(grown(Entry { value, ..function(changed, k)? }, sizes(changed), most, color, k))
    };
    changed.into_iter().filter_map(entry).collect()
}

fn hotspots(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let hot = effect.hotspots();
    let most = most(hot.iter().map(|changed| changed.costs()));
    let cost =
        |(place, changes): &(Place, usize)| format!("{} × {changes}", number(place.function.cognitive));
    let entry = |changed: &Changed| {
        let value = words::step([&changed.before, &changed.after].map(|side| side.as_ref().map(cost)));
        let entry = function(changed, k)?;
        let about = format!("{}\nCognitive complexity × changes: {value}", entry.about);
        Some(grown(Entry { value, about, ..entry }, changed.costs(), most, k.c.danger.icon, k))
    };
    hot.into_iter().filter_map(entry).collect()
}

/// Its name and place, as it is after the changes unless it is gone.
fn function(Changed { before, after }: &Changed, k: &Kit) -> Option<Entry> {
    let (place, _) = after.as_ref().or(before.as_ref())?;
    let entry = Entry::function(place, 0.0, k.c.icon_muted);
    let was = before.as_ref().filter(|_| after.is_some()).map(|(Place { function, .. }, _)| {
        let size = lines(function.lines);
        format!("\nBefore: {size}, complexity {}, cognitive {}", function.complexity, function.cognitive)
    });
    let places = vec![(place.path.clone(), place.function.line..=place.function.end)];
    let open = Open::Change { places, is_old: after.is_none() };
    Some(Entry { about: entry.about + &was.unwrap_or_default(), open, ..entry })
}

/// First what is new, in `worse`, then what is gone.
fn turnover<T>(
    all: &Turnover<T>,
    worse: Color,
    k: &Kit,
    entry: impl Fn(&T, bool) -> Option<Entry>,
) -> Vec<Entry> {
    let marked = |one: &T, is_new: bool| {
        let entry = entry(one, is_new)?;
        let word = if is_new { "new" } else { "gone" };
        let value = if entry.value.is_empty() { word.into() } else { format!("{word}, {}", entry.value) };
        let open = match entry.open {
            Open::Function(path, line) => Open::Change { places: vec![(path, line..=line)], is_old: !is_new },
            open => open,
        };
        let color = if is_new { worse } else { k.c.success.icon };
        let about = format!("{}\n{}", entry.about, if is_new { "New" } else { "Gone" });
        Some(Entry { value, open, color, about, ..entry })
    };
    let new = all.new.iter().filter_map(|one| marked(one, true));
    new.chain(all.gone.iter().filter_map(|one| marked(one, false))).collect()
}

fn copies(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let both = effect.copies.new.iter().chain(&effect.copies.gone);
    let most = both.map(|copy| copy.lines).max().unwrap_or(0);
    turnover(&effect.copies, k.c.warning.icon, k, |copied, is_new| {
        let places = copied.places.iter().map(|at| (at.path.clone(), at.line..=at.line + copied.of));
        let open = Open::Change { places: places.collect(), is_old: !is_new };
        Some(Entry { open, ..copy(copied, most, k)? })
    })
}

fn ignored(effect: &Effect, k: &Kit) -> Vec<Entry> {
    turnover(&effect.ignored, k.c.warning.icon, k, |(path, spot), _| Some(spot_entry(path, spot, k)))
}

fn loops(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let [before, after] = effect.architecture.each_ref().map(|architecture| &architecture.modules);
    let modules = |is_new: bool| if is_new { after } else { before };
    let mut all = turnover(&effect.loops, k.c.danger.icon, k, |group, is_new| {
        Some(loop_entry(modules(is_new), group, k))
    });
    // What one would have to take out again.
    let closing = effect.loops.new.iter().flat_map(|group| after.closing(group)).cloned();
    let closing = Turnover { new: closing.collect(), gone: Vec::new() };
    let closing = turnover(&closing, k.c.danger.icon, k, |link, _| Some(link_entry(after, link, k)));
    all.extend(closing.into_iter().map(|entry| Entry { value: "closes a loop".into(), ..entry }));
    all
}

fn rules(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let [before, after] = &effect.architecture;
    turnover(&effect.breaches, k.c.danger.icon, k, |breach, is_new| {
        Some(breach_entry(if is_new { after } else { before }, breach, k))
    })
}

fn links(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let [before, after] = effect.architecture.each_ref().map(|architecture| &architecture.modules);
    turnover(&effect.links, k.c.icon_muted, k, |link, is_new| {
        Some(link_entry(if is_new { after } else { before }, link, k))
    })
}

fn reaches(effect: &Effect, k: &Kit) -> Vec<Entry> {
    let known = |sizes: &[Option<usize>; 2]| sizes.map(Option::unwrap_or_default);
    let most = most(effect.reaches.iter().map(|(_, sizes)| known(sizes)));
    let all = effect.reaches.iter().map(|(module, sizes)| {
        let value = words::step(sizes.map(|size| size.map(number)));
        let about = format!("{}\nModules that a change to it can reach, with itself: {value}", module.path);
        let open = Open::Change { places: vec![(module.file.clone(), 1..=usize::MAX)], is_old: false };
        let entry = Entry { value, about, open, ..module_entry(module, 0.0, k) };
        grown(entry, known(sizes), most, k.c.warning.icon, k)
    });
    all.collect()
}
