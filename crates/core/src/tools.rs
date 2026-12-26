//! The coding agents that Sidestack knows, and how each one is started.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::programs::quote;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Omp,
    Pi,
    Opencode,
    Hermes,
}

impl Tool {
    /// In the order they are offered.
    pub const ALL: [Tool; 5] = [Tool::Omp, Tool::Claude, Tool::Opencode, Tool::Pi, Tool::Hermes];

    /// The command that starts a new session.
    pub fn command(self) -> &'static str {
        match self {
            Tool::Claude => "claude",
            Tool::Omp => "omp",
            Tool::Pi => "pi",
            Tool::Opencode => "opencode",
            Tool::Hermes => "hermes",
        }
    }

    /// The command that starts a new session with a first message and the instructions in the file
    /// `rules`.
    pub fn command_with(self, message: &str, rules: &Path) -> String {
        let message = quote(message);
        let flag = match self {
            Tool::Claude | Tool::Omp | Tool::Pi => {
                return self.with_rules(&format!("{} {message}", self.command()), rules);
            }
            Tool::Opencode => "--prompt",
            // Versions from before September 2026 answer it and end.
            Tool::Hermes => "chat -q",
        };
        // Only the message can hold them. The shell reads the file, which keeps the typed line short.
        let rules = quote(&rules.to_string_lossy());
        format!("{} {flag} {message}\"$(echo; echo; cat {rules})\"", self.command())
    }

    /// `command`, which starts or continues this agent, with the instructions in the file `rules`.
    /// Without them for an agent that has no way to take them.
    pub fn with_rules(self, command: &str, rules: &Path) -> String {
        let flag = match self {
            Tool::Claude => "--append-system-prompt-file",
            // Takes text too, but reads a file that exists.
            Tool::Omp | Tool::Pi => "--append-system-prompt",
            Tool::Opencode | Tool::Hermes => return command.into(),
        };
        format!("{command} {flag} {}", quote(&rules.to_string_lossy()))
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Claude => "Claude Code",
            Tool::Omp => "omp",
            Tool::Pi => "pi",
            Tool::Opencode => "opencode",
            Tool::Hermes => "Hermes",
        }
    }
}
