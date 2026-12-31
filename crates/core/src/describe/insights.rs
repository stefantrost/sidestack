//! What each part of the insights comes to, in a sentence.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::count;
use crate::insights::{BULK, Copied, Coupled, History, Insights, Rewritten, Step};
use crate::scope::{CHANGES, COGNITIVE, COMPLEXITIES, LENGTHS};
use crate::trend::{Change, Measure, Trend};

pub fn size(read: &Insights) -> String {
    let tests = match read.tests {
        0 => String::new(),
        tests => format!(" and {} of tests", lines(tests)),
    };
    format!("{} of code{tests}, in {}.", lines(read.now.lines), files(read.files))
}

pub fn length(read: &Insights) -> String {
    let limit = LENGTHS[1];
    match share_above(&read.now.lengths) {
        Some(share) => format!("{share} is in long ones, with more than {limit} lines."),
        None => format!("No function has more than {limit} lines."),
    }
}

pub fn complexity(read: &Insights) -> String {
    let limit = COMPLEXITIES[1];
    match share_above(&read.now.complexities) {
        Some(share) => format!("{share} is in complex ones, with a complexity above {limit}."),
        None => format!("No function has a complexity above {limit}."),
    }
}

pub fn cognitive(read: &Insights) -> String {
    let limit = COGNITIVE[1];
    match share_above(&read.now.cognitive) {
        Some(share) => {
            format!("{share} is in ones that are hard to follow, with a cognitive complexity above {limit}.")
        }
        None => format!("No function has a cognitive complexity above {limit}."),
    }
}

pub fn copies(read: &Insights) -> String {
    let differ = read.copies.iter().filter(|copy| copy.differs()).count();
    let pieces = match (read.copies.len(), differ) {
        (0, _) => return "No code is there more than once.".into(),
        (1, 0) => "1 piece of code is there more than once.".into(),
        (1, _) => "1 piece of code is there more than once, with differences.".into(),
        (n, 0) => format!("{} pieces of code are there more than once.", number(n)),
        (n, differ) => {
            let (all, differ) = (number(n), number(differ));
            format!("{all} pieces of code are there more than once, {differ} of them with differences.")
        }
    };
    match percent(read.now.copied, read.now.lines) {
        Some(share) => format!("{pieces} Exact copies are {share} of all lines."),
        None => pieces,
    }
}

/// How much of the longest place is in the others.
pub fn copied(copy: &Copied) -> String {
    if copy.differs() { format!("{} of {} lines", copy.lines, copy.of) } else { lines(copy.lines) }
}

pub fn ignored(read: &Insights) -> String {
    match read.ignored.as_ref().map(Vec::len) {
        None => "This can't be told for the languages here.".into(),
        Some(0) => "No error is ignored without a word.".into(),
        Some(1) => "1 place goes on after an error without a word.".into(),
        Some(n) => format!("{} places go on after an error without a word.", number(n)),
    }
}

/// How it was before, to say behind how it is now.
pub fn trend(trend: &Trend) -> String {
    let (from, first) = trend.first();
    let when = date(day(from));
    let was = match trend.measure {
        Measure::Lines | Measure::Ignored => level(trend.measure, first),
        Measure::Linked => format!("{first:.1}"),
        // Nothing has said yet what it is a share of.
        _ if trend.now == 0.0 => level(trend.measure, first),
        _ => share(first).unwrap_or_else(|| "0 %".into()),
    };
    match (trend.measure, trend.change()) {
        _ if trend.is_same() => format!("Hardly changed since {when}."),
        (Measure::Lines, _) => format!("It was {was} on {when}."),
        // How it is now isn't said anywhere else.
        (Measure::Ignored, change) => {
            format!("{}: it was {was} on {when}, and is {:.1} now.", better(change), trend.now)
        }
        (_, change) => format!("{}: it was {was} on {when}.", better(change)),
    }
}

fn better(change: Change) -> &'static str {
    if change == Change::Better { "Better" } else { "Worse" }
}

