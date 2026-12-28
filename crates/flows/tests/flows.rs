//! Requests, commands and programs are found, and followed to what they touch.

mod support;

use code_flows::{Code, Effect, Flows, Way, WayKind};
use support::{folders, follow, read, steps, way};

const SHOP: &[(&str, &str)] = &[
    ("go.mod", "module example.org/shop\n"),
    (
        "cmd/shop/main.go",
        r#"// Command shop runs the web shop.
package main

import (
	"os"

	"example.org/shop/backup"
	"example.org/shop/server"
)

const usage = `
  serve            starts the web server
  backup [folder]  saves the database (slow)
`

func main() {
	switch os.Args[1] {
	case "serve":
		server.Run()
	case "backup":
		backup.Save()
	}
}
"#,
    ),
    (
        "server/server.go",
        r#"package server

import "net/http"

type handler struct{}

func Run() {
	h := handler{}
	mux := http.NewServeMux()
	mux.Handle("GET /orders/{id}", logged(http.HandlerFunc(h.show)))
	mux.HandleFunc("POST /orders", h.create)
	http.ListenAndServe(":80", logged(mux))
}

// logged writes a line for each request.
func logged(next http.Handler) http.Handler { return next }

func (h handler) show(w http.ResponseWriter, r *http.Request) { load(r) }

// create takes a new order. It checks it first.
func (h handler) create(w http.ResponseWriter, r *http.Request) {
	if err := save(r); err != nil {
		fail(w)
	}
}

func load(r *http.Request) { db.Query("SELECT * FROM orders") }

func save(r *http.Request) error { return db.Exec("INSERT INTO orders (id) VALUES ($1)") }

func fail(w http.ResponseWriter) {}
"#,
    ),
    (
        "backup/backup.go",
        r#"package backup

import (
	"os"
	"os/exec"
)

const tool = "pg_dump"

// Save writes the whole database to a file.
func Save() {
	run(tool)
	run("git")
	os.WriteFile("x", nil, 0)
}

func run(name string) { exec.Command(name, "-v").Run() }
"#,
    ),
    ("schema.sql", "-- Everything a customer ordered.\nCREATE TABLE orders (id int);\n"),
    (
        "client/client.go",
        r#"package client

func Create(id string) { do("POST", "/orders", nil) }

func Show(id string) { do("GET", "/orders/"+id, nil) }

func do(method, path string, body any) {}
"#,
    ),
];

fn open(files: &[(&str, &str)]) -> (Code, Flows) {
    let code = read(files);
    let flows = Flows::new(&code, "project");
    (code, flows)
}

#[test]
fn go_requests_with_what_runs_around_them() {
    let (code, flows) = open(SHOP);
    let create = way(&flows, "POST /orders");
    assert_eq!((create.kind, create.about.as_str()), (WayKind::Request, "Takes a new order."));
    assert_eq!(create.group, "server");
    assert_eq!(steps(&code, &follow(&code, &flows, "POST /orders")), ["logged", "handler.create"]);

    let flow = follow(&code, &flows, "POST /orders");
    assert_eq!(
        (flow.steps[1].writes.iter().map(String::as_str).collect::<Vec<_>>(), flow.steps[1].from),
        (vec!["orders"], Some(0))
    );
    // What only happens after an error is counted, but left out.
    assert_eq!(flow.left_out, 1);
    let all = flows.follow(&code, create, &folders(&code), true);
    let inner: Vec<_> = all.steps[1].inner.iter().map(|i| code.symbols[i.function].name.as_str()).collect();
    assert_eq!((inner, all.left_out), (vec!["save", "fail"], 0));

    let show = follow(&code, &flows, "GET /orders/{id}");
    assert_eq!(show.steps.last().unwrap().reads.first().map(String::as_str), Some("orders"));
}

#[test]
fn go_commands_with_the_programs_they_run() {
    let (code, flows) = open(SHOP);
    let backup = way(&flows, "shop backup");
    assert_eq!((backup.kind, backup.about.as_str()), (WayKind::Command, "Saves the database"));
    let flow = follow(&code, &flows, "shop backup");
    assert_eq!(steps(&code, &flow), ["main", "Save"]);
    let touches: Vec<_> = flow.steps[1]
        .outside
        .iter()
        .map(|i| (flows.outside[*i].effect, flows.outside[*i].programs.join(",")))
        .collect();
    // The helper runs what it is told, so its callers count.
    let text = |s: &str| s.to_owned();
    assert!(touches.contains(&(Effect::Runs, text("pg_dump"))), "{touches:?}");
    assert!(touches.contains(&(Effect::Runs, text("git"))) && touches.contains(&(Effect::Writes, text(""))));
    assert!(!steps(&code, &follow(&code, &flows, "shop serve")).contains(&"Save".to_owned()));
}

