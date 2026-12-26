//! Finds where the code uses files, databases, the network and other programs.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};

use super::finder::Finder;
use super::marks::{is_string, literal};
use super::{Effect, Touch};
use crate::facts::Import;
use crate::symbols::LinkKind;
use crate::syntax::Node;
use crate::text::{file_name, last_name, regex};

/// Where the name of a program comes from, as far as one file tells.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Text(String),
    /// The program that is running.
    Itself,
    Name(String),
    /// Handed over by the caller, as this argument.
    Parameter(usize),
    Call {
        name: String,
        line: usize,
    },
    Either(Vec<Option<Source>>),
}

/// What the syntax tree of one file says about files, the network and other programs.
#[derive(Debug, Default)]
pub(super) struct Contacts {
    touches: Vec<(usize, Effect, Option<Source>)>,
    calls: Vec<Called>,
    /// What functions give back, by the line they start in.
    returns: HashMap<usize, Vec<Option<Source>>>,
}

#[derive(Debug)]
struct Called {
    line: usize,
    name: String,
    arguments: Vec<Option<Source>>,
}

use Effect::{Database, Network, Reads, Runs, Writes};

/// Functions that reach outside: what they do, their module, their names. Only looking whether a file is there does not
/// count as reading it.
const KNOWN: &[(Effect, &str, &str)] = &[
    // Go
    (Runs, "os/exec", "Command CommandContext"),
    (Runs, "os", "StartProcess"),
    (Runs, "syscall", "Exec ForkExec StartProcess"),
    (Reads, "os", "ReadFile Open ReadDir DirFS"),
    (Reads, "io/ioutil", "ReadFile ReadDir"),
    (Reads, "path/filepath", "Walk WalkDir Glob"),
    (Reads, "text/template", "ParseFiles ParseGlob"),
    (Reads, "html/template", "ParseFiles ParseGlob"),
    (
        Writes,
        "os",
        "WriteFile Create CreateTemp Mkdir MkdirAll MkdirTemp Rename Remove RemoveAll Symlink Link Truncate Chmod Chown Chtimes CopyFS OpenFile",
    ),
    (Writes, "io/ioutil", "WriteFile TempFile TempDir"),
    (
        Network,
        "net/http",
        "Get Post PostForm Head NewRequest NewRequestWithContext ListenAndServe ListenAndServeTLS Serve",
    ),
    (
        Network,
        "net",
        "Dial DialTimeout DialTCP DialUDP DialUnix Listen ListenTCP ListenUDP ListenUnix ListenPacket LookupHost LookupIP LookupAddr",
    ),
    (Network, "crypto/tls", "Dial Listen"),
    (Network, "net/smtp", "SendMail Dial"),
    (Database, "database/sql", "Open OpenDB"),
    (Database, "pgxpool", "New NewWithConfig Connect ConnectConfig"),
    (Database, "pgx", "Connect ConnectConfig"),
    (Database, "sqlx", "Open Connect MustConnect PgPool.connect SqlitePool.connect MySqlPool.connect"),
    (Database, "gorm", "Open"),
    // Rust. Tokio has the same functions as the standard library.
    (Runs, "std.process.Command", "new"),
    (Reads, "std.fs", "read read_to_string read_dir File.open"),
    (
        Writes,
        "std.fs",
        "write create_dir create_dir_all remove_file remove_dir remove_dir_all rename copy hard_link set_permissions symlink File.create File.create_new File.options OpenOptions.new",
    ),
    (
        Network,
        "std.net",
        "TcpStream.connect TcpListener.bind UdpSocket.bind UnixStream.connect UnixListener.bind",
    ),
    (Runs, "portable_pty.CommandBuilder", "new"),
    (Writes, "std.os.unix.fs", "symlink"),
    (Network, "std.os.unix.net", "UnixStream.connect UnixListener.bind"),
    (
        Writes,
        "tempfile",
        "tempfile tempdir NamedTempFile.new NamedTempFile.new_in TempDir.new TempDir.new_in Builder.new",
    ),
    (
        Network,
        "ureq",
        "get post put patch delete head agent Agent.config_builder Agent.new_with_config Agent.new_with_defaults AgentBuilder.new",
    ),
    (
        Network,
        "reqwest",
        "get Client.new Client.builder blocking.get blocking.Client.new blocking.Client.builder",
    ),
    (Network, "axum", "serve"),
    (Database, "rusqlite.Connection", "open open_with_flags"),
    (Database, "postgres.Client", "connect"),
    // Python
    (Runs, "subprocess", "run Popen call check_call check_output getoutput getstatusoutput"),
    (Runs, "asyncio", "create_subprocess_exec create_subprocess_shell"),
    (Runs, "os", "system popen execv execve execvp execl execlp spawnv spawnl"),
    (Reads, "", "open"),
    (Reads, "os", "listdir scandir walk open"),
    (Reads, "io", "open"),
    (Reads, "glob", "glob iglob"),
    (Reads, "tarfile", "open"),
    (Reads, "zipfile", "ZipFile"),
    (Reads, "gzip", "open"),
    (
        Writes,
        "os",
        "makedirs mkdir remove unlink rename replace rmdir removedirs symlink link chmod truncate",
    ),
    (Writes, "shutil", "copy copy2 copyfile copytree move rmtree make_archive unpack_archive"),
    (Writes, "tempfile", "TemporaryDirectory NamedTemporaryFile TemporaryFile mkdtemp mkstemp"),
    (Network, "urllib.request", "urlopen urlretrieve"),
    (Network, "http.client", "HTTPConnection HTTPSConnection"),
    (Network, "socket", "socket create_connection create_server"),
    (Network, "httpx", "Client AsyncClient get post put patch delete head stream request"),
    (Network, "requests", "Session get post put patch delete head request"),
    (Network, "aiohttp", "ClientSession"),
    (Database, "sqlite3", "connect"),
    (Database, "psycopg", "connect"),
    (Database, "psycopg2", "connect"),
    (Database, "asyncpg", "connect create_pool"),
    (Database, "sqlalchemy", "create_engine"),
    // JavaScript
    (Runs, "child_process", "exec execFile spawn fork execSync execFileSync spawnSync"),
    (Runs, "Bun", "spawn spawnSync $"),
    (Runs, "bun", "spawn spawnSync $"),
    (
        Reads,
        "fs",
        "readFile readdir opendir open readFileSync readdirSync opendirSync openSync createReadStream",
    ),
    (
        Writes,
        "fs",
        "writeFile appendFile mkdir mkdtemp rm rmdir unlink rename copyFile cp symlink link truncate chmod utimes",
    ),
    (
        Writes,
        "fs",
        "writeFileSync appendFileSync mkdirSync mkdtempSync rmSync rmdirSync unlinkSync renameSync copyFileSync cpSync symlinkSync linkSync truncateSync chmodSync utimesSync createWriteStream",
    ),
    (Reads, "Bun", "file"),
    (Writes, "Bun", "write"),
    (Network, "", "fetch WebSocket EventSource XMLHttpRequest"),
    (Network, "Bun", "serve connect listen"),
    (Network, "http", "request get createServer"),
    (Network, "https", "request get createServer"),
    (Network, "net", "connect createConnection createServer"),
    (Network, "axios", "get post put patch delete head request create default"),
    (Database, "bun:sqlite", "Database"),
    (Database, "better-sqlite3", "default"),
    (Database, "pg", "Client Pool"),
];

