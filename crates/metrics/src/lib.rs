//! Measures source code and its history, for programs that show or judge it.
//!
//! Text goes in, numbers and places come out. Nothing here opens a file, runs a program or knows who asks:
//! [`read`] gets the text of a file, and [`changes`] what git printed for [`UNCOMMITTED`] and [`COMMITTED`].
//! What a number means for the reader is up to the caller, too.

mod changes;
mod cognitive;
mod copies;
mod diff;
mod file;
mod ignored;
mod language;
mod similar;
mod syntax;
mod text;

pub use changes::{COMMITTED, PATCH, UNCOMMITTED, changes};
pub use copies::{Copied, Place, copies};
pub use file::{File, Function, Spot, read};
pub use language::{is_code, is_test, patterns};
