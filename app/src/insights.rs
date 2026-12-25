//! The Insights tab: what the code and its history tell about where work is hard. The lists have a bar behind
//! each line, because lengths side by side are what one compares best. See decision 49.

use std::collections::HashSet;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rune::{Color, Cursor, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner};
use sidestack_core::describe::count;
use sidestack_core::git::Commit;
use sidestack_core::insights::{
    BULK, CHANGES, COMPLEXITIES, Coupled, Function, History, Insights, LENGTHS, LONG, Language, MOST, Place,
    Rewritten, Span, Step, class,
};

use crate::state::App;
use crate::view::{paragraph, section, small};

/// Lines of a list before the user asks for more.
const FIRST: usize = 5;
/// Languages with a color of their own.
const LANGUAGES: usize = 4;
/// Height of the bars for each day, week or month.
const BARS: f32 = 96.0;

#[derive(Default)]
pub struct Page {
    /// Number of the request whose answer is awaited or shown.
    pub request: u32,
    /// `None` until the code was read, or why it can't be.
    pub read: Option<Result<Insights, String>>,
    /// Lists to show in full, by key.
    whole: HashSet<&'static str>,
}

pub fn page(s: &App, k: &Kit) -> El {
    let Some(page) = &s.insights else { return col() };
    match &page.read {
        None => {
            let note = paragraph("Reading the code…", k.c.text_muted, k);
            row().items_center().gap(10.0).child(Spinner::new().build(k)).child(note)
        }
        Some(Err(why)) => paragraph(&format!("Can't read the code: {why}"), k.c.danger.fg, k),
        Some(Ok(read)) if read.files == 0 => {
            paragraph("There is no code here in a language that Sidestack knows.", k.c.text_muted, k)
        }
        Some(Ok(read)) => {
            let body = col().w_full().gap(36.0).children(code(page, read, k));
            match &read.history {
                Some(history) if history.commits >= CHANGES => body.children(work(page, history, k)),
                history => {
                    let commits = history.as_ref().map_or(0, |history| history.commits);
                    let note = format!(
                        "What the history tells shows here after {CHANGES} commits that change code. So far, \
                         there {}.",
                        match commits {
                            0 => "is none".into(),
                            1 => "is 1".into(),
                            n => format!("are {n}"),
                        }
                    );
                    body.child(small(&note, k).key("no-history"))
                }
            }
        }
    }
}

/// What the code tells as it is now.
fn code(page: &Page, read: &Insights, k: &Kit) -> Vec<El> {
    let mut size = format!("{} of code", lines(read.lines));
    if read.tests > 0 {
        size += &format!(" and {} of tests", lines(read.tests));
    }
    size += &format!(", in {}.", files(read.files));
    let mut about = "Without empty lines and comments. Tests are left out of everything below.".to_owned();
    // A few lines of one aren't worth the words.
    let counted = read.languages.iter().filter(|l| !l.is_parsed && l.lines * 100 >= read.lines);
    let counted: Vec<&str> = counted.map(|language| language.name).collect();
    if !counted.is_empty() {
        about += &format!(" Of {}, only the lines are counted, with comments.", list(&counted));
    }
    let most = read.largest.first().map_or(0, |(_, lines)| *lines);
    let largest = read.largest.iter().map(|(path, lines)| {
        let about = format!("{path}\n{}", self::lines(*lines));
        Entry { value: number(*lines), about, ..Entry::file(path, share(*lines, most), k) }
    });
    let mut parts = vec![part(
        "Size",
        &size,
        &about,
        [languages(&read.languages, k), self::entries("largest", largest.collect(), page, k)],
        k,
    )];
    if read.longest.is_empty() {
        return parts;
    }

    let share_above = |classes: &[usize; 4]| {
        percent(classes[2] + classes[3], classes.iter().sum())
            .map(|p| format!("{p} of the code in functions"))
    };
    let length = match share_above(&read.lengths) {
        Some(share) => format!("{share} is in long ones, with more than {LONG} lines."),
        None => format!("No function has more than {LONG} lines."),
    };
    let entries = functions(&read.longest, |f| f.lines, LENGTHS, k);
    let about = "The bar shows how much code is in functions of each length.";
    let bar = classes(&read.lengths, LENGTHS, "lines", k);
    parts.push(part("Function length", &length, about, [bar, self::entries("longest", entries, page, k)], k));

    let limit = COMPLEXITIES[1];
    let complexity = match share_above(&read.complexities) {
        Some(share) => format!("{share} is in complex ones, with a complexity above {limit}."),
        None => format!("No function has a complexity above {limit}."),
    };
    let entries = functions(&read.most_complex, |f| f.complexity, COMPLEXITIES, k);
    let about = "Cyclomatic complexity: one more than the decisions in a function, such as if, case, loops and \
                 “and”. It takes about as many tests to try each of them.";
    let bar = classes(&read.complexities, COMPLEXITIES, "", k);
    parts.push(part("Complexity", &complexity, about, [bar, self::entries("complex", entries, page, k)], k));
    parts
}