#[test]
fn requests_the_code_sends_to_itself() {
    let (code, flows) = open(SHOP);
    let sent: Vec<_> = flows
        .sends
        .iter()
        .map(|s| (code.symbols[s.from].name.as_str(), flows.ways[s.way].name.as_str()))
        .collect();
    assert_eq!(sent, [("Create", "POST /orders"), ("Show", "GET /orders/{id}")]);
}

#[test]
fn any_function_can_be_followed() {
    let (code, flows) = open(SHOP);
    let run = code.find("server/server.go:Run").unwrap();
    let start = Way::from(&code, run);
    assert_eq!((start.kind, start.group.as_str()), (WayKind::Function, "server/server.go"));
    let flow = flows.follow(&code, &start, &folders(&code), false);
    assert_eq!(steps(&code, &flow), ["Run"]);
    assert!(flow.steps[0].outside.iter().any(|i| flows.outside[*i].effect == Effect::Network));
}

fn names(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let (_, flows) = open(files);
    let mut out: Vec<_> = flows.ways.iter().map(|w| (w.name.clone(), w.about.clone())).collect();
    out.sort();
    out
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

#[test]
fn cobra_commands_with_those_above_them() {
    let text = r#"package main

var root = &cobra.Command{Use: "shop", Short: "Runs the shop"}

var orders = &cobra.Command{
	Use:   "orders",
	Short: "Works with orders",
}

var list = &cobra.Command{
	Use:   "list [flags]",
	Short: "Lists all orders",
	RunE:  runList,
}

func init() {
	root.AddCommand(orders)
	orders.AddCommand(list)
}

func runList(cmd *cobra.Command, args []string) error { return nil }
"#;
    assert_eq!(names(&[("cmd.go", text)]), pairs(&[("shop orders list", "Lists all orders")]));
}

#[test]
fn flask_express_and_axum_requests() {
    let flask = "app = Flask()\n\n@app.get(\"/items\")\ndef items():\n    \"\"\"Lists all items.\"\"\"\n    return []\n\n@app.route(\"/health\")\ndef health():\n    return 1\n";
    assert_eq!(names(&[("app.py", flask)]), pairs(&[("/health", ""), ("GET /items", "Lists all items.")]));

    let express = "const app = express();\n\n// Shows one user.\nfunction show(req, res) {}\n\napp.get(\"/users/:id\", show);\napp.post(\"/users\", (req, res) => { create(); });\n";
    assert_eq!(
        names(&[("app.js", express)]),
        pairs(&[("GET /users/:id", "Shows one user."), ("POST /users", "")])
    );

    let axum = "fn router() -> Router {\n    Router::new().route(\"/users\", get(list).post(create))\n}\n\n/// Lists all users.\nasync fn list() {}\nasync fn create() {}\n";
    assert_eq!(
        names(&[("src/lib.rs", axum)]),
        pairs(&[("GET /users", "Lists all users."), ("POST /users", "")])
    );
}

#[test]
fn what_runs_before_a_request_is_known_by_name() {
    let around = |files: &[(&str, &str)]| -> (Vec<(String, String)>, String) {
        let (_, flows) = open(files);
        let ways = flows.ways.iter().map(|way| (way.name.clone(), way.around.join(" "))).collect();
        (ways, flows.shared.join(" "))
    };
    let fastapi = r#"
app = FastAPI(dependencies=[Depends(deps.count)])
app.add_middleware(CORSMiddleware, allow_origins=["*"])

@app.middleware("http")
async def timed(request, call_next): ...

@app.get("/open")
def show(q: str = Query(None)): ...

@app.get("/me")
def me(user: Annotated[User, Depends(signed_in)], db=Depends(get_db)): ...

@app.delete("/users/{id}", dependencies=[Security(auth.is_admin)])
def remove(id: int, user: CurrentUser): ...
"#;
    let types = "CurrentUser = Annotated[User, Depends(current_user)]\nName = Annotated[str, Query()]\n";
    let expected =
        [("GET /open", ""), ("GET /me", "signed_in get_db"), ("DELETE /users/{id}", "is_admin current_user")];
    assert_eq!(
        around(&[("app.py", fastapi), ("types.py", types)]),
        (pairs(&expected), "CORSMiddleware count timed".into())
    );

    let flask = r#"
@bp.route("/a")
@bp.route("/b")
@login_required
@cache.cached(timeout=5)
def both(): ...

@login_required
@bp.route("/c")
def looks_safe(): ...

@bp.before_request
def note(): ...
"#;
    let expected = [("/a", "login_required cached"), ("/b", "login_required cached"), ("/c", "")];
    assert_eq!(around(&[("views.py", flask)]), (pairs(&expected), "note".into()));

    let express = "import i18n from 'i18n';\ni18n.use(german);\napp.use(helmet());\napp.use('/api', signedIn, router);\napp.use(require('./more'));\nrouter.get('/x', isAdmin, show);\nfunction isAdmin() {}\nfunction show() {}\n";
    let (code, flows) = open(&[("app.js", express)]);
    let chain = |at: usize| code.symbols[flows.ways[0].chain[at].function].name.as_str();
    assert_eq!((chain(0), chain(1), flows.shared.join(" ")), ("isAdmin", "show", "helmet signedIn".into()));

    let axum = "fn router() -> Router {\n    Router::new().route(\"/users\", get(list)).layer(middleware::from_fn(auth)).layer(TraceLayer::new_for_http())\n}\nasync fn list() {}\nasync fn auth() {}\n";
    assert_eq!(around(&[("src/lib.rs", axum)]).1, "TraceLayer auth");

    let chi = "package web\n\nfunc Run() {\n\tr := chi.NewRouter()\n\tr.Use(middleware.Logger, auth(db))\n\tr.Get(\"/x\", show)\n}\n\nfunc show() {}\n";
    assert_eq!(around(&[("web.go", chi)]).1, "Logger auth");
}

#[test]
fn python_commands_from_a_table_and_a_parser() {
    let text = r#"import subprocess, sys

def cmd_run(args):
    subprocess.run(["docker", "ps"])

def cmd_show(args):
    pass

parser.add_parser("run", help="Runs it all")

commands = {"run": cmd_run, "show": cmd_show}

def main():
    commands[sys.argv[1]](sys.argv)

if __name__ == "__main__":
    main()
"#;
    assert_eq!(names(&[("tool.py", text)]), pairs(&[("tool.py run", "Runs it all"), ("tool.py show", "")]));
    let (_, flows) = open(&[("tool.py", text)]);
    assert_eq!(flows.outside[0].programs, ["docker"]);
}

#[test]
fn rust_programs_go_by_their_package() {
    let main = "fn main() {\n    match std::env::args().nth(1).as_deref() {\n        Some(\"sync\") => sync(),\n        _ => {}\n    }\n}\n\n/// Fetches everything.\nfn sync() {}\n";
    let alone = [("Cargo.toml", "[package]\nname = \"tidy\"\n"), ("src/main.rs", main)];
    assert_eq!(names(&alone), pairs(&[("tidy sync", "Fetches everything.")]));

    let several = [
        ("Cargo.toml", "[workspace]\nmembers = [\"a\"]\n"),
        ("a/Cargo.toml", "[package]\nname = \"first\"\n"),
        ("a/src/main.rs", main),
        ("a/src/bin/second.rs", "//! Something else.\nfn main() {}\n"),
    ];
    let expected = pairs(&[("first sync", "Fetches everything."), ("second", "Something else.")]);
    assert_eq!(names(&several), expected);
}

#[test]
fn usage_texts_of_commands_below_others() {
    let text = r#"package main

import "os"

const usage = `
Usage:
  tool ticket show     prints one ticket
  tool user show       prints one user
`

func main() {
	args := os.Args[1:]
	switch args[0] {
	case "ticket":
		ticket(args[1:])
	case "user":
		user(args[1:])
	}
}

func ticket(args []string) {
	switch args[0] {
	case "show":
		a()
	}
}

func user(args []string) {
	switch args[0] {
	case "show":
		b()
	}
}

func a() {}
func b() {}
"#;
    let expected = pairs(&[("tool ticket show", "Prints one ticket"), ("tool user show", "Prints one user")]);
    assert_eq!(names(&[("go.mod", "module x.org/tool\n"), ("main.go", text)]), expected);
}

#[test]
fn code_in_the_body_of_a_class_belongs_to_no_function() {
    let text =
        "def make():\n    return 1\n\nclass A:\n    x = make()\n\nif __name__ == \"__main__\":\n    make()\n";
    let (code, flows) = open(&[("a.py", text)]);
    assert_eq!(steps(&code, &follow(&code, &flows, "a.py")), ["a.py, top level"]);
}

/// Each word becomes the value of an enum, and only that is looked at later.
#[test]
fn rust_commands_that_become_an_enum() {
    let main = r#"mod shop;

enum Request<'a> { List, Show(&'a str), Sync { all: bool }, Other }

