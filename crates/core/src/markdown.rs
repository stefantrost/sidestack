//! What plans, tickets and rules are written with in Markdown: headings, checkboxes and code.

/// Tells which lines are code, given all lines in turn.
#[derive(Default)]
pub(crate) struct Fences(Option<&'static str>);

impl Fences {
    /// Whether `line` is code, or starts or ends it.
    pub fn hide(&mut self, line: &str) -> bool {
        let Some(fence) = fence(line) else { return self.0.is_some() };
        self.0 = match self.0 {
            None => Some(fence),
            Some(open) => (open != fence).then_some(open),
        };
        true
    }
}

/// What a block of code starts and ends with.
fn fence(line: &str) -> Option<&'static str> {
    let line = line.trim_start();
    let fence = ["```", "~~~"].into_iter().find(|fence| line.starts_with(fence))?;
    // Code within a line can start it, too.
    (!line.trim_start_matches('`').contains('`')).then_some(fence)
}

pub(crate) fn heading(line: &str) -> Option<(usize, String)> {
    let title = line.trim_start_matches('#');
    let level = line.len() - title.len();
    let title = title.strip_prefix(' ')?.trim().trim_end_matches('#').trim_end();
    (1..=6).contains(&level).then(|| (level, title.replace("**", "").replace('`', "")))
}

/// Whether a checkbox is ticked, and what it says.
pub(crate) fn checkbox(line: &str) -> Option<(bool, &str)> {
    let line = line.trim_start();
    let rest = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))?;
    let (mark, text) = rest.strip_prefix('[')?.split_once(']')?;
    let done = match mark {
        " " => false,
        "x" | "X" => true,
        _ => return None,
    };
    // Otherwise it is a link.
    (text.is_empty() || text.starts_with(' ')).then(|| (done, text.trim()))
}