static BY_NAME: LazyLock<HashMap<String, Effect>> = LazyLock::new(|| {
    let full = |module: &str, name: &str| {
        if module.is_empty() { name.to_owned() } else { format!("{module}.{name}") }
    };
    let all = KNOWN
        .iter()
        .flat_map(|(effect, module, names)| names.split(' ').map(move |name| (full(module, name), *effect)));
    all.collect()
});

/// What the function with this full name does.
fn effect_of(name: &str) -> Option<Effect> {
    let same = name.strip_prefix("tokio.").map(|rest| format!("std.{rest}"));
    if let Some(effect) = BY_NAME.get(name).or_else(|| BY_NAME.get(same?.as_str())) {
        return Some(*effect);
    }
    // Go libraries go by their last name: github.com/jackc/pgx/v5/pgxpool.New
    let library = regex!(r"^[\w-]+\.[\w.-]+/")
        .is_match(name)
        .then(|| regex!(r"/v\d+([/.])").replace(name, "$1").into_owned())?;
    BY_NAME.get(file_name(&library)).copied()
}

/// Methods that say what they do, whatever they are called on.
fn method_effect(lang: &str, method: &str) -> Option<Effect> {
    match (lang, method) {
        ("go", "ListenAndServe" | "ListenAndServeTLS") => Some(Network),
        ("python", "read_text" | "read_bytes" | "iterdir" | "rglob" | "glob" | "open") => Some(Reads),
        ("python", "write_text" | "write_bytes" | "mkdir" | "unlink" | "rmdir" | "touch" | "symlink_to") => {
            Some(Writes)
        }
        _ => None,
    }
}

