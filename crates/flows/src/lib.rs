//! Finds out how source code works without running it: who calls whom, and what happens on a request or command.
//!
//! Text goes in, data comes out. Nothing here opens a file, runs a program or knows who asks. [`Code::read`] takes the
//! files of a project and links the calls in them, in Go, Rust, Python, TypeScript and JavaScript. From there:
//!
//! | Question | Where |
//! |---|---|
//! | What does a function call, and what calls it? | [`Code::calls`], [`Code::callers`] |
//! | How does the code get from here to there? | [`Code::down`], [`Code::up`], [`Code::starts`] |
//! | Which requests, commands and programs are there? | [`Flows::new`] |
//! | What happens on one of them, step by step? | [`Flows::follow`] |
//!
//! It is careful, but not certain. A call that could lead to several places is left out and counted in
//! [`CallStats::ambiguous`]. If only one method in the project has a name, the link is kept and marked as
//! [`LinkKind::Guess`]. Lines count from 0.

mod code;
mod comments;
mod facts;
mod flows;
mod language;
mod modules;
mod parallel;
mod resolve;
mod strings;
mod symbols;
mod syntax;
mod tables;
mod text;
mod trace;

pub use code::{Code, Source, SourceFile};
pub use flows::{Effect, Flow, Flows, Inner, SentRequest, Step, Stretch, Touch, Way, WayKind};
pub use language::is_manifest;
pub use symbols::{CallStats, Link, LinkKind, Symbol, SymbolKind};
pub use trace::Hit;