/// What the commits tell.
fn work(page: &Page, history: &History, k: &Kit) -> Vec<El> {
    let (from, to) = (day(history.from), day(history.to));
    let when = match from == to {
        true => format!("on {}", date(from)),
        false => format!("between {} and {}", date(from), date(to)),
    };
    let commits = count(history.commits, "commit");
    let period = format!(
        "From here on, it is about {commits} {when}. Those that change more than {BULK} files are left out."
    );
    vec![
        small(&period, k).key("period"),
        hotspots(page, &history.hotspots, k),
        rewritten(page, &history.rewritten, k),
        fixes(page, history, k),
        coupled(page, &history.coupled, k),
        focus(history, k),
    ]
}

fn hotspots(page: &Page, hotspots: &[(Place, usize)], k: &Kit) -> El {
    let conclusion = match hotspots {
        [] => format!("No long function is in a file that changed {CHANGES} times or more."),
        [(worst, _), ..] => {
            format!("Making {} in {} simpler would help most.", worst.function.name, split(&worst.path).1)
        }
    };
    let cost = |(place, changes): &(Place, usize)| place.function.lines * changes;
    let most = hotspots.first().map_or(0, cost);
    let entries = hotspots.iter().map(|hotspot| {
        let (place, changes) = hotspot;
        let entry = Entry::function(place, share(cost(hotspot), most), k.c.danger.icon);
        let value = format!("{} × {changes}", number(place.function.lines));
        let about = format!(
            "{}\n{}, complexity {}\nIts file changed {}.",
            entry.about,
            lines(place.function.lines),
            place.function.complexity,
            times(*changes)
        );
        Entry { value, about, ..entry }
    });
    let about = "Long functions in files that change often: they are read again and again. The numbers are the \
                 lines of the function and the changes of its file.";
    let about = if hotspots.is_empty() { "" } else { about };
    part("Hotspots", &conclusion, about, [self::entries("hotspots", entries.collect(), page, k)], k)
}

fn rewritten(page: &Page, rewritten: &[Rewritten], k: &Kit) -> El {
    let whole = rewritten.iter().filter(|file| file.share() >= 1.0).count();
    let conclusion = match (rewritten, whole) {
        ([], _) => format!("No file that changed {CHANGES} times or more had lines replaced."),
        (_, 0) => "No file was rewritten as a whole.".into(),
        (_, 1) => "1 file had more lines replaced than it has now.".into(),
        (_, n) => format!("{n} files had more lines replaced than they have now."),
    };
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
    part("Relative churn", &conclusion, about, [self::entries("rewritten", entries.collect(), page, k)], k)
}

fn fixes(page: &Page, history: &History, k: &Kit) -> El {
    let conclusion = match (history.fixes, history.fixed.len()) {
        (0, _) => "No commit says that it fixes a bug.".into(),
        (n, 0) => format!("{} a bug, and no file was part of more than one.", fix(n)),
        (n, files) => format!("{} a bug. {} part of more than one.", fix(n), were(files)),
    };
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
    part("Past bug fixes", &conclusion, about, [self::entries("fixed", entries.collect(), page, k)], k)
}

fn fix(count: usize) -> String {
    if count == 1 { "1 commit fixes".into() } else { format!("{} commits fix", number(count)) }
}

fn were(files: usize) -> String {
    if files == 1 { "1 file was".into() } else { format!("{files} files were") }
}

