//! A commit whose changes are shown, and reading them.

use std::path::Path;

use anyhow::Result;
use rune_kit::diff::{DiffMode, FileDiff, PreparedDiff, parse_folded};
use sidestack_core::docs;
use sidestack_core::git::{self, Commit};

/// Unchanged lines shown around each change. The others are folded.
const AROUND: u32 = 3;

pub struct Opened {
    pub commit: Commit,
    /// Key of what was clicked.
    pub from: String,
    /// `None` until it was read, or why it can't be. What it changed is in [`super::App::diff`].
    pub about: Option<Result<About, String>>,
}

pub struct About {
    pub author: String,
    /// The message without its first line.
    pub body: String,
    /// For each file, its path to open it. `None` when it isn't there anymore, or isn't text.
    pub paths: Vec<Option<String>>,
}

pub struct Shown {
    pub about: About,
    pub diff: PreparedDiff,
}

/// Reads a commit of the repository in `dir`.
pub fn read(dir: &Path, hash: &str) -> Result<Box<Shown>> {
    let shown = git::show(dir, hash)?;
    let body = shown.message.split_once('\n').map_or("", |(_, body)| body).trim().to_owned();
    // Long lines wrap: next to the terminal there is little room.
    let files = parse_folded(&shown.patch, AROUND);
    let path = |file: &FileDiff| docs::file(dir, file.path()).filter(|_| !file.binary);
    let about = About { author: shown.author, body, paths: files.iter().map(path).collect() };
    let diff = PreparedDiff::with_options(files, DiffMode::Unified, true, None);
    Ok(Box::new(Shown { about, diff }))
}

/// Key of what a commit changed. Another one for each, so that its changes start at the top.
pub fn diff_key(hash: &str) -> String {
    format!("diff-{hash}")
}
