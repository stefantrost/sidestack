use std::path::Path;
use std::{fs, io};

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub fn read<T: DeserializeOwned>(file: &Path) -> Result<Option<T>> {
    let bytes = match fs::read(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes.with_context(|| format!("can't read {}", file.display()))?,
    };
    let value = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is damaged; move it away to start over", file.display()))?;
    Ok(Some(value))
}

/// Replaces `file` in one step, readable by the user only: it holds excerpts of sessions.
pub fn write<T: Serialize>(file: &Path, value: &T) -> Result<()> {
    let save = || -> io::Result<()> {
        let dir = file.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir)?;
        let temp = file.with_extension(format!("{}.tmp", std::process::id()));
        write_private(&temp, &serde_json::to_vec(value)?)?;
        fs::rename(&temp, file)
    };
    save().with_context(|| format!("can't write {}", file.display()))
}

fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(bytes)
}
