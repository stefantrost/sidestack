//! The Insights tab: what the code and its history tell about where work is hard. The lists have a bar behind
//! each line, because lengths side by side are what one compares best. See decision 49.

pub mod architecture;

use std::ops::RangeInclusive;
use std::path::PathBuf;

use jiff::civil::Date;
use rune::{Color, Cursor, El, LineCap, Path, Shape, Tx, canvas_with, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::insights::{
    self as words, date, day, files, lines, number, percent, spell, split, times,
};
use sidestack_core::describe::{count, list};
use sidestack_core::git::Commit;
use sidestack_core::insights::{
    Copied, CopyPlace, Coupled, Function, History, Insights, Language, MOST, Place, Rewritten, Span, Spot,
    Step,
};
use sidestack_core::map::Module;
use sidestack_core::scope::{COGNITIVE, COMPLEXITIES, LENGTHS, class};
use sidestack_core::trend::{Change, Measure};

use crate::state::{App, InsightsPage};
use crate::view::{paragraph, reading, section, small};

/// Lines of a list before the user asks for more.
pub const FIRST: usize = 5;
/// Places of a copy to name.
const PLACES: usize = 8;
/// Languages with a color of their own.
const LANGUAGES: usize = 4;
/// Size of the line for the trend.
const TREND: [f32; 2] = [96.0, 22.0];
/// Height of the bars for each day, week or month.
const BARS: f32 = 96.0;

pub fn page(s: &App, k: &Kit) -> El {
    let Some(page) = &s.insights else { return col() };
    reading(&page.read, "the code", k, |read| all(page, read, k))
}

fn all(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    if read.files == 0 {
        return paragraph("There is no code here in a language that Sidestack knows.", k.c.text_muted, k);
    }
    let body = col().w_full().gap(36.0).children(code(page, read, k));
    let body = body.children(architecture::parts(page, read, k));
    match words::history(read) {
        Ok(history) => body.children(work(page, history, k)),
        Err(note) => body.child(small(&note, k).key("no-history")),
    }
}

/// What is in a module: its files if there are several, its hotspots if it has any, and its functions.
pub fn inside(page: &InsightsPage, module: &Module, k: &Kit) -> Vec<El> {
    let mut files = module.files.clone();
    files.sort_by_key(|(_, lines)| std::cmp::Reverse(*lines));
    let most = files.first().map_or(0, |(_, lines)| *lines);
    let files: Vec<Entry> = files
        .iter()
        .map(|(path, lines)| Entry { value: number(*lines), ..Entry::file(path, share(*lines, most), k) })
        .collect();
    let hot = module.hotspots();
    let most = hot.first().map_or(0, |(place, changes)| place.function.cognitive * changes);
    let hot: Vec<Entry> = hot.iter().map(|(place, changes)| hotspot(place, *changes, most, k)).collect();
    let mut places: Vec<Place> = module.functions.iter().map(|(place, _)| place.clone()).collect();
    places.sort_by_key(|place| std::cmp::Reverse(place.function.lines));
    let functions = functions(&places, |f| f.lines, LENGTHS, k);
    let list = |title: &str, key: &'static str, list: Vec<Entry>, least: usize| {
        (list.len() >= least)
            .then(|| section(title, vec![entries(key, list, page, k)], k).key(format!("in-{key}")))
    };
    let lists = [
        list("Files", "map-files", files, 2),
        list("Hotspots", "map-hotspots", hot, 1),
        list("Functions", "map-functions", functions, 1),
    ];
    lists.into_iter().flatten().collect()
}

/// What the code tells as it is now.
fn code(page: &InsightsPage, read: &Insights, k: &Kit) -> Vec<El> {
    let size = size(page, read, k);
    let copies = copies(page, read, k);
    // Nothing is known of functions in languages of which only the lines are counted.
    if read.longest.is_empty() {
        return vec![size, copies];
    }
    let [length, complexity] = sizes(page, read, k);
    vec![size, length, complexity, cognitive(page, read, k), copies, ignored(page, read, k)]
}

