//! What an agent is doing or how its last turn went, read from the end of a transcript (Claude Code, omp).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::Result;
use jiff::Timestamp;
use serde::Deserialize;

const TAIL: u64 = 1 << 16;
/// Tools agents ask the user with.
pub(crate) const ASKING: [&str; 2] = ["ask", "AskUserQuestion"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Can't go on without the user's permission or answer.
    Waiting,
    /// Finished its turn with a question.
    Asked,
    /// An error ended its turn.
    Failed,
    Working,
    /// Finished its turn without a question.
    Done,
    /// Open, but wasn't asked anything yet or was stopped by the user.
    Idle,
    Unknown,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    timestamp: Option<Timestamp>,
    custom_type: Option<String>,
    #[serde(default)]
    is_sidechain: bool,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_api_error_message: bool,
    message: Option<Message>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    role: String,
    #[serde(default)]
    content: Content,
    /// omp's. Claude Code spells it differently, and its reasons say nothing of interest.
    stop_reason: Option<String>,
    tool_call_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<Block>),
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    id: Option<String>,
    name: Option<String>,
}

impl Default for Content {
    fn default() -> Content {
        Content::Blocks(Vec::new())
    }
}

impl Content {
    fn blocks(&self) -> &[Block] {
        match self {
            Content::Text(_) => &[],
            Content::Blocks(blocks) => blocks,
        }
    }

    /// The last text in it.
    fn text(&self) -> &str {
        match self {
            Content::Text(text) => text,
            Content::Blocks(blocks) => {
                blocks.iter().rev().find_map(|b| b.text.as_deref()).unwrap_or_default()
            }
        }
    }
}

/// `Working` when the turn isn't over. `None` when nobody said anything yet.
pub(crate) fn last(transcript: &Path) -> Result<Option<(State, Option<Timestamp>)>> {
    let mut file = File::open(transcript)?;
    let length = file.metadata()?.len();
    let mut size = TAIL;
    loop {
        // Transcripts grow to many megabytes, and what counts is mostly at the very end.
        let start = length.saturating_sub(size);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::new();
        file.by_ref().take(length - start).read_to_end(&mut tail)?;
        // The first line may be cut, and then isn't valid JSON.
        let turn = read(tail.rsplit(|b| *b == b'\n'));
        if turn.is_some() || start == 0 {
            return Ok(turn);
        }
        size *= 8;
    }
}

/// Expects the last line first.
fn read<'a>(lines: impl Iterator<Item = &'a [u8]>) -> Option<(State, Option<Timestamp>)> {
    let mut later = Later { answered: Vec::new(), unfinished: State::Working };
    for line in lines {
        let Ok(line) = serde_json::from_slice::<Line>(line) else { continue };
        let time = line.timestamp;
        if let Some(state) = later.state(line) {
            return Some((state, time));
        }
    }
    None
}

/// What the lines below the current one say.
struct Later {
    /// Calls that have a result.
    answered: Vec<String>,
    /// The state of a turn without an end.
    unfinished: State,
}

impl Later {
    /// The state of the turn that `line` is the last word of. `None` when it is none.
    fn state(&mut self, line: Line) -> Option<State> {
        if matches!(line.custom_type.as_deref(), Some("session_exit" | "session_activation")) {
            // omp was closed since, so nothing goes on with what comes before.
            self.unfinished = State::Idle;
            return None;
        }
        let message = line.message.filter(|_| !line.is_sidechain && !line.is_meta)?;
        match message.role.as_str() {
            "toolResult" => {
                self.answered.extend(message.tool_call_id);
                None
            }
            "user" | "developer" => self.after_user(message.content.text().trim_start()),
            "assistant" if line.is_api_error_message => Some(State::Failed),
            "assistant" => Some(self.after_agent(&message)),
            _ => None,
        }
    }

    fn after_user(&self, text: &str) -> Option<State> {
        if text.starts_with("[Request interrupted") {
            return Some(State::Idle);
        }
        // Commands of Claude Code and their output start no turn.
        (!text.starts_with('<')).then_some(self.unfinished)
    }

    fn after_agent(&self, message: &Message) -> State {
        match message.stop_reason.as_deref() {
            Some("error") => return State::Failed,
            Some("aborted") => return State::Idle,
            _ => {}
        }
        let is_call = |block: &&Block| block.kind == "toolCall" || block.kind == "tool_use";
        let mut calls = message.content.blocks().iter().filter(is_call).peekable();
        if calls.peek().is_none() {
            return finished(message.content.text());
        }
        let asks = |call: &Block| {
            call.name.as_deref().is_some_and(|name| ASKING.contains(&name))
                && call.id.as_ref().is_none_or(|id| !self.answered.contains(id))
        };
        if self.unfinished == State::Working && calls.any(asks) { State::Waiting } else { self.unfinished }
    }
}

