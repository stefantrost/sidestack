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

use crate::agents::State;
use crate::sessions::Tool;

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

    /// Sessions the user had in folders below `dir`, without those of subagents.
    pub fn sessions(&self, dir: &Path) -> Result<Vec<Listed>> {
        let query = match self.tool {
            Tool::Opencode => {
                "SELECT id, directory, title, time_updated FROM session_v2
                 WHERE substr(directory, 1, length(?1)) = ?1 AND parent_id IS NULL"
            }
            // Compressing a session starts a new one that goes on from it: only the last one counts.
            // Messages from chat apps have no project.
            _ => {
                "SELECT id, cwd, title, (SELECT count(*) FROM messages m WHERE m.session_id = s.id)
                 FROM sessions s
                 WHERE substr(cwd, 1, length(?1)) = ?1 AND source IN ('cli', 'tui', 'desktop', 'acp')
                 AND NOT EXISTS (SELECT 1 FROM sessions c
                                 WHERE c.parent_session_id = s.id AND c.source = s.source)"
            }
        };
        let within = format!("{}/", dir.display());
        let listed = |row: &Row| {
            Ok(Listed {
                id: row.get(0)?,
                cwd: PathBuf::from(row.get::<_, String>(1)?),
                title: row.get(2)?,
                modified: row.get::<_, i64>(3)?.unsigned_abs(),
            })
        };
        let mut statement = self.connection.prepare(query)?;
        let sessions = statement.query_map([within], listed)?.collect::<Result<_, _>>()?;
        Ok(sessions)
    }

    /// What the user and the agent wrote, oldest first.
    pub fn messages(&self, id: &str) -> Result<Vec<Message>> {
        let query = match self.tool {
            Tool::Opencode => {
                "SELECT type, data, time_created FROM session_message
                 WHERE session_id = ?1 AND type IN ('user', 'assistant') ORDER BY seq"
            }
            _ => {
                "SELECT role, coalesce(content, ''), CAST(timestamp * 1000 AS INTEGER) FROM messages
                 WHERE session_id = ?1 AND role IN ('user', 'assistant') AND active = 1 ORDER BY id"
            }
        };
        let message = |row: &Row| {
            let content: String = row.get(1)?;
            Ok(Message {
                by_user: row.get::<_, String>(0)? == "user",
                text: if self.tool == Tool::Opencode { opencode_text(&content) } else { content },
                time: Timestamp::from_millisecond(row.get(2)?).ok(),
            })
        };
        let mut statement = self.connection.prepare(query)?;
        let messages = statement.query_map([id], message)?.collect::<Result<_, _>>()?;
        Ok(messages)
    }

    /// What the session used last in `cwd` is doing, and since when. opencode only.
    pub fn state(&self, cwd: &Path) -> Result<Option<(State, Option<Timestamp>)>> {
        let query = "SELECT time_busy, time_idle FROM session_v2
                     WHERE directory = ?1 AND parent_id IS NULL ORDER BY time_updated DESC LIMIT 1";
        let times = |row: &Row| Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, Option<i64>>(1)?));
        let found = self.connection.query_row(query, [cwd.display().to_string()], times).optional()?;
        let time = |ms: i64| Timestamp::from_millisecond(ms).ok();
        Ok(found.and_then(|(busy, idle)| match (busy, idle) {
            (Some(busy), idle) if idle.is_none_or(|idle| busy > idle) => Some((State::Working, time(busy))),
            (_, Some(idle)) => Some((State::Idle, time(idle))),
            _ => None,
        }))
    }
}

/// The words in an opencode message, without its reasoning and tool calls.
fn opencode_text(data: &str) -> String {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Data {
        text: String,
        content: Vec<Part>,
    }
    #[derive(Deserialize)]
    struct Part {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        text: Option<String>,
    }
    let data: Data = serde_json::from_str(data).unwrap_or_default();
    let parts = data.content.into_iter().filter(|p| p.kind == "text").filter_map(|p| p.text);
    let texts: Vec<String> = Some(data.text).filter(|t| !t.is_empty()).into_iter().chain(parts).collect();
    texts.join("\n")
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
    fn opencode_works_while_it_was_busy_after_it_was_idle() {
        let database = Database::with(
            Tool::Opencode,
            "CREATE TABLE session_v2 (directory, parent_id, time_updated, time_busy, time_idle);
             INSERT INTO session_v2 VALUES
                ('/old', NULL, 1, NULL, NULL), ('/first', NULL, 1, 5, NULL),
                ('/done', NULL, 1, 5, 9), ('/again', NULL, 1, 12, 9),
                ('/two', NULL, 1, 12, 9), ('/two', NULL, 2, 5, 9), ('/two', 'x', 3, 12, 9);",
        );
        let state = |dir: &str| database.state(Path::new(dir)).unwrap().map(|(state, _)| state);
        assert_eq!((state("/old"), state("/none")), (None, None));
        assert_eq!((state("/first"), state("/again")), (Some(State::Working), Some(State::Working)));
        assert_eq!((state("/done"), state("/two")), (Some(State::Idle), Some(State::Idle)));
    }
}