/// How much code there is, in which languages, and the largest files.
fn size(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let mut about = "Without empty lines and comments. Tests are left out of everything below.".to_owned();
    // A few lines of one aren't worth the words.
    let counted = read.languages.iter().filter(|l| !l.is_parsed && l.lines * 100 >= read.now.lines);
    let counted: Vec<&str> = counted.map(|language| language.name).collect();
    if !counted.is_empty() {
        about += &format!(" Of {}, only the lines are counted, with comments.", list(&counted));
    }
    let most = read.largest.first().map_or(0, |(_, lines)| *lines);
    let largest = read.largest.iter().map(|(path, lines)| {
        let about = format!("{path}\n{}", words::lines(*lines));
        Entry { value: number(*lines), about, ..Entry::file(path, share(*lines, most), k) }
    });
    let bar = languages(&read.languages, k);
    let list = entries("largest", largest.collect(), page, k);
    part("Size", &words::size(read), &about, with_trend(read, Measure::Lines, [bar, list], k), k)
}

/// How a number became what it is: a line from the first version to now, and what it comes to.
fn trend(read: &Insights, measure: Measure, k: &Kit) -> Option<El> {
    let trend = read.trend(measure)?;
    let color = match trend.change() {
        Change::Better => k.c.success.icon,
        Change::Worse => k.c.warning.icon,
        Change::Neither => k.c.icon_muted,
    };
    let values: Vec<f32> = trend.past.iter().map(|(_, value)| *value).chain([trend.now]).collect();
    let words = words::trend(&trend);
    let zero = k.c.border_muted;
    let line = canvas_with(move |size, _| line(&values, size, color, zero));
    let line = line.size(TREND[0], TREND[1]).shrink_by(0.0).role("img").label(words.clone());
    let row = row().w_full().items_center().gap(10.0).child(line).child(small(&words, k).min_w(0.0));
    Some(row.key(format!("trend-{measure:?}")).help(words::range(&trend)))
}

fn with_trend<const N: usize>(read: &Insights, measure: Measure, content: [El; N], k: &Kit) -> Vec<El> {
    trend(read, measure, k).into_iter().chain(content).collect()
}

/// Through all values with the same distance between them, from zero up, and a dot for the last one.
fn line(values: &[f32], [width, height]: [f32; 2], color: Color, zero: Color) -> Shape {
    const DOT: f32 = 2.5;
    let most = values.iter().copied().fold(f32::MIN_POSITIVE, f32::max);
    let step = (width - 2.0 * DOT) / (values.len() - 1).max(1) as f32;
    let at = |(i, value): (usize, &f32)| {
        [DOT + i as f32 * step, height - DOT - value / most * (height - 2.0 * DOT)]
    };
    let points: Vec<[f32; 2]> = values.iter().enumerate().map(at).collect();
    let now = points.last().copied().unwrap_or_default();
    let dot = Path::arc(now, DOT, 0.0, std::f32::consts::TAU);
    let bottom = height - 0.5;
    let shape = Shape::new().line([0.0, bottom], [width, bottom], 1.0, LineCap::Butt, zero);
    shape.stroke(points, 1.5, color).fill_path(&dot, color)
}

/// How long and how complex the functions are.
fn sizes(page: &InsightsPage, read: &Insights, k: &Kit) -> [El; 2] {
    let length = words::length(read);
    let entries = functions(&read.longest, |f| f.lines, LENGTHS, k);
    let about = "The bar shows how much code is in functions of each length.";
    let bar = classes(&read.now.lengths, LENGTHS, "lines", k);
    let list = self::entries("longest", entries, page, k);
    let length = part("Function length", &length, about, with_trend(read, Measure::Long, [bar, list], k), k);

    let complexity = words::complexity(read);
    let entries = functions(&read.most_complex, |f| f.complexity, COMPLEXITIES, k);
    let about = "Cyclomatic complexity: one more than the decisions in a function, such as if, case, loops and \
                 “and”. It takes about as many tests to try each of them.";
    let bar = classes(&read.now.complexities, COMPLEXITIES, "", k);
    let list = self::entries("complex", entries, page, k);
    [length, part("Complexity", &complexity, about, with_trend(read, Measure::Complex, [bar, list], k), k)]
}