/// For those that can read or write: whether the call says that it writes.
fn opens_to_write(name: &str, call: &str) -> Option<bool> {
    match name.strip_prefix("tokio.").or_else(|| name.strip_prefix("std.")).unwrap_or(name) {
        "os.OpenFile" => Some(regex!(r"O_(WRONLY|RDWR|CREATE|APPEND|TRUNC)").is_match(call)),
        "fs.File.options" | "fs.OpenOptions.new" => {
            Some(regex!(r"\.(write|append|create|create_new|truncate)\(true\)").is_match(call))
        }
        _ => None,
    }
}

/// Takes a command as one text, not word by word.
fn is_shell(name: &str) -> bool {
    regex!(r"(^child_process\.exec(Sync)?|^os\.(system|popen)|getoutput|_shell|\.\$)$").is_match(name)
}

/// Names in imports and types reach nothing.
fn only_names(kind: &str) -> bool {
    matches!(
        kind,
        "import_declaration"
            | "use_declaration"
            | "import_statement"
            | "import_from_statement"
            | "type"
            | "type_annotation"
            | "type_arguments"
    )
}

/// For `a.b`, the field that `a` is in.
fn before_dot(kind: &str) -> Option<&'static str> {
    match kind {
        "selector_expression" => Some("operand"),
        "scoped_identifier" => Some("path"),
        "field_expression" => Some("value"),
        "attribute" | "member_expression" => Some("object"),
        _ => None,
    }
}

fn is_call(kind: &str) -> bool {
    matches!(kind, "call_expression" | "call" | "new_expression")
}

fn is_list(kind: &str) -> bool {
    matches!(kind, "list" | "array" | "tuple" | "array_expression" | "literal_value")
}

/// Only passes on what is inside.
fn passes_on(kind: &str) -> bool {
    matches!(
        kind,
        "parenthesized_expression"
            | "reference_expression"
            | "unary_expression"
            | "try_expression"
            | "await_expression"
            | "expression_list"
            | "expression_statement"
            | "literal_element"
            | "as_expression"
            | "non_null_expression"
            | "index_expression"
            | "subscript"
            | "subscript_expression"
            | "spread_element"
    )
}

/// Kinds of assignments, with the fields for both sides.
const ASSIGNMENTS: [(&str, &str, &str); 6] = [
    ("short_var_declaration", "left", "right"),
    ("assignment_statement", "left", "right"),
    ("var_spec", "name", "value"),
    ("let_declaration", "pattern", "value"),
    ("assignment", "left", "right"),
    ("variable_declarator", "name", "value"),
];

