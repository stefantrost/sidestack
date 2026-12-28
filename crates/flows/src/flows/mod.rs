//! Ways into the code, such as requests and commands, and what happens from there.
//!
//! | Way | What it is found by |
//! |---|---|
//! | Request | A path next to a function that is handed over: `mux.HandleFunc("GET /x", show)`, `app.get("/x", show)`, `.route("/x", get(show))`, `@app.get("/x")` |
//! | Command | Words that a `switch` or `match` compares with, from `main` down; Go's cobra; tables of commands and `@cli.command()` in Python |
//! | Program | A `main` without commands |
//!
//! What runs before the function of a request, like a check for the login, comes first if it is found. For a command,
//! code that belongs to other commands is skipped, also when the word was turned into the value of an enum before.
//!
//! What reaches outside is found from a list of library functions, like `os.ReadFile` or `subprocess.run`. The name of a
//! program is followed through variables, constants and helper functions.

mod around;
mod branches;
mod cobra;
mod commands;
mod finder;
mod follow;
mod marks;
mod outside;
mod programs;
mod requests;

use std::collections::HashSet;

pub use follow::{Flow, Inner, Step};

use crate::code::Code;
use crate::language::Grammar;
use crate::parallel;
use crate::symbols::{Link, LinkKind};
use crate::syntax::{Lines, parse};
use crate::tables::Tables;
use crate::text::capitalized;
use finder::Finder;
use marks::Marks;
use outside::Contacts;

/// Ways into the code, and all calls to follow from there. Functions go by their place in [`Code::symbols`].
#[derive(Clone, Debug, Default)]
pub struct Flows {
    /// Requests, commands and programs one can start.
    pub ways: Vec<Way>,
    /// Names of what runs before many requests at once, such as middleware. Which requests that are isn't known.
    pub shared: Vec<String>,
    /// Requests the code itself sends, to one of the ways.
    pub sends: Vec<SentRequest>,
    /// Where a function reaches outside of the code.
    pub outside: Vec<Touch>,
    /// All by function, the calls in the order of the code. The others are places in the lists above.
    calls: Vec<Vec<Call>>,
    sends_of: Vec<Vec<usize>>,
    outside_of: Vec<Vec<usize>>,
    tables: Tables,
}

/// One function calling another.
#[derive(Clone, Copy, Debug)]
struct Call {
    to: usize,
    line: usize,
    kind: LinkKind,
    /// Only happens after something went wrong.
    after_error: bool,
}

/// What a [`Way`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WayKind {
    /// An HTTP request.
    Request,
    /// A command of a program.
    Command,
    /// A program without commands.
    Program,
    /// Any function, see [`Way::from`].
    Function,
}

/// A request, command or program one can start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    pub kind: WayKind,
    /// Such as `GET /users/{id}` or `tool sync all`.
    pub name: String,
    /// What it does, in one sentence. Empty when the code doesn't say so.
    pub about: String,
    /// For a request, the folder that takes it; for a command, the program; for others, the file.
    pub group: String,
    /// These run one after the other, each from inside the one before.
    pub chain: Vec<Stretch>,
    /// Lines that belong to other commands.
    pub skip: Vec<Stretch>,
    /// Functions that this way calls and others do not.
    pub own: Vec<usize>,
    /// Names of what else runs before the last function of a request, such as decorators. It can be in a library.
    pub around: Vec<String>,
}

impl Way {
    /// One that starts at any function.
    pub fn from(code: &Code, function: usize) -> Way {
        Way {
            kind: WayKind::Function,
            name: code.symbols[function].label(),
            about: code.about(function),
            group: code.path_of(function).to_owned(),
            chain: vec![Stretch::whole(function)],
            skip: Vec::new(),
            own: Vec::new(),
            around: Vec::new(),
        }
    }
}

/// A function, or some of its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub function: usize,
    /// First and last line, from 0. Without them, it is the whole function.
    pub lines: Option<Lines>,
}

impl Stretch {
    fn whole(function: usize) -> Self {
        Self { function, lines: None }
    }