fn coupled(page: &Page, coupled: &[Coupled], k: &Kit) -> El {
    let apart = coupled.iter().filter(|pair| pair.is_apart()).count();
    let conclusion = match (coupled.len(), apart) {
        (0, _) => "No two files often change together.".into(),
        (1, 0) => "1 pair of files often changes together. Both are in the same folder.".into(),
        (1, _) => "1 pair of files often changes together, in different folders.".into(),
        (n, 0) => format!("{n} pairs of files often change together, each in the same folder."),
        (n, apart) => {
            format!("{n} pairs of files often change together, {apart} of them in different folders.")
        }
    };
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
            share: pair.share,
            color: if pair.is_apart() { k.c.warning.icon } else { k.c.icon_muted },
            about: format!(
                "{one}\n{other}\nChanged together {}, {percent} of their changes.",
                times(pair.together)
            ),
            chart: None,
            open: Open::Both(pair.paths.clone()),
        }
    });
    let about = "How many of their changes were in the same commits. Yellow pairs are in different folders, where \
                 it is easy to forget the other one. A click opens both.";
    let about = if coupled.is_empty() { "" } else { about };
    let list = self::entries("coupled", entries.collect(), page, k);
    part("Change coupling", &conclusion, about, [list], k)
}

fn focus(history: &History, k: &Kit) -> El {
    let conclusion = match history.latest_and_usual() {
        Some((latest, usual)) => {
            let (latest_files, usual_files) = (latest.spread.round(), usual.round());
            let compared = match (latest.spread, usual) {
                (now, usual) if now > usual * 1.5 => "More scattered than usual",
                (now, usual) if now * 1.5 < usual => "More focused than usual",
                _ => "As focused as usual",
            };
            format!(
                "{compared}: {}, work was spread over about {latest_files}, usually over {usual_files}.",
                spell(latest.from, history.step),
                latest_files = files(latest_files as usize),
            )
        }
        None => "There is too little to compare with yet.".into(),
    };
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
    part("Focus", &conclusion, about, [chart, legend], k)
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

fn day(time: Timestamp) -> Date {
    time.to_zoned_datetime(TimeZone::system()).date()
}

/// A title, what it comes to, how to read it if there is something to read, and the rest.
fn part(title: &str, conclusion: &str, about: &str, content: impl IntoIterator<Item = El>, k: &Kit) -> El {
    let words = col().w_full().gap(4.0).child(paragraph(conclusion, k.c.text_base, k));
    let words = words.children((!about.is_empty()).then(|| small(about, k)));
    let content = [words].into_iter().chain(content).collect();
    section(title, content, k).key(format!("insight-{title}"))
}

/// What a click on a line opens in nvim.
#[derive(Clone)]
enum Open {
    File(String),
    /// At this line.
    Function(String, usize),
    Both([String; 2]),
}

/// A line of a list.
struct Entry {
    name: String,
    /// Where that is, in a few words.
    place: String,
    value: String,
    /// Length of the bar, up to 1.
    share: f32,
    color: Color,
    about: String,
    /// In front of the value.
    chart: Option<El>,
    open: Open,
}

impl Entry {
    fn file(path: &str, share: f32, k: &Kit) -> Entry {
        let (folder, name) = split(path);
        Entry {
            name: name.into(),
            place: folder.into(),
            value: String::new(),
            share,
            color: k.c.icon_muted,
            about: path.into(),
            chart: None,
            open: Open::File(path.into()),
        }
    }

    fn function(place: &Place, share: f32, color: Color) -> Entry {
        let Place { path, function } = place;
        Entry {
            name: function.name.clone(),
            place: path.clone(),
            value: String::new(),
            share,
            color,
            about: format!("{}\n{path}, line {}", function.name, function.line),
            chart: None,
            open: Open::Function(path.clone(), function.line),
        }
    }

    fn build(self, key: String, k: &Kit) -> El {
        let bar = el().absolute(0.0, 0.0).w_frac(self.share.clamp(0.0, 1.0)).h_full();
        let bar = bar.fill(self.color.alpha(0.22)).radius(k.radius.sm);
        // In a small window, only the place gives way until there is none left.
        let name = text(self.name.clone()).font(k.ty.body).color(k.c.text_base).truncate();
        let name = name.max_w_full().shrink_by(0.0);
        // The end of a path says more than its beginning.
        let place = text(self.place).font(k.ty.small).color(k.c.text_faint).truncate_head();
        let place = place.min_w(0.0).shrink();
        let words = row().grow(1.0).min_w(0.0).items_center().gap(10.0).child(name).child(place);
        let value = text(self.value).font(k.ty.small).color(k.c.text_muted).single_line().shrink_by(0.0);
        // All as wide, so that the charts are below each other.
        let width = if self.chart.is_some() { k.text_size(56.0) } else { 0.0 };
        let value = row().min_w(width).shrink_by(0.0).justify_end().child(value);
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
            .on_press(move |s: &mut App| match &open {
                Open::File(path) => s.edit_file(path),
                Open::Function(path, line) => s.edit_line(path, *line),
                Open::Both(paths) => s.edit_both(paths),
            })
            .child(bar)
            .child(words)
            .children(chart)
            .child(value)
    }
}

/// The first of them, with a button for the others.
fn entries(key: &'static str, entries: Vec<Entry>, page: &Page, k: &Kit) -> El {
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
        let entry = Entry::function(place, share(size, most), class_colors(k)[class(size, limits)]);
        let about = format!(
            "{}\n{}, complexity {}",
            entry.about,
            lines(place.function.lines),
            place.function.complexity
        );
        Entry { value: number(size), about, ..entry }
    });
    entries.collect()
}