fn names_itself(name: &str) -> bool {
    matches!(name, "os.Executable" | "std.env.current_exe" | "process.execPath")
}

/// Kinds of functions, with and without a name.
const FUNCTIONS: [&str; 12] = [
    "function_declaration",
    "method_declaration",
    "func_literal",
    "function_item",
    "closure_expression",
    "function_definition",
    "lambda",
    "arrow_function",
    "function_expression",
    "generator_function",
    "generator_function_declaration",
    "method_definition",
];

/// How far an expression is followed.
const MAX_DEPTH: usize = 8;

struct Assignment<'t> {
    end: usize,
    names: Vec<&'t str>,
    right: Node<'t>,
}

/// Something about functions that is worked out once, by node.
type Cache<T> = RefCell<HashMap<usize, Rc<Vec<T>>>>;

fn cached<T>(cache: &Cache<T>, n: Node<'_>, find: impl FnOnce() -> Vec<T>) -> Rc<Vec<T>> {
    if let Some(known) = cache.borrow().get(&n.id()) {
        return Rc::clone(known);
    }
    let found = Rc::new(find());
    cache.borrow_mut().insert(n.id(), Rc::clone(&found));
    found
}

struct Scan<'a, 't> {
    lang: &'a str,
    /// What the file imports.
    imports: &'a IndexMap<String, Import>,
    /// Functions and types the file has itself.
    own: &'a HashSet<&'a str>,
    out: Contacts,
    parameters: Cache<&'t str>,
    assignments: Cache<Assignment<'t>>,
}

impl Contacts {
    pub(super) fn read(
        root: Node<'_>,
        lang: &str,
        imports: &IndexMap<String, Import>,
        own: &HashSet<&str>,
    ) -> Self {
        let mut scan = Scan {
            lang,
            imports,
            own,
            out: Self::default(),
            parameters: RefCell::default(),
            assignments: RefCell::default(),
        };
        scan.walk(root);
        scan.out
    }
}

/// From the inside out.
fn functions_around(n: Node<'_>) -> Vec<Node<'_>> {
    std::iter::successors(n.parent(), |p| p.parent()).filter(|p| FUNCTIONS.contains(&p.kind())).collect()
}

fn keyword<'t>(arguments: &[Node<'t>], name: &str) -> Option<Node<'t>> {
    arguments
        .iter()
        .find(|a| a.kind() == "keyword_argument" && a.field("name").is_some_and(|n| n.text() == name))?
        .field("value")
}