fn cognitive(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let entries = functions(&read.hardest, |f| f.cognitive, COGNITIVE, k);
    let about = "How hard a function is to follow. Unlike above, what is inside of other branches and loops counts \
                 more, and a whole switch counts once.";
    let bar = classes(&read.now.cognitive, COGNITIVE, "", k);
    let list = self::entries("hardest", entries, page, k);
    part(
        "Cognitive complexity",
        &words::cognitive(read),
        about,
        with_trend(read, Measure::Hard, [bar, list], k),
        k,
    )
}

fn copies(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let most = read.copies.iter().map(|copy| copy.lines).max().unwrap_or(0);
    let entries = read.copies.iter().take(MOST).filter_map(|copied| copy(copied, most, k));
    let about = "The same lines in several places, at least 6. Yellow ones are functions that are almost the same: a \
                 change to one may be missing in the other. A click opens two of them side by side.";
    let about = if read.copies.is_empty() { "" } else { about };
    let list = self::entries("copies", entries.collect(), page, k);
    part("Duplicated code", &words::copies(read), about, with_trend(read, Measure::Copied, [list], k), k)
}

/// `most` is how many lines the longest copy has.
pub fn copy(copied: &Copied, most: usize, k: &Kit) -> Option<Entry> {
    let [one, other, more @ ..] = &copied.places[..] else { return None };
    let names = copy_names(one, other, more.len());
    let files =
        if one.path == other.path { one.path.clone() } else { format!("{} + {}", one.path, other.path) };
    let value = words::copied(copied);
    Some(Entry {
        name: names.clone(),
        place: files,
        about: format!("{names}\n{value} are the same{}", copy_places(&copied.places)),
        value,
        color: if copied.differs() { k.c.warning.icon } else { k.c.icon_muted },
        open: Open::Places([one, other].map(|at| (at.path.clone(), at.line))),
        ..Entry::file(&one.path, share(copied.lines, most), k)
    })
}

/// The functions with the same lines, or the files where it isn't a whole function. `more` are only counted.
fn copy_names(one: &CopyPlace, other: &CopyPlace, more: usize) -> String {
    let name = |copy: &CopyPlace| copy.function.clone().unwrap_or_else(|| split(&copy.path).1.into());
    let mut names = match (name(one), name(other)) {
        (one, other) if one == other => format!("{one} twice"),
        (one, other) => format!("{one} + {other}"),
    };
    if more > 0 {
        names += &format!(" + {more} more");
    }
    names
}

/// Each place on a line of its own, up to [`PLACES`].
fn copy_places(all: &[CopyPlace]) -> String {
    let mut places: String =
        all.iter().take(PLACES).map(|at| format!("\n{}, line {}", at.path, at.line)).collect();
    if all.len() > PLACES {
        places += &format!("\nand {} more", all.len() - PLACES);
    }
    places
}

fn ignored(page: &InsightsPage, read: &Insights, k: &Kit) -> El {
    let entries = read.ignored.iter().flatten().take(MOST).map(|(path, spot)| spot_entry(path, spot, k));
    let about = "Something can go wrong there, and nobody would hear of it. A comment that says why takes a place \
                 off the list. This knows Rust, Go, Python, TypeScript and JavaScript.";
    let list = self::entries("ignored", entries.collect(), page, k);
    part("Ignored errors", &words::ignored(read), about, with_trend(read, Measure::Ignored, [list], k), k)
}