fn main() { run(&[]) }

fn parse(args: &[&str]) -> Option<Request<'_>> {
    Some(match args[..] {
        ["list"] => Request::List,
        ["show", name] => Request::Show(name),
        ["sync"] => Request::Sync { all: true },
        _ => return None,
    })
}

fn run(args: &[&str]) {
    let Some(request) = parse(args) else { return };
    if let Request::Sync { .. } = request {
        return shop::sync();
    }
    shop::open();
    match request {
        Request::List => shop::list(),
        Request::Show(name) => shop::show(name),
        _ => shop::rest(),
    }
}

#[cfg(test)]
mod tests {
    fn lists() { super::check(Request::List) }
}
"#;
    let through = |main: &str, name: &str| -> Vec<String> {
        let shop = "pub fn sync() {}\npub fn open() {}\npub fn list() {}\npub fn show(name: &str) {}\npub fn rest() {}\n";
        let manifest = "[package]\nname = \"tidy\"\n";
        let files = [("Cargo.toml", manifest), ("src/main.rs", main), ("src/shop.rs", shop)];
        let (code, flows) = open(&files);
        let flow =
            flows.follow(&code, way(&flows, name), &(0..code.symbols.len()).collect::<Vec<_>>(), false);
        steps(&code, &flow)
    };
    assert_eq!(through(main, "tidy list"), ["main", "run", "parse", "open", "list"]);
    assert_eq!(through(main, "tidy show"), ["main", "run", "parse", "open", "show"]);
    // It returns before, but that can't be told from the calls.
    assert_eq!(through(main, "tidy sync"), ["main", "run", "parse", "sync", "open", "rest"]);

    // One that is made elsewhere, too, can come with any command.
    let open_list =
        main.replace("fn main() {", "fn other() -> Request<'static> { Request::List }\nfn main() {");
    assert_eq!(through(&open_list, "tidy show"), ["main", "run", "parse", "open", "list", "show"]);
    assert_eq!(through(&open_list, "tidy list"), ["main", "run", "parse", "open", "list"]);
}