/// The text or call before the dot of a method: `find("tool").unwrap_or(..)`, `"tool".into()`
fn called_on(function: Node<'_>) -> Option<Node<'_>> {
    let field = before_dot(function.kind()).filter(|_| function.kind() != "scoped_identifier")?;
    function.field(field).filter(|on| is_string(*on) || is_call(on.kind()))
}

impl<'t> Scan<'_, 't> {
    /// `exec.Command` as `os/exec.Command`, `File::open` as `std.fs.File.open`.
    fn full_name(&self, n: Node<'_>) -> Option<String> {
        let text = n.text();
        if !regex!(r"^[\w$]+((\.|::)[\w$]+)*$").is_match(text) {
            return None;
        }
        let dotted = text.replace("::", ".");
        let (first, rest) =
            dotted.split_once('.').map_or((dotted.as_str(), None), |(first, rest)| (first, Some(rest)));
        let Some(import) = self.imports.get(first) else {
            return (!self.own.contains(first)).then_some(dotted);
        };
        let path = import.path.replace("::", ".");
        let path = path.strip_prefix("node:").unwrap_or(&path);
        let path = if path == "fs/promises" { "fs" } else { path };
        let name = import.name.as_deref().filter(|name| *name != "default" || rest.is_none());
        let full = std::iter::once(path).chain(name).chain(rest).collect::<Vec<_>>().join(".");
        Some(full.strip_prefix("fs.promises.").map_or(full.clone(), |rest| format!("fs.{rest}")))
    }

    fn parameters(&self, function: Node<'t>) -> Rc<Vec<&'t str>> {
        cached(&self.parameters, function, || {
            let list =
                function.field("parameters").or_else(|| function.field("parameter")).unwrap_or(function);
            let names = list.kids().filter(|p| p.kind() != "self_parameter").flat_map(|p| {
                let several = p.fields("name");
                if !several.is_empty() {
                    return several.into_iter().map(Node::text).collect();
                }
                let one =
                    p.field("pattern").or_else(|| if p.kind() == "identifier" { Some(p) } else { p.kid(0) });
                vec![one.map_or("", Node::text)]
            });
            let is_own = |(i, name): &(usize, &str)| {
                !(self.lang == "python" && *i == 0 && matches!(*name, "self" | "cls"))
            };
            names.enumerate().filter(is_own).map(|(_, name)| name).collect()
        })
    }

    fn assignments(&self, function: Node<'t>) -> Rc<Vec<Assignment<'t>>> {
        cached(&self.assignments, function, || {
            let kinds = ASSIGNMENTS.map(|(kind, _, _)| kind);
            let read = |a: Node<'t>| {
                let (_, left, right) = ASSIGNMENTS.iter().find(|(kind, _, _)| *kind == a.kind())?;
                let (left, right) = (a.field(left)?, a.field(right)?);
                let names = if left.kind() == "expression_list" {
                    left.kids().map(Node::text).collect()
                } else {
                    vec![left.text()]
                };
                Some(Assignment { end: a.end(), names, right })
            };
            function.find_all(&kinds).into_iter().filter_map(read).collect()
        })
    }

    /// Where a text comes from that names a program.
    fn source(&self, n: Option<Node<'t>>, depth: usize) -> Option<Source> {
        let n = n.filter(|_| depth <= MAX_DEPTH)?;
        let of = |n: Option<Node<'t>>| self.source(n, depth + 1);
        let kind = n.kind();
        if is_string(n) {
            return Some(Source::Text(literal(n).to_owned()));
        }
        if is_list(kind) || passes_on(kind) {
            return of(n.kid(0));
        }
        match kind {
            "composite_literal" => of(n.field("body")),
            "binary_expression" | "binary_operator" => of(n.field("left")),
            "block" | "else_clause" => of(n.last_kid()),
            "conditional_expression" => Some(Source::Either(vec![of(n.kid(0)), of(n.kid(2))])),
            "if_expression" | "ternary_expression" => {
                Some(Source::Either(vec![of(n.field("consequence")), of(n.field("alternative"))]))
            }
            _ => self.source_of_name_or_call(n, depth),
        }
    }

    fn source_of_name_or_call(&self, n: Node<'t>, depth: usize) -> Option<Source> {
        match self.full_name(n).as_deref() {
            Some(name) if names_itself(name) => Some(Source::Itself),
            Some("sys.executable") => Some(Source::Text("python".to_owned())),
            _ if n.kind() == "identifier" => self.source_of_name(n, depth),
            _ if is_call(n.kind()) => self.source_of_call(n, depth),
            _ => None,
        }
    }

    fn source_of_name(&self, n: Node<'t>, depth: usize) -> Option<Source> {
        let (name, around) = (n.text(), functions_around(n));
        let outer = around.last().copied();
        let known = outer.map(|f| self.assignments(f));
        if let Some(set) =
            known.iter().flat_map(|list| list.iter()).rfind(|a| a.end <= n.start() && a.names.contains(&name))
        {
            let one = || {
                let at = set.names.iter().position(|x| *x == name)?;
                set.right.kid(u32::try_from(at).ok()?).or_else(|| set.right.kid(0))
            };
            return self.source(
                if set.right.kind() == "expression_list" { one() } else { Some(set.right) },
                depth + 1,
            );
        }
        for function in &around {
            if let Some(at) = self.parameters(*function).iter().position(|p| *p == name) {
                return (Some(function.id()) == outer.map(Node::id)).then_some(Source::Parameter(at));
            }
        }
        Some(Source::Name(name.to_owned()))
    }

    fn source_of_call(&self, n: Node<'t>, depth: usize) -> Option<Source> {
        let function = n.field("function");
        let called = function.map_or("", Node::text);
        if function.and_then(|f| self.full_name(f)).is_some_and(|name| names_itself(&name)) {
            return Some(Source::Itself);
        }
        if regex!(r"(^|\W)(Getenv|LookupEnv|getenv|environ\.get|env::var|env::var_os)$").is_match(called) {
            return None;
        }
        let arguments: Vec<_> = n.field("arguments").unwrap_or(n).kids().collect();
        // filepath.Join(dir, "bin", "tool"), app.join("tool")
        if called.to_ascii_lowercase().ends_with("join") {
            return self.source(arguments.last().copied(), depth + 1);
        }
        // exec.LookPath("tool"), String::from("tool")
        if let [only] = arguments.as_slice()
            && is_string(*only)
        {
            return self.source(Some(*only), depth + 1);
        }
        let function = function?;
        if let Some(inner) = called_on(function).and_then(|on| self.source(Some(on), depth + 1)) {
            return Some(inner);
        }
        match last_name(called) {
            // exec.LookPath(tool)
            "LookPath" | "which" => self.source(arguments.first().copied(), depth + 1),
            name if is_plain(name) => Some(Source::Call { name: name.to_owned(), line: function.row() }),
            _ => None,
        }
    }

    /// `name` is the full name of what `n` stands for, or `?.name` for a method of some value.
    fn touch(&mut self, n: Node<'t>, name: &str, effect: Effect) {
        let call = n.parent().filter(|p| {
            is_call(p.kind())
                && p.field("function").or_else(|| p.field("constructor")).is_some_and(|f| f.id() == n.id())
        });
        let given = call.and_then(|c| c.field("arguments"));
        let arguments: Vec<_> = given.into_iter().flat_map(Node::kids).collect();
        let touch = if effect == Runs {
            (n.row(), effect, self.program_run(name, given, &arguments))
        } else {
            (n.row(), self.narrowed(effect, n, name, &arguments), None)
        };
        self.out.touches.push(touch);
    }

    /// The program that a call of `name` starts.
    fn program_run(&self, name: &str, given: Option<Node<'t>>, arguments: &[Node<'t>]) -> Option<Source> {
        let first = usize::from(name.ends_with("CommandContext"));
        let program = keyword(arguments, "args")
            .or(given.filter(|g| is_string(*g)))
            .or_else(|| arguments.get(first).copied());
        let shell = is_shell(name) || keyword(arguments, "shell").is_some_and(|v| v.text() == "True");
        match self.source(program, 0) {
            Some(Source::Text(text)) if shell => {
                Some(Source::Text(text.split_whitespace().next().unwrap_or_default().to_owned()))
            }
            other => other,
        }
    }

    /// Whether it reads or writes, for functions that can do both. Others keep their effect.
    fn narrowed(&self, effect: Effect, n: Node<'t>, name: &str, arguments: &[Node<'t>]) -> Effect {
        // Builder calls go on to the right: OpenOptions::new().write(true).open(path)
        let mut whole = n;
        while let Some(p) = whole.parent().filter(|p| is_call(p.kind()) || before_dot(p.kind()).is_some()) {
            whole = p;
        }
        match opens_to_write(name, whole.text()) {
            Some(true) => Writes,
            Some(false) => Reads,
            None if self.lang == "python" && self.python_writes(name, arguments) => Writes,
            None => effect,
        }
    }

    /// `open(path, "w")`, `path.open("w")`
    fn python_writes(&self, name: &str, arguments: &[Node<'t>]) -> bool {
        if name != "open" && !name.ends_with(".open") && !name.ends_with("ZipFile") {
            return false;
        }
        let mode = keyword(arguments, "mode");
        let texts = mode.as_ref().map_or_else(
            || arguments.get(usize::from(!name.starts_with('?'))..).unwrap_or_default(),
            std::slice::from_ref,
        );
        texts
            .iter()
            .any(|t| is_string(*t) && regex!(r"^[rbt+]*[wax][rbt+]*(:\w*)?$|\+").is_match(literal(*t)))
    }

    fn walk(&mut self, n: Node<'t>) {
        let kind = n.kind();
        if only_names(kind) {
            return;
        }
        self.add_call(n);
        self.add_returned(n);
        if kind == "identifier" || before_dot(kind).is_some() {
            return self.walk_name(n);
        }
        for kid in n.kids() {
            self.walk(kid);
        }
    }

    /// For `a` and `a.b`: adds what it does outside, or else looks at what is before the dot.
    fn walk_name(&mut self, n: Node<'t>) {
        let kind = n.kind();
        let called = is_call(n.above());
        let name = self
            .full_name(n)
            .filter(|_| kind != "identifier" || called || self.imports.contains_key(n.text()));
        if let Some((name, effect)) = name.and_then(|name| effect_of(&name).map(|effect| (name, effect))) {
            return self.touch(n, &name, effect);
        }
        let field = before_dot(kind).filter(|_| kind != "scoped_identifier");
        let Some(on) = field.and_then(|field| n.field(field)) else { return };
        // A method of some value, not a function of a module.
        let is_module = on.kind() == "identifier" && self.imports.contains_key(on.text());
        let method = last_name(n.text());
        if let Some(effect) = method_effect(self.lang, method).filter(|_| called && !is_module) {
            self.touch(n, &format!("?.{method}"), effect);
        }
        self.walk(on);
    }

    fn add_call(&mut self, n: Node<'t>) {
        let function = n.field("function").filter(|f| is_call(n.kind()) && is_plain(last_name(f.text())));
        let Some(function) = function else { return };
        let arguments = n.field("arguments").unwrap_or(n).kids().filter(|a| a.kind() != "keyword_argument");
        let arguments = arguments.map(|a| self.source(Some(a), 0)).collect();
        self.out.calls.push(Called {
            line: function.row(),
            name: last_name(function.text()).to_owned(),
            arguments,
        });
    }

    fn add_returned(&mut self, n: Node<'t>) {
        let value = match n.kind() {
            "return_statement" | "return_expression" => n.kid(0),
            "block" if n.above() == "function_item" => n.last_kid(),
            _ => return,
        };
        // What a function inside gives back stays inside.
        if let (Some(value), [function]) = (value, functions_around(n).as_slice()) {
            let source = self.source(Some(value), 0);
            self.out.returns.entry(function.row()).or_default().push(source);
        }
    }
}