/// A line of code.
pub fn spot_entry(path: &str, spot: &Spot, k: &Kit) -> Entry {
    Entry {
        name: format!("{}:{}", split(path).1, spot.line),
        code: Some(spot.text.clone()),
        about: format!("{path}, line {}\n{}", spot.line, spot.text),
        open: Open::Function(path.into(), spot.line),
        ..Entry::file(path, 0.0, k)
    }
}

/// What the commits tell.
fn work(page: &InsightsPage, history: &History, k: &Kit) -> Vec<El> {
    vec![
        small(&words::period(history), k).key("period"),
        hotspots(page, history, k),
        rewritten(page, &history.rewritten, k),
        fixes(page, history, k),
        coupled(page, &history.coupled, k),
        focus(history, k),
    ]
}

fn hotspots(page: &InsightsPage, history: &History, k: &Kit) -> El {
    let hotspots = &history.hotspots;
    let most = hotspots.first().map_or(0, |(place, changes)| place.function.cognitive * changes);
    let entries = hotspots.iter().map(|(place, changes)| hotspot(place, *changes, most, k));
    let about = "Functions that are hard to follow and that one has to follow again and again. The numbers are the \
                 cognitive complexity and how often the function was changed since it was written.";
    let about = if hotspots.is_empty() { "" } else { about };
    let list = self::entries("hotspots", entries.collect(), page, k);
    part("Hotspots", &words::hotspots(history), about, [list], k)
}

/// `most` is the highest product of the two numbers in the list.
fn hotspot(place: &Place, changes: usize, most: usize, k: &Kit) -> Entry {
    let cost = place.function.cognitive * changes;
    let entry = Entry::function(place, share(cost, most), k.c.danger.icon);
    let value = format!("{} × {changes}", number(place.function.cognitive));
    let about = format!("{}\nChanged {} since it was written.", entry.about, times(changes));
    Entry { value, about, ..entry }
}

fn rewritten(page: &InsightsPage, rewritten: &[Rewritten], k: &Kit) -> El {
    let most = rewritten.first().map_or(1.0, |file| file.share().max(1.0));
    let entries = rewritten.iter().take(MOST).map(|file| {
        let color = if file.share() >= 1.0 { k.c.warning.icon } else { k.c.icon_muted };
        let about = format!(
            "{}\n{} replaced in {}. It has {} now.",
            file.path,
            lines(file.replaced),
            count(file.changes, "change"),
            number(file.length)
        );
        let value = format!("{:.1}×", file.share());
        Entry { value, about, color, ..Entry::file(&file.path, file.share() / most, k) }
    });
    let about =
        "Lines replaced, compared to the size of the file now. What a file only grew by doesn't count.";
    let about = if rewritten.is_empty() { "" } else { about };
    let list = self::entries("rewritten", entries.collect(), page, k);
    part("Relative churn", &words::churn(rewritten), about, [list], k)
}

fn fixes(page: &InsightsPage, history: &History, k: &Kit) -> El {
    let entries = history.fixed.iter().take(MOST).map(|(path, fixes)| Entry {
        value: format!("{} fixes", fixes.len()),
        about: path.clone(),
        chart: Some(dots(fixes, history, k)),
        ..Entry::file(path, 0.0, k)
    });
    let about = match history.fixed.is_empty() {
        true => "A commit counts when its subject has a word such as “fix” or “bug”.",
        false => {
            "A commit counts when its subject has a word such as “fix” or “bug”. Each dot is one, from the \
             oldest on the left to the newest. Point at it to read more."
        }
    };
    let list = self::entries("fixed", entries.collect(), page, k);
    part("Past bug fixes", &words::fixes(history), about, [list], k)
}

