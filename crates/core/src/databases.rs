//! Sessions of agents that keep them in one database: opencode and Hermes.
//!
//! The database holds the sessions of every project. Queries name the folders they are for, so
//! that nothing about other projects is read.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use jiff::Timestamp;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row};
use serde::Deserialize;

use crate::tools::Tool;
use crate::turns::{self, State};

pub struct Database {
    tool: Tool,
    file: PathBuf,
    connection: Connection,
}

/// A session as its database lists it.
pub struct Listed {
    pub id: String,
    pub cwd: PathBuf,
    pub title: Option<String>,
    /// Changes with every message.
    pub modified: u64,
}

pub struct Message {
    pub by_user: bool,
    pub text: String,
    pub time: Option<Timestamp>,
    /// In dollars, when the agent noted it.
    pub cost: Option<f64>,
}

impl Database {
    /// `None` when the agent was never used.
    pub fn open(tool: Tool, home: &Path) -> Result<Option<Database>> {
        let file = home.join(match tool {
            Tool::Opencode => ".local/share/opencode/opencode.db",
            Tool::Hermes => ".hermes/state.db",
            Tool::Claude | Tool::Omp | Tool::Pi => return Ok(None),
        });
        if !file.exists() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection = Connection::open_with_flags(&file, flags)
            .and_then(|c| c.busy_timeout(Duration::from_secs(1)).map(|()| c))
            .with_context(|| format!("can't open {}", file.display()))?;
        Ok(Some(Database { tool, file, connection }))
    }

    /// Stands for a session where others have a transcript.
    pub fn path(&self, id: &str) -> PathBuf {
        self.file.join(id)
    }

    /// Sessions the user had in `dir` and below, without those of subagents.
    pub fn sessions(&self, dir: &Path) -> Result<Vec<Listed>> {
        let query = match self.tool {
            Tool::Opencode => {
                "SELECT id, directory, title, time_updated FROM session_v2
                 WHERE (directory = ?1 OR substr(directory, 1, length(?1) + 1) = ?1 || '/')
                 AND parent_id IS NULL"
            }
            // Compressing a session starts a new one that goes on from it: only the last one counts.
            // Messages from chat apps have no project.
            _ => {
                "SELECT id, cwd, title, (SELECT count(*) FROM messages m WHERE m.session_id = s.id)
                 FROM sessions s
                 WHERE (cwd = ?1 OR substr(cwd, 1, length(?1) + 1) = ?1 || '/')
                 AND source IN ('cli', 'tui', 'desktop', 'acp')
                 AND NOT EXISTS (SELECT 1 FROM sessions c
                                 WHERE c.parent_session_id = s.id AND c.source = s.source)"
            }
        };
        let listed = |row: &Row| {
            Ok(Listed {
                id: row.get(0)?,
                cwd: PathBuf::from(row.get::<_, String>(1)?),
                title: row.get(2)?,
                modified: row.get::<_, i64>(3)?.unsigned_abs(),
            })
        };
        let mut statement = self.connection.prepare(query)?;
        let dir = dir.display().to_string();
        let sessions = statement.query_map([dir], listed)?.collect::<Result<_, _>>()?;
        Ok(sessions)
    }

    /// What the user and the agent wrote, oldest first.
    pub fn messages(&self, id: &str) -> Result<Vec<Message>> {
        let query = match self.tool {
            // Its newer messages have their parts in a table of their own, older ones in themselves.
            Tool::Opencode => {
                "SELECT type, data, time_created,
                     (SELECT group_concat(json_extract(p.data, '$.text'), char(10) ORDER BY p.ordinal)
                      FROM session_part p WHERE p.message_id = m.id AND p.type = 'text')
                 FROM session_message m
                 WHERE session_id = ?1 AND type IN ('user', 'assistant') ORDER BY seq"
            }
            _ => {
                "SELECT role, coalesce(content, ''), CAST(timestamp * 1000 AS INTEGER), NULL FROM messages
                 WHERE session_id = ?1 AND role IN ('user', 'assistant') AND active = 1 ORDER BY id"
            }
        };
        let message = |row: &Row| {
            let content: String = row.get(1)?;
            let parts: Option<String> = row.get(3)?;
            let (own, cost) = if self.tool == Tool::Opencode { opencode(&content) } else { (content, None) };
            Ok(Message {
                by_user: row.get::<_, String>(0)? == "user",
                text: parts.unwrap_or(own),
                time: Timestamp::from_millisecond(row.get(2)?).ok(),
                cost,
            })
        };
        let mut statement = self.connection.prepare(query)?;
        let messages = statement.query_map([id], message)?.collect::<Result<_, _>>()?;
        Ok(messages)
    }