/// The highest and the lowest it was.
pub fn range(trend: &Trend) -> String {
    let by_value = |a: &&(Timestamp, f32), b: &&(Timestamp, f32)| a.1.total_cmp(&b.1);
    let said = |at: Option<&(Timestamp, f32)>| {
        at.map(|(time, value)| format!("{} on {}", level(trend.measure, *value), date(day(*time))))
    };
    let (most, least) = (trend.past.iter().max_by(by_value), trend.past.iter().min_by(by_value));
    let now = level(trend.measure, trend.now);
    format!(
        "Most: {}\nLeast: {}\nNow: {now}",
        said(most).unwrap_or_default(),
        said(least).unwrap_or_default()
    )
}

fn level(measure: Measure, value: f32) -> String {
    let share = || share(value).unwrap_or_else(|| "0 %".into());
    match measure {
        Measure::Lines => lines(value as usize),
        Measure::Long | Measure::Complex | Measure::Hard => format!("{} of the code in functions", share()),
        Measure::Copied => format!("{} of all lines", share()),
        Measure::Ignored => format!("{value:.1} in 1,000 lines"),
        Measure::Looped => format!("{} of all modules", share()),
        Measure::Linked => format!("{value:.1} others for each module"),
        Measure::Reach => format!("{} of a package", share()),
    }
}

/// How much is in the upper two classes.
fn share_above(classes: &[usize; 4]) -> Option<String> {
    let share = percent(classes[2] + classes[3], classes.iter().sum())?;
    Some(format!("{share} of the code in functions"))
}

/// The history, or a note why it tells nothing yet.
pub fn history(read: &Insights) -> Result<&History, String> {
    let commits = match &read.history {
        Some(history) if history.commits >= CHANGES => return Ok(history),
        history => history.as_ref().map_or(0, |history| history.commits),
    };
    let so_far = match commits {
        0 => "is none".into(),
        1 => "is 1".into(),
        n => format!("are {n}"),
    };
    Err(format!(
        "What the history tells shows here after {CHANGES} commits that change code. So far, there {so_far}."
    ))
}

/// What the history is about.
pub fn period(history: &History) -> String {
    let (from, to) = (day(history.from), day(history.to));
    let when = match from == to {
        true => format!("on {}", date(from)),
        false => format!("between {} and {}", date(from), date(to)),
    };
    let commits = count(history.commits, "commit");
    format!(
        "From here on, it is about {commits} {when}. Those that change more than {BULK} files are left out."
    )
}

pub fn hotspots(history: &History) -> String {
    match &history.hotspots[..] {
        [] => "No function that takes work to follow was changed more than once.".into(),
        [(worst, _), ..] => {
            format!("Making {} in {} simpler would help most.", worst.function.name, split(&worst.path).1)
        }
    }
}

pub fn churn(rewritten: &[Rewritten]) -> String {
    match (rewritten, rewritten.iter().filter(|file| file.share() >= 1.0).count()) {
        ([], _) => format!("No file that changed {CHANGES} times or more had lines replaced."),
        (_, 0) => "No file was rewritten as a whole.".into(),
        (_, 1) => "1 file had more lines replaced than it has now.".into(),
        (_, n) => format!("{n} files had more lines replaced than they have now."),
    }
}

pub fn fixes(history: &History) -> String {
    let fix = |n: usize| if n == 1 { "1 commit fixes".into() } else { format!("{} commits fix", number(n)) };
    let were = |n: usize| if n == 1 { "1 file was".into() } else { format!("{n} files were") };
    match (history.fixes, history.fixed.len()) {
        (0, _) => "No commit says that it fixes a bug.".into(),
        (n, 0) => format!("{} a bug, and no file was part of more than one.", fix(n)),
        (n, files) => format!("{} a bug. {} part of more than one.", fix(n), were(files)),
    }
}

pub fn coupling(coupled: &[Coupled]) -> String {
    match (coupled.len(), coupled.iter().filter(|pair| pair.is_apart()).count()) {
        (0, _) => "No two files often change together.".into(),
        (1, 0) => "1 pair of files often changes together. Both are in the same folder.".into(),
        (1, _) => "1 pair of files often changes together, in different folders.".into(),
        (n, 0) => format!("{n} pairs of files often change together, each in the same folder."),
        (n, apart) => {
            format!("{n} pairs of files often change together, {apart} of them in different folders.")
        }
    }
}