fn coupled(page: &InsightsPage, coupled: &[Coupled], k: &Kit) -> El {
    let entries = coupled.iter().take(MOST).map(|pair| {
        let [one, other] = &pair.paths;
        let ((one_folder, one_name), (other_folder, other_name)) = (split(one), split(other));
        let place = match pair.is_apart() {
            true => format!("{} + {}", or_top(one_folder), or_top(other_folder)),
            false => one_folder.into(),
        };
        let percent = format!("{:.0} %", pair.share * 100.0);
        Entry {
            name: format!("{one_name} + {other_name}"),
            place,
            value: percent.clone(),
            color: if pair.is_apart() { k.c.warning.icon } else { k.c.icon_muted },
            about: format!(
                "{one}\n{other}\nChanged together {}, {percent} of their changes.",
                times(pair.together)
            ),
            open: Open::Both(pair.paths.clone()),
            ..Entry::file(one, pair.share, k)
        }
    });
    let about = "How many of their changes were in the same commits. Yellow pairs are in different folders, where \
                 it is easy to forget the other one. A click opens both.";
    let about = if coupled.is_empty() { "" } else { about };
    let list = self::entries("coupled", entries.collect(), page, k);
    part("Change coupling", &words::coupling(coupled), about, [list], k)
}

fn focus(history: &History, k: &Kit) -> El {
    let most = history.spans.iter().map(|span| span.files).max().unwrap_or(0).max(1);
    let bars = history.spans.iter().map(|span| bar(span, history.step, most, k));
    // Few of them would be blocks.
    let widest = 40.0 * history.spans.len() as f32;
    let chart = row().w_full().max_w(widest).h(BARS).items_end().gap(2.0).children(bars);
    let ends = [history.spans.first(), history.spans.last()].map(|span| {
        let words = span.map(|span| short(span.from, history.step)).unwrap_or_default();
        small(&words, k).single_line()
    });
    let ends = row().w_full().max_w(widest).justify_between().children(if history.spans.len() > 1 {
        ends.into_iter().collect()
    } else {
        ends.into_iter().take(1).collect::<Vec<_>>()
    });
    let chart = col().key("focus").w_full().gap(4.0).child(chart).child(ends);
    let legend = legend(
        [
            (k.c.icon_accent, "files the work was spread over".into()),
            (k.c.icon_accent.alpha(0.25), format!("all files that changed, at most {most}")),
        ],
        k,
    );
    let about = "Few files are focused work, many are scattered work. Files with little of it hardly count \
                 (change entropy).";
    part("Focus", &words::focus(history), about, [chart, legend], k)
}

/// The files that changed, and inside of it those the work was spread over.
fn bar(span: &Span, step: Step, most: usize, k: &Kit) -> El {
    let about = match span.commits {
        0 => format!("{}: no work on code", capital(&spell(span.from, step))),
        n => format!(
            "{}: {} changed {}.\nThe work was spread over about {}.",
            capital(&spell(span.from, step)),
            count(n, "commit"),
            files(span.files),
            span.spread.round()
        ),
    };
    let height = |files: f32| BARS * files / most as f32;
    let inner = el().w_full().h(height(span.spread)).fill(k.c.icon_accent).radius(2.0);
    let outer = col().w_full().h(height(span.files as f32)).justify_end().radius(2.0);
    let outer = outer.fill(k.c.icon_accent.alpha(0.25)).child(inner);
    let whole = col().grow(1.0).min_w(0.0).h_full().justify_end().child(outer);
    whole.role("img").label(about.clone()).help(about)
}