/// Only what is too long or complex has a color.
fn class_colors(k: &Kit) -> [Color; 4] {
    [k.c.icon_muted.alpha(0.25), k.c.icon_muted.alpha(0.6), k.c.warning.icon, k.c.danger.icon]
}

/// How much code is in functions of each class. `what` is measured there.
fn classes(classes: &[usize; 4], limits: [usize; 3], what: &str, k: &Kit) -> El {
    let [first, second, third] = limits;
    let names = [
        format!("1–{first}"),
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
        let about = format!("{name}: {}", self::lines(*lines));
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

/// The folder and the name of a file.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn or_top(folder: &str) -> &str {
    if folder.is_empty() { "top folder" } else { folder }
}

fn share(value: usize, most: usize) -> f32 {
    value as f32 / most.max(1) as f32
}

/// `None` for nothing. What is less than one still shows as something.
fn percent(part: usize, all: usize) -> Option<String> {
    let percent = 100.0 * part as f32 / all.max(1) as f32;
    (part > 0).then(|| if percent < 1.0 { "<1 %".into() } else { format!("{percent:.0} %") })
}

/// With a comma between thousands.
fn number(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn lines(count: usize) -> String {
    format!("{} line{}", number(count), if count == 1 { "" } else { "s" })
}

fn files(count: usize) -> String {
    format!("{} file{}", number(count), if count == 1 { "" } else { "s" })
}

fn times(count: usize) -> String {
    if count == 1 { "once".into() } else { format!("{count} times") }
}

/// Names with commas and an "and".
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).into(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn date(date: Date) -> String {
    date.strftime("%-d %b %Y").to_string()
}

/// The time that begins with this day, within a sentence.
fn spell(from: Date, step: Step) -> String {
    match step {
        Step::Day => from.strftime("on %-d %b").to_string(),
        Step::Week => from.strftime("in the week from %-d %b").to_string(),
        Step::Month => from.strftime("in %B %Y").to_string(),
    }
}

/// The same below a chart.
fn short(from: Date, step: Step) -> String {
    let format = if step == Step::Month { "%b %Y" } else { "%-d %b" };
    from.strftime(format).to_string()
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_lists_are_easy_to_read() {
        let numbers = [0, 999, 1000, 12_345, 1_234_567].map(number);
        assert_eq!(numbers, ["0", "999", "1,000", "12,345", "1,234,567"]);
        assert_eq!(
            [(0, 9), (1, 900), (1, 3), (3, 3)].map(|(part, all)| percent(part, all).unwrap_or_default()),
            ["", "<1 %", "33 %", "100 %"]
        );
        assert_eq!([&["A"][..], &["A", "B"], &["A", "B", "C"]].map(list), ["A", "A and B", "A, B and C"]);
    }
}