    /// Whether some lines were picked, and this is one of them.
    fn has_line(&self, function: usize, line: usize) -> bool {
        self.function == function && self.lines.is_some_and(|l| within(line, l))
    }
}

/// A request the code sends to itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentRequest {
    /// The function that does.
    pub from: usize,
    /// Where it happens, from 0.
    pub line: usize,
    /// Place in [`Flows::ways`].
    pub way: usize,
}

/// What some code does outside of the program, the most telling first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Effect {
    /// Starts another program.
    Runs,
    /// Opens a database.
    Database,
    /// Uses the network.
    Network,
    /// Changes files or folders.
    Writes,
    /// Reads files or folders.
    Reads,
}

/// A place that uses files, a database, the network or another program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Touch {
    /// The function that does.
    pub from: usize,
    /// Where it happens, from 0.
    pub line: usize,
    pub effect: Effect,
    /// The programs it runs, as far as the code tells. "itself" stands for the program that is running.
    pub programs: Vec<String>,
    /// Only happens after something went wrong.
    pub after_error: bool,
}

fn within(line: usize, (from, to): Lines) -> bool {
    (from..=to).contains(&line)
}

/// What the files say about ways into the code and out of it. Nothing for tests and what isn't taken apart.
type Found = Vec<Option<(Marks, Contacts)>>;

fn read_files(code: &Code, live: &[bool]) -> Found {
    let by_file = code.symbols_by_file();
    let files: Vec<usize> = (0..code.files.len()).collect();
    parallel::map(&files, |file| {
        let f = &code.files[*file];
        let grammar = Grammar::of(&f.path).filter(|_| live[*file])?;
        let own = by_file[*file].iter().map(|i| &code.symbols[*i]).filter(|s| s.owner.is_none());
        let own: HashSet<&str> = own.map(|s| s.name.as_str()).collect();
        parse(grammar, &f.text, |root| (Marks::read(root), Contacts::read(root, f.lang, &f.imports, &own)))
    })
}

impl Flows {
    /// `name` is what a program at the top of the project goes by.
    pub fn new(code: &Code, name: &str) -> Flows {
        let live = programs::live_files(code);
        let found = read_files(code, &live);
        let finder = Finder::new(code, live, &found);

        let requests = finder.requests();
        let mut handlers: HashSet<usize> =
            requests.iter().flat_map(|r| &r.way.chain).map(|s| s.function).collect();
        let routes = finder.routes(&requests);
        let mut ways = finder.with_wrappers(&requests, &routes);
        let sends = finder.sends(&requests, &ways);
        ways.extend(finder.commands(name, &mut handlers));
        ways.extend(finder.cobra());
        finder.describe(&mut ways);
        for way in &mut ways {
            way.about = capitalized(&way.about);
        }

        let outside = finder.outside();
        Flows {
            calls: calls(&finder, &handlers),
            sends_of: places_by_function(code, sends.iter().map(|send| send.from)),
            outside_of: places_by_function(code, outside.iter().map(|touch| touch.from)),
            tables: Tables::new(code),
            shared: finder.shared(&requests),
            ways,
            sends,
            outside,
        }
    }
}

/// For each function, the places it has in a list. `functions` are those of the list, in its order.
fn places_by_function(code: &Code, functions: impl Iterator<Item = usize>) -> Vec<Vec<usize>> {
    let mut places = vec![Vec::new(); code.symbols.len()];
    functions.enumerate().for_each(|(place, function)| places[function].push(place));
    places
}

/// `handlers` are functions that ways start with. Where they are only handed over, nothing happens yet.
fn calls(finder: &Finder<'_>, handlers: &HashSet<usize>) -> Vec<Vec<Call>> {
    let is_shown = |link: &&Link| link.kind != LinkKind::Value || !handlers.contains(&link.to);
    let call = |Link { from, to, line, kind }: &Link| Call {
        to: *to,
        line: *line,
        kind: *kind,
        after_error: finder.is_after_error(*from, *line),
    };
    finder.from.iter().map(|links| links.iter().filter(is_shown).map(call).collect()).collect()
}