/// Where in the time of all commits these are.
fn dots(fixes: &[Commit], history: &History, k: &Kit) -> El {
    const SIZE: f32 = 8.0;
    let (from, to) = (history.from.as_second(), history.to.as_second());
    let mut line = row().w_full().h_full().items_center();
    let mut before = from;
    // Oldest first.
    let mut fixes: Vec<&Commit> = fixes.iter().collect();
    fixes.sort_by_key(|commit| commit.authored);
    for commit in fixes {
        let at = commit.authored.as_second();
        let about = format!("{}\n{}", commit.subject, date(day(commit.authored)));
        let dot = el().absolute(-SIZE / 2.0, -SIZE / 2.0).size(SIZE, SIZE).radius(SIZE / 2.0);
        let dot = dot.fill(k.c.danger.icon.alpha(0.6)).role("img").label(about.clone()).help(about);
        // Takes no room, so that the places are exact.
        line = line.child(gap(at - before)).child(el().w(0.0).h(0.0).child(dot));
        before = at;
    }
    let track = el().absolute(0.0, 0.0).w_full().h_full();
    let track = track
        .child(row().w_full().h_full().items_center().child(el().w_full().h(1.0).fill(k.c.border_muted)));
    el().w_full().h_full().child(track).child(line.child(gap(to - before)))
}

/// Room in a line for this much time.
fn gap(seconds: i64) -> El {
    el().grow(seconds.max(0) as f32).min_w(0.0)
}

/// A title, what it comes to, how to read it if there is something to read, and the rest.
pub fn part(
    title: &str,
    conclusion: &str,
    about: &str,
    content: impl IntoIterator<Item = El>,
    k: &Kit,
) -> El {
    let conclusion = (!conclusion.is_empty()).then(|| paragraph(conclusion, k.c.text_base, k));
    let words = col().w_full().gap(4.0).children(conclusion);
    let words = words.children((!about.is_empty()).then(|| small(about, k)));
    let content = [words].into_iter().chain(content).collect();
    section(title, content, k).key(format!("insight-{title}"))
}

/// What a click on a line opens.
#[derive(Clone)]
pub enum Open {
    /// In nvim, like the next ones.
    File(String),
    /// At this line.
    Function(String, usize),
    Both([String; 2]),
    /// Each at its line.
    Places([(String, usize); 2]),
    /// In the changes of the pull request that is shown: see [`App::show_change`].
    Change {
        places: Vec<(String, RangeInclusive<usize>)>,
        is_old: bool,
    },
    /// A request, command or program in the Map tab, by its place.
    Way(usize),
    /// A flow or trace from this function on, by its place in the code.
    Start(usize),
    /// In the History tab, like the next one. By one of its transcripts.
    Session(PathBuf),
    Commit(Commit),
    /// In the Security tab, what is below the line with this key.
    List(String),
    /// In the browser.
    Page(String),
    /// Another project, by its key.
    Project(String),
}

impl Open {
    fn go(&self, s: &mut App, tx: &mut Tx) {
        match self {
            Open::File(..) | Open::Function(..) | Open::Both(_) | Open::Places(_) => self.edit(s),
            Open::Change { places, is_old } => s.show_change(places, *is_old, tx),
            Open::Way(way) => s.change_map(|page| page.follow(*way)),
            Open::Start(function) => s.change_map(|page| page.start_at(*function)),
            Open::Session(source) => s.open_session(source.clone()),
            Open::Commit(commit) => s.open_commit(commit.clone()),
            Open::List(key) => s.toggle_list(key),
            Open::Page(address) => s.browse_to(address.clone()),
            Open::Project(key) => s.select(key.clone()),
        }
    }

    fn edit(&self, s: &mut App) {
        match self {
            Open::File(path) => s.edit_file(path),
            Open::Function(path, line) => s.edit_line(path, *line),
            Open::Both(paths) => s.edit_both(paths),
            Open::Places(places) => s.edit_places(places),
            _ => {}
        }
    }
}

/// A line of a list.
pub struct Entry {
    pub name: String,
    /// Where that is, in a few words.
    pub place: String,
    /// Instead of where: what is written there.
    pub code: Option<String>,
    pub value: String,
    /// Length of the bar, up to 1.
    pub share: f32,
    pub color: Color,
    /// How the bar goes on in another color.
    pub more: Option<(f32, Color)>,
    pub about: String,
    /// In front of the value.
    pub chart: Option<El>,
    pub open: Open,
}