pub fn focus(history: &History) -> String {
    let Some((latest, usual)) = history.latest_and_usual() else {
        return "There is too little to compare with yet.".into();
    };
    let compared = match latest.spread {
        now if now > usual * 1.5 => "More scattered than usual",
        now if now * 1.5 < usual => "More focused than usual",
        _ => "As focused as usual",
    };
    format!(
        "{compared}: {}, work was spread over about {}, usually over {}.",
        spell(latest.from, history.step),
        files(latest.spread.round() as usize),
        usual.round()
    )
}

/// The folder and the name of a file.
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// `None` for nothing. What is less than one still shows as something.
pub fn percent(part: usize, all: usize) -> Option<String> {
    share(part as f32 / all.max(1) as f32)
}

pub(super) fn share(share: f32) -> Option<String> {
    let percent = 100.0 * share;
    (share > 0.0).then(|| if percent < 1.0 { "<1 %".into() } else { format!("{percent:.0} %") })
}

/// With a comma between thousands.
pub fn number(number: usize) -> String {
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

pub fn lines(count: usize) -> String {
    format!("{} line{}", number(count), if count == 1 { "" } else { "s" })
}

pub fn files(count: usize) -> String {
    format!("{} file{}", number(count), if count == 1 { "" } else { "s" })
}

pub fn times(count: usize) -> String {
    if count == 1 { "once".into() } else { format!("{count} times") }
}

pub fn day(time: Timestamp) -> Date {
    time.to_zoned_datetime(TimeZone::system()).date()
}

pub fn date(date: Date) -> String {
    date.strftime("%-d %b %Y").to_string()
}

/// The time that begins with this day, within a sentence.
pub fn spell(from: Date, step: Step) -> String {
    match step {
        Step::Day => from.strftime("on %-d %b").to_string(),
        Step::Week => from.strftime("in the week from %-d %b").to_string(),
        Step::Month => from.strftime("in %B %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trend_says_what_it_is_a_share_of_only_when_nothing_else_does() {
        let time: Timestamp = "2026-12-22T12:00:00Z".parse().unwrap();
        let words = |measure, first, now| trend(&Trend { measure, past: vec![(time, first)], now });
        assert_eq!(words(Measure::Hard, 0.08, 0.02), "Better: it was 8 % on 22 Dec 2026.");
        assert_eq!(
            words(Measure::Hard, 0.08, 0.0),
            "Better: it was 8 % of the code in functions on 22 Dec 2026."
        );
        assert_eq!(words(Measure::Copied, 0.0, 0.05), "Worse: it was 0 % on 22 Dec 2026.");
        assert_eq!(words(Measure::Copied, 0.05, 0.051), "Hardly changed since 22 Dec 2026.");
        assert_eq!(words(Measure::Lines, 1200.0, 9.0), "It was 1,200 lines on 22 Dec 2026.");
        let errors = "Worse: it was 0.5 in 1,000 lines on 22 Dec 2026, and is 2.0 now.";
        assert_eq!(words(Measure::Ignored, 0.5, 2.0), errors);
        assert_eq!(words(Measure::Linked, 2.04, 3.0), "Worse: it was 2.0 on 22 Dec 2026.");
        assert_eq!(words(Measure::Looped, 0.2, 0.0), "Better: it was 20 % of all modules on 22 Dec 2026.");
        let past = vec![(time, 0.3), (time, 0.1), (time, 0.2)];
        let range = range(&Trend { measure: Measure::Copied, past, now: 0.2 });
        let expected = "Most: 30 % of all lines on 22 Dec 2026\nLeast: 10 % of all lines on 22 Dec 2026\nNow: 20 % of all lines";
        assert_eq!(range, expected);
    }

    #[test]
    fn numbers_are_easy_to_read() {
        let numbers = [0, 999, 1000, 12_345, 1_234_567].map(number);
        assert_eq!(numbers, ["0", "999", "1,000", "12,345", "1,234,567"]);
        assert_eq!(
            [(0, 9), (1, 900), (1, 3), (3, 3)].map(|(part, all)| percent(part, all).unwrap_or_default()),
            ["", "<1 %", "33 %", "100 %"]
        );
    }
}