    /// All that is kept of a session, also what its tools printed, in no particular form.
    pub fn everything(&self, id: &str) -> Result<Vec<String>> {
        let query = match self.tool {
            Tool::Opencode => {
                "SELECT data FROM session_message WHERE session_id = ?1
                 UNION ALL SELECT p.data FROM session_part p JOIN session_message m ON m.id = p.message_id
                 WHERE m.session_id = ?1"
            }
            _ => "SELECT coalesce(content, '') FROM messages WHERE session_id = ?1",
        };
        let mut statement = self.connection.prepare(query)?;
        let all = statement.query_map([id], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(all)
    }

    /// What the session used last in `cwd` is doing, and since when. opencode only.
    pub fn state(&self, cwd: &Path) -> Result<Option<(State, Option<Timestamp>)>> {
        let which = "directory = ?1 AND parent_id IS NULL ORDER BY time_updated DESC LIMIT 1";
        self.state_where(which, &cwd.display().to_string())
    }

    /// Like [`Database::state`], for one session.
    pub fn state_of(&self, session: &str) -> Result<Option<State>> {
        if self.tool != Tool::Opencode {
            return Ok(None);
        }
        Ok(self.state_where("id = ?1", session)?.map(|(state, _)| state))
    }

    fn state_where(&self, which: &str, value: &str) -> Result<Option<(State, Option<Timestamp>)>> {
        let query = format!("SELECT id, time_busy, time_idle, idle_outcome FROM session_v2 WHERE {which}");
        type Found = (String, Option<i64>, Option<i64>, Option<String>);
        let found = |row: &Row| -> rusqlite::Result<Found> {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        };
        let found = self.connection.query_row(&query, [value], found).optional()?;
        let Some((id, busy, idle, outcome)) = found else { return Ok(None) };
        let (state, since) = match (busy, idle) {
            (Some(busy), idle) if idle.is_none_or(|idle| busy > idle) => {
                let asks = self.last_parts(&id)?.iter().any(Part::asks);
                (if asks { State::Waiting } else { State::Working }, busy)
            }
            (_, Some(idle)) => {
                let state = match outcome.as_deref() {
                    Some("succeeded") => {
                        let parts = self.last_parts(&id)?;
                        turns::finished(parts.iter().rev().find_map(Part::words).unwrap_or_default())
                    }
                    Some("failed") => State::Failed,
                    _ => State::Idle,
                };
                (state, idle)
            }
            _ => return Ok(None),
        };
        Ok(Some((state, Timestamp::from_millisecond(since).ok())))
    }

    /// What the agent's last message in an opencode session is made of.
    fn last_parts(&self, session: &str) -> Result<Vec<Part>> {
        let query = "SELECT data FROM session_part WHERE message_id =
                         (SELECT id FROM session_message WHERE session_id = ?1 AND type = 'assistant'
                          ORDER BY seq DESC LIMIT 1)
                     ORDER BY ordinal";
        let mut statement = self.connection.prepare(query)?;
        let parts = statement.query_map([session], |row| row.get::<_, String>(0))?;
        let parts = parts.map(|data| Ok(serde_json::from_str(&data?)?));
        parts.collect()
    }
}

/// A part of an opencode message.
#[derive(Deserialize)]
struct Part {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    /// The tool it calls.
    name: Option<String>,
    state: Option<Call>,
}

#[derive(Deserialize)]
struct Call {
    #[serde(default)]
    status: String,
}

impl Part {
    fn words(&self) -> Option<&str> {
        self.text.as_deref().filter(|_| self.kind == "text")
    }