impl Entry {
    pub fn file(path: &str, share: f32, k: &Kit) -> Entry {
        let (folder, name) = split(path);
        Entry {
            name: name.into(),
            place: folder.into(),
            code: None,
            value: String::new(),
            share,
            color: k.c.icon_muted,
            more: None,
            about: path.into(),
            chart: None,
            open: Open::File(path.into()),
        }
    }

    pub fn function(place: &Place, share: f32, color: Color) -> Entry {
        let Place { path, function } = place;
        Entry {
            name: function.name.clone(),
            place: path.clone(),
            code: None,
            value: String::new(),
            share,
            color,
            more: None,
            about: format!(
                "{}\n{path}, line {}\n{}, complexity {}, cognitive {}",
                function.name,
                function.line,
                lines(function.lines),
                function.complexity,
                function.cognitive
            ),
            chart: None,
            open: Open::Function(path.clone(), function.line),
        }
    }

    /// The name, and behind it the code or else the place.
    fn words(name: String, place: String, code: Option<String>, k: &Kit) -> El {
        // In a small window, only the place gives way until there is none left.
        let name = text(name).font(k.ty.body).color(k.c.text_base).truncate();
        let name = name.max_w_full().shrink_by(0.0);
        let place = match code {
            Some(code) => text(code).truncate(),
            // The end of a path says more than its beginning.
            None => text(place).truncate_head(),
        };
        let place = place.font(k.ty.small).color(k.c.text_faint);
        let place = place.min_w(0.0).shrink();
        row().grow(1.0).min_w(0.0).items_center().gap(10.0).child(name).child(place)
    }

    /// What is behind the words.
    fn bar(&self, k: &Kit) -> El {
        let pieces = [Some((self.share, self.color)), self.more].into_iter().flatten();
        let pieces = pieces.map(|(share, color)| {
            el().w_frac(share.clamp(0.0, 1.0)).h_full().fill(color.alpha(0.22)).radius(k.radius.sm)
        });
        row().absolute(0.0, 0.0).w_full().h_full().children(pieces)
    }

    pub fn build(self, key: String, k: &Kit) -> El {
        let bar = self.bar(k);
        let words = Entry::words(self.name.clone(), self.place, self.code, k);
        let value = text(self.value).font(k.ty.small).color(k.c.text_muted).truncate().min_w(0.0).shrink();
        // All as wide, so that the charts are below each other.
        let width = if self.chart.is_some() { k.text_size(56.0) } else { 0.0 };
        let value = row().min_w(width).max_w_frac(0.6).shrink_by(0.0).justify_end().child(value);
        let chart = self.chart.map(|chart| row().w_frac(0.4).h_full().px(6.0).child(chart));
        let open = self.open;
        row()
            .key(key)
            .w_full()
            .h(k.text_size(28.0))
            .px(8.0)
            .items_center()
            .gap(12.0)
            .radius(k.radius.sm)
            .hover_fill(k.c.hover)
            .cursor(Cursor::Pointer)
            .role("link")
            .label(self.name)
            .help(self.about)
            .on_press(move |s: &mut App, tx: &mut Tx| open.go(s, tx))
            .child(bar)
            .child(words)
            .children(chart)
            .child(value)
    }
}

/// The first of them, with a button for the others.
pub fn entries(key: &'static str, entries: Vec<Entry>, page: &InsightsPage, k: &Kit) -> El {
    let whole = page.whole.contains(key);
    let more = entries.len().saturating_sub(FIRST);
    let shown = entries.into_iter().take(if whole { usize::MAX } else { FIRST });
    let rows = shown.enumerate().map(|(i, entry)| entry.build(format!("{key}-{i}"), k));
    let list = col().w_full().gap(2.0).children(rows);
    let button = (more > 0).then(|| {
        let label = if whole { "Show less".into() } else { format!("Show {more} more") };
        let toggle = move |s: &mut App| {
            if let Some(page) = &mut s.insights
                && !page.whole.remove(key)
            {
                page.whole.insert(key);
            }
        };
        let button = Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
        row().pt(2.0).child(button.on_press(toggle).build(k).key(format!("more-{key}")))
    });
    list.children(button)
}