/// The state of an agent whose turn ended with `text`. Most questions are asked this way.
pub(crate) fn finished(text: &str) -> State {
    let end = text.trim_end_matches(|c: char| c.is_whitespace() || "*_`\"')”’".contains(c));
    if end.ends_with('?') { State::Asked } else { State::Done }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn state(lines: &[Value]) -> Option<State> {
        let lines: Vec<Vec<u8>> = lines.iter().map(|line| line.to_string().into_bytes()).collect();
        read(lines.iter().rev().map(Vec::as_slice)).map(|(state, _)| state)
    }

    fn omp(stop: &str, content: Value) -> Value {
        json!({"type": "message", "timestamp": "2026-01-02T10:00:00Z",
               "message": {"role": "assistant", "content": content, "stopReason": stop}})
    }

    fn says(text: &str) -> Value {
        json!([{"type": "thinking", "thinking": "Why?"}, {"type": "text", "text": text}])
    }

    fn call(id: &str, name: &str) -> Value {
        json!({"type": "toolCall", "id": id, "name": name, "arguments": {}})
    }

    fn result(id: &str) -> Value {
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id, "content": []}})
    }

    fn user(text: &str) -> Value {
        json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    }

    #[test]
    fn a_turn_ends_well_badly_with_a_question_or_by_the_user() {
        let usage = || json!({"type": "model_usage"});
        assert_eq!(state(&[]), None);
        assert_eq!(
            state(&[user("Go"), omp("stop", says("Done. Why not?\nIt works.")), usage()]),
            Some(State::Done)
        );
        assert_eq!(state(&[omp("stop", says("**Shall I go on?**\n")), usage()]), Some(State::Asked));
        assert_eq!(state(&[omp("error", says(""))]), Some(State::Failed));
        // omp adds results for the calls that were cut off.
        let cut = json!([call("a", "bash")]);
        assert_eq!(state(&[omp("aborted", cut.clone()), result("a")]), Some(State::Idle));
        assert_eq!(state(&[omp("error", cut), result("a")]), Some(State::Failed));
    }

    #[test]
    fn a_turn_goes_on_until_the_agent_stops_calling_tools() {
        let calls = omp("toolUse", json!([call("a", "bash"), call("b", "ask")]));
        assert_eq!(state(&[omp("stop", says("Done.")), user("More")]), Some(State::Working));
        assert_eq!(state(&[calls.clone(), result("b")]), Some(State::Working), "the question was answered");
        assert_eq!(state(&[calls.clone(), result("a")]), Some(State::Waiting));
        // Closed and opened again: nothing goes on.
        let opened = |kind: &str| json!({"type": "custom", "customType": kind});
        let again = [opened("session_exit"), opened("session_activation")];
        assert_eq!(state(&[&[calls][..], &again].concat()), Some(State::Idle));
        assert_eq!(state(&[&[omp("stop", says("Done."))][..], &again].concat()), Some(State::Done));
    }

    #[test]
    fn claude_marks_failures_and_interruptions_its_own_way() {
        let said = |text: &str| {
            json!({"type": "assistant", "message": {"role": "assistant", "stop_reason": "end_turn",
                   "content": [{"type": "text", "text": text}]}})
        };
        let typed = |text: &str| json!({"type": "user", "message": {"role": "user", "content": text}});
        let mut failure = said("API Error: 500. Try again?");
        failure["isApiErrorMessage"] = json!(true);
        assert_eq!(state(&[said("Done."), failure]), Some(State::Failed));
        let command = typed("<command-name>/cost</command-name>");
        assert_eq!(state(&[said("Which one?"), command]), Some(State::Asked));
        assert_eq!(state(&[said("Hm"), typed("[Request interrupted by user]")]), Some(State::Idle));
        let mut helper = said("Is it?");
        helper["isSidechain"] = json!(true);
        assert_eq!(state(&[said("Done."), helper]), Some(State::Done));
    }

    #[test]
    fn the_turn_is_found_before_a_line_longer_than_one_step() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let long = json!({"type": "custom", "data": "x".repeat(3 * TAIL as usize)});
        let text = format!("{}\n{}\n{long}\n", user("Go"), omp("stop", says("Shipped.")));
        std::fs::write(file.path(), text).unwrap();
        let time = "2026-01-02T10:00:00Z".parse().unwrap();
        assert_eq!(last(file.path()).unwrap(), Some((State::Done, Some(time))));
        assert!(last(Path::new("/nowhere")).is_err());
    }
}