fn is_plain(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// How many functions may hand on the name of a program.
const HANDS: usize = 4;

impl Finder<'_> {
    /// Works out which programs run, across functions and files. A helper that runs what it is told counts for its
    /// callers. The places are still those in the list of symbols.
    pub(super) fn outside(&self) -> Vec<Touch> {
        let mut out = Vec::new();
        for (file, (_, contacts)) in self.live_files() {
            for (line, effect, program) in &contacts.touches {
                if let Some(function) = self.at(file, *line) {
                    self.add_touch(function, *line, *effect, program.as_ref(), 0, &mut out);
                }
            }
        }
        out
    }

    fn add_touch(
        &self,
        function: usize,
        line: usize,
        effect: Effect,
        program: Option<&Source>,
        depth: usize,
        out: &mut Vec<Touch>,
    ) {
        if let Some(Source::Parameter(which)) = program
            && depth < HANDS
            && self.add_for_callers(function, *which, effect, depth, out)
        {
            return;
        }
        let programs: IndexSet<String> = self.programs(function, program, 0).into_iter().collect();
        out.push(Touch {
            from: function,
            line,
            effect,
            programs: programs.into_iter().collect(),
            after_error: self.is_after_error(function, line),
        });
    }

    /// For a function that runs what it gets as the argument `which`. False if nobody calls it.
    fn add_for_callers(
        &self,
        function: usize,
        which: usize,
        effect: Effect,
        depth: usize,
        out: &mut Vec<Touch>,
    ) -> bool {
        let callers = self.into[function].iter().filter(|c| c.kind != LinkKind::Value && c.from != function);
        let places: IndexSet<(usize, usize)> = callers.map(|c| (c.from, c.line)).collect();
        let name = &self.code.symbols[function].name;
        for (caller, line) in &places {
            let Some((_, contacts)) = self.found[self.code.symbols[*caller].file].as_ref() else {
                continue;
            };
            for call in contacts.calls.iter().filter(|c| c.line == *line && c.name == *name) {
                let program = call.arguments.get(which).and_then(Option::as_ref);
                self.add_touch(*caller, *line, effect, program, depth + 1, out);
            }
        }
        !places.is_empty()
    }

    fn programs(&self, function: usize, source: Option<&Source>, depth: usize) -> Vec<String> {
        let Some(source) = source.filter(|_| depth <= HANDS) else { return Vec::new() };
        let program = |text: &str| {
            let name = file_name(text);
            let name = name.strip_suffix(".exe").unwrap_or(name);
            regex!(r"^[\w.+-]+$").is_match(name).then(|| name.to_owned()).into_iter().collect()
        };
        match source {
            Source::Itself => vec!["itself".to_owned()],
            Source::Text(text) => program(text),
            Source::Name(name) => program(&self.constant(self.code.symbols[function].file, name)),
            Source::Parameter(_) => Vec::new(),
            Source::Either(all) => {
                all.iter().flat_map(|s| self.programs(function, s.as_ref(), depth + 1)).collect()
            }
            Source::Call { name, line } => {
                let called = self.from[function].iter().filter(|c| {
                    c.line == *line && c.kind != LinkKind::Value && self.code.symbols[c.to].name == *name
                });
                called.flat_map(|c| self.returned(c.to, depth)).collect()
            }
        }
    }

    /// The programs a function gives back by name.
    fn returned(&self, function: usize, depth: usize) -> Vec<String> {
        let real: Vec<usize> = if self.code.symbols[function].bodiless {
            self.from[function].iter().filter(|c| c.kind == LinkKind::Dispatch).map(|c| c.to).collect()
        } else {
            vec![function]
        };
        let sources = real.into_iter().flat_map(|to| {
            let s = &self.code.symbols[to];
            let returns =
                self.found[s.file].as_ref().and_then(|(_, contacts)| contacts.returns.get(&s.start));
            returns.into_iter().flatten().map(move |source| (to, source))
        });
        sources.flat_map(|(to, source)| self.programs(to, source.as_ref(), depth + 1)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_functions_by_their_full_name() {
        assert_eq!(effect_of("os/exec.Command"), Some(Runs));
        assert_eq!(effect_of("tokio.fs.read"), Some(Reads));
        assert_eq!(effect_of("github.com/jackc/pgx/v5/pgxpool.New"), Some(Database));
        assert_eq!(effect_of("github.com/jackc/pgx/v5.Connect"), Some(Database));
        assert_eq!(effect_of("os.Stat"), None);
        assert_eq!(effect_of("toString"), None);
    }

    #[test]
    fn every_function_is_listed_once() {
        let names: usize = KNOWN.iter().map(|(_, _, names)| names.split(' ').count()).sum();
        assert_eq!(BY_NAME.len(), names);
    }
}