fn functions(places: &[Place], size: fn(&Function) -> usize, limits: [usize; 3], k: &Kit) -> Vec<Entry> {
    let most = places.first().map_or(0, |place| size(&place.function));
    let entries = places.iter().map(|place| {
        let size = size(&place.function);
        let color = class_colors(k)[class(size, limits)];
        Entry { value: number(size), ..Entry::function(place, share(size, most), color) }
    });
    entries.collect()
}

/// Only what is too long or complex has a color.
pub fn class_colors(k: &Kit) -> [Color; 4] {
    [k.c.icon_muted.alpha(0.25), k.c.icon_muted.alpha(0.6), k.c.warning.icon, k.c.danger.icon]
}

/// How much code is in functions of each class. `what` is measured there.
fn classes(classes: &[usize; 4], limits: [usize; 3], what: &str, k: &Kit) -> El {
    let [first, second, third] = limits;
    let names = [
        format!("up to {first}"),
        format!("{}–{second}", first + 1),
        format!("{}–{third}", second + 1),
        format!("over {third}"),
    ];
    let parts = names.into_iter().zip(classes).zip(class_colors(k));
    let parts =
        parts.map(|((name, lines), color)| (format!("{name} {what}").trim_end().into(), *lines, color));
    shares(parts.collect(), k)
}

fn languages(languages: &[Language], k: &Kit) -> El {
    let color = |i: usize| k.c.icon_accent.alpha([1.0, 0.65, 0.42, 0.26, 0.14][i]);
    let (own, others) = languages.split_at(languages.len().min(LANGUAGES));
    let mut parts: Vec<_> =
        own.iter().enumerate().map(|(i, l)| (l.name.to_owned(), l.lines, color(i))).collect();
    match others {
        [] => {}
        [one] => parts.push((one.name.into(), one.lines, color(LANGUAGES))),
        _ => parts.push(("others".into(), others.iter().map(|l| l.lines).sum(), color(LANGUAGES))),
    }
    shares(parts, k)
}

/// One bar of parts with their lines of code, and below it what each color stands for.
fn shares(mut parts: Vec<(String, usize, Color)>, k: &Kit) -> El {
    let all = parts.iter().map(|(_, lines, _)| lines).sum();
    parts.retain(|(_, lines, _)| *lines > 0);
    let bar = parts.iter().map(|(name, lines, color)| {
        let about = format!("{name}: {}", words::lines(*lines));
        el().grow(*lines as f32).min_w(2.0).h_full().fill(*color).role("img").label(about.clone()).help(about)
    });
    let bar = row().w_full().h(10.0).gap(2.0).children(bar);
    let names = parts.iter().map(|(name, lines, color)| {
        let share = percent(*lines, all).unwrap_or_default();
        (*color, format!("{name}: {share}"))
    });
    col().w_full().gap(8.0).py(4.0).child(bar).child(legend(names, k))
}

fn legend(names: impl IntoIterator<Item = (Color, String)>, k: &Kit) -> El {
    let names = names.into_iter().map(|(color, name)| {
        let mark = el().size(8.0, 8.0).radius(2.0).fill(color);
        row().items_center().gap(6.0).child(mark).child(small(&name, k).single_line())
    });
    row().w_full().flex_wrap().gap(14.0).children(names)
}

fn or_top(folder: &str) -> &str {
    if folder.is_empty() { "top folder" } else { folder }
}

pub fn share(value: usize, most: usize) -> f32 {
    value as f32 / most.max(1) as f32
}

/// Like [`spell`], below a chart.
fn short(from: Date, step: Step) -> String {
    let format = if step == Step::Month { "%b %Y" } else { "%-d %b" };
    from.strftime(format).to_string()
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}
