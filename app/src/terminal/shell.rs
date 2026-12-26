//! A program in a terminal of its own.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread;

use anyhow::Result;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use sidestack_core::tmux::is_of_outer_terminal;

use super::Size;

pub struct Shell {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    output: Receiver<Vec<u8>>,
}

fn pty_size(size: Size) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: size.cols * size.cell.0,
        pixel_height: size.rows * size.cell.1,
    }
}

/// What starts `command` in `dir`, with an environment that fits this terminal.
fn prepare(command: &[String], dir: &Path) -> CommandBuilder {
    let mut builder = CommandBuilder::new(&command[0]);
    builder.args(&command[1..]);
    builder.cwd(dir);
    // Programs must not take this for the terminal Sidestack was started from.
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_of_outer_terminal) {
            builder.env_remove(name);
        }
    }
    builder.env("TERM", "xterm-256color");
    builder.env("COLORTERM", "truecolor");
    if std::env::var_os("LANG").is_none() {
        builder.env("LANG", "en_US.UTF-8");
    }
    builder
}

/// Reads on a thread of its own until the program ends. `wake` is called for each piece and at the end.
fn read_all(mut reader: Box<dyn Read + Send>, wake: impl Fn() + Send + 'static) -> Result<Receiver<Vec<u8>>> {
    // Bounded, so that a program that prints a lot waits for the window.
    let (sender, output) = sync_channel(64);
    thread::Builder::new().name("terminal output".into()).spawn(move || {
        let mut buffer = vec![0; 1 << 16];
        while let Ok(length @ 1..) = reader.read(&mut buffer) {
            if sender.send(buffer[..length].to_vec()).is_err() {
                break;
            }
            wake();
        }
        drop(sender);
        wake();
    })?;
    Ok(output)
}

impl Shell {
    /// `wake` is called when there is output to read.
    pub fn start(
        command: &[String],
        dir: &Path,
        size: Size,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Shell> {
        let pair = native_pty_system().openpty(pty_size(size))?;
        let child = pair.slave.spawn_command(prepare(command, dir))?;
        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let output = read_all(reader, wake)?;
        Ok(Shell { master: pair.master, writer, child, output })
    }

    pub fn output(&self) -> &Receiver<Vec<u8>> {
        &self.output
    }

    pub fn send(&mut self, bytes: &[u8]) {
        // Fails only when the program has ended, which the output tells too.
        let _ = self.writer.write_all(bytes).and_then(|()| self.writer.flush());
    }

    pub fn resize(&self, size: Size) {
        let _ = self.master.resize(pty_size(size));
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