    /// Whether it is a question the user hasn't answered yet.
    fn asks(&self) -> bool {
        self.name.as_deref() == Some("question") && self.state.as_ref().is_some_and(|s| s.status == "running")
    }
}

/// The words an opencode message holds itself, without its reasoning and tool calls, and its cost.
fn opencode(data: &str) -> (String, Option<f64>) {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Data {
        text: String,
        content: Vec<Part>,
        cost: Option<f64>,
    }
    let data: Data = serde_json::from_str(data).unwrap_or_default();
    let parts = data.content.iter().filter_map(Part::words);
    let texts: Vec<&str> = Some(&*data.text).filter(|t| !t.is_empty()).into_iter().chain(parts).collect();
    (texts.join("\n"), data.cost)
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Database {
        fn with(tool: Tool, sql: &str) -> Database {
            let connection = Connection::open_in_memory().unwrap();
            connection.execute_batch(sql).unwrap();
            Database { tool, file: "db".into(), connection }
        }
    }

    #[test]
    fn opencode_works_while_it_was_busy_after_it_was_idle_and_notes_how_it_went() {
        let database = Database::with(
            Tool::Opencode,
            r#"CREATE TABLE session_v2 (id, directory, parent_id, time_updated, time_busy, time_idle, idle_outcome);
             CREATE TABLE session_message (id, session_id, type, seq);
             CREATE TABLE session_part (message_id, ordinal, data);
             INSERT INTO session_v2 VALUES
                ('a', '/old', NULL, 1, NULL, NULL, NULL), ('b', '/first', NULL, 1, 5, NULL, NULL),
                ('c', '/done', NULL, 1, 5, 9, 'succeeded'), ('d', '/again', NULL, 1, 12, 9, 'failed'),
                ('e', '/two', NULL, 1, 12, 9, NULL), ('f', '/two', NULL, 2, 5, 9, 'failed'),
                ('g', '/two', 'f', 3, 12, 9, NULL), ('h', '/stopped', NULL, 1, 5, 9, 'interrupted'),
                ('i', '/asks', NULL, 1, 5, 9, 'succeeded'), ('j', '/choice', NULL, 1, 12, 9, 'succeeded');
             INSERT INTO session_message VALUES
                ('c1', 'c', 'assistant', 1), ('c2', 'c', 'assistant', 2), ('c3', 'c', 'idle', 3),
                ('i1', 'i', 'assistant', 1), ('d1', 'd', 'assistant', 1), ('j1', 'j', 'assistant', 1);
             INSERT INTO session_part VALUES
                ('c1', 0, '{"type": "text", "text": "Shall I?"}'), ('c2', 0, '{"type": "text", "text": "Done."}'),
                ('i1', 1, '{"type": "text", "text": "Go on?"}'), ('i1', 0, '{"type": "text", "text": "Hm."}'),
                ('d1', 0, '{"type": "tool", "name": "question", "state": {"status": "completed"}}'),
                ('j1', 0, '{"type": "tool", "name": "question", "state": {"status": "running"}}');"#,
        );
        let state = |dir: &str| database.state(Path::new(dir)).unwrap().map(|(state, _)| state);
        assert_eq!((state("/old"), state("/none")), (None, None));
        assert_eq!((state("/first"), state("/again")), (Some(State::Working), Some(State::Working)));
        assert_eq!((state("/done"), state("/two")), (Some(State::Done), Some(State::Failed)));
        assert_eq!((state("/asks"), state("/choice")), (Some(State::Asked), Some(State::Waiting)));
        assert_eq!(state("/stopped"), Some(State::Idle));
    }
}
