//! Other programs: finding and running them, and words for a shell.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::text;

/// Finds a command, also where apps started from the Dock don't search.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/sbin"].map(PathBuf::from);
    let home = env::var_os("HOME").map(PathBuf::from);
    // Where installers of coding agents put them.
    let own = [".local/bin", "bin", ".bun/bin", ".opencode/bin", ".npm-global/bin", ".cargo/bin"];
    let own = home.iter().flat_map(|home| own.map(|dir| home.join(dir)));
    env::split_paths(&path).chain(usual).chain(own).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// For a shell to read back as one word.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

pub(crate) fn run(command: &mut Command) -> Result<String> {
    let name =
        Path::new(command.get_program()).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let out = command.output().with_context(|| format!("can't run {name}"))?;
    if !out.status.success() {
        let error = text::clean(String::from_utf8_lossy(&out.stderr).trim());
        bail!("{name} failed: {}", text::clip(&error, 300));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