/// As with clap, where the library reads the words.
#[test]
fn rust_commands_named_after_an_enum() {
    let main = "fn main() {\n    match Cli::parse().command {\n        Command::ShowAll { .. } => show(),\n        Command::Sync => sync(),\n    }\n}\n\nfn show() {}\n\n/// Fetches everything.\nfn sync() {}\n";
    let files = [("Cargo.toml", "[package]\nname = \"tidy\"\n"), ("src/main.rs", main)];
    assert_eq!(names(&files), pairs(&[("tidy show-all", ""), ("tidy sync", "Fetches everything.")]));
    let (code, flows) = open(&files);
    assert_eq!(steps(&code, &follow(&code, &flows, "tidy sync")), ["main", "sync"]);
}

#[test]
fn folders_for_tests_only_count_when_other_code_uses_them() {
    let main = "package main\n\nimport \"x.org/tool/mocks\"\n\nfunc main() { mocks.Serve() }\n";
    let files = [
        ("go.mod", "module x.org/tool\n"),
        ("main.go", main),
        (
            "mocks/mocks.go",
            "package mocks\n\nfunc Serve() { http.HandleFunc(\"GET /mock\", mock) }\n\nfunc mock() {}\n",
        ),
        (
            "fakes/fakes.go",
            "package fakes\n\nfunc Serve() { http.HandleFunc(\"GET /fake\", fake) }\n\nfunc fake() {}\n",
        ),
    ];
    assert_eq!(names(&files), pairs(&[("GET /mock", ""), ("tool", "")]));
}
