use std::io;
use std::path::Path;

#[cfg(target_os = "macos")]
pub fn open(dir: &Path) -> io::Result<()> {
    let out = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Ghostty"])
        .arg(dir)
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(io::Error::other(
        String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    ))
}

#[cfg(not(target_os = "macos"))]
pub fn open(_: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}
