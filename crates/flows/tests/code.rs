//! Calls and types are linked to what they mean, in each language.

mod support;

use code_flows::{Flows, Link, LinkKind, SymbolKind, Way};
use support::{has, links, read};

#[test]
fn go_calls_go_through_packages_fields_and_interfaces() {
    let code = read(&[
        ("go.mod", "module example.org/shop\n"),
        (
            "main.go",
            "package main\n\nimport \"example.org/shop/store\"\n\ntype app struct{ db store.DB }\n\nfunc main() {\n\ta := app{db: store.Open()}\n\ta.db.Save(\"x\")\n\trun(a.db)\n}\n\nfunc run(s saver) { s.Save(\"y\") }\n\ntype saver interface{ Save(string) }\n",
        ),
        (
            "store/store.go",
            "package store\n\nimport \"strings\"\n\ntype DB struct{}\n\nfunc Open() DB { return DB{} }\n\nfunc (d DB) Save(s string) { d.log(strings.ToUpper(s)) }\n\nfunc (d DB) log(s string) {}\n",
        ),
    ]);
    for link in [
        "main > Open",
        "main > DB.Save",
        "main > run",
        "run > saver.Save",
        "saver.Save > DB.Save (dispatch)",
        "DB.Save > DB.log",
        "app > DB",
    ] {
        assert!(has(&code, link), "{link} is missing in {:#?}", links(&code));
    }
    assert_eq!((code.calls.resolved, code.calls.external, code.calls.ambiguous), (5, 1, 0));
}

#[test]
fn rust_calls_go_through_modules_traits_and_macros() {
    let code = read(&[
        ("Cargo.toml", "[package]\nname = \"shop\"\n"),
        (
            "src/main.rs",
            "mod store;\nuse crate::store::{Db, Save as _};\n\nfn main() {\n    let db = Db::open().unwrap();\n    db.save();\n    println!(\"{}\", total(&db));\n    let all = [1].iter().map(double);\n}\n\nfn total(db: &Db) -> u8 { store::count(db) }\nfn double(x: &u8) -> u8 { x * 2 }\n",
        ),
        (
            "src/store.rs",
            "pub trait Save { fn save(&self); }\npub struct Db;\nimpl Db { pub fn open() -> Result<Db, ()> { Ok(Self) } }\nimpl Save for Db { fn save(&self) {} }\npub fn count(db: &Db) -> u8 { 0 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn counts() { super::count(&super::Db); }\n}\n",
        ),
    ]);
    for link in [
        "main > Db.open",
        "main > Db.save",
        "main > total",
        "main > double (value)",
        "total > count",
        "Save.save > Db.save (dispatch)",
        "counts > count",
    ] {
        assert!(has(&code, link), "{link} is missing in {:#?}", links(&code));
    }
    let test = code.symbols.iter().find(|s| s.name == "counts").unwrap();
    assert!(test.test && !code.files[test.file].test);
    assert!(code.symbols.iter().any(|s| s.label() == "Save.save" && s.bodiless));
}

#[test]
fn python_calls_go_through_classes_and_constructors() {
    let code = read(&[
        (
            "shop/app.py",
            "from .store import Store as S\nimport shop.tools\n\nclass App(Base):\n    def __init__(self):\n        self.store = S()\n\n    def run(self):\n        self.store.save(shop.tools.name())\n        self.close()\n\nclass Base:\n    def close(self): pass\n",
        ),
        ("shop/store.py", "class Store:\n    def __init__(self): pass\n    def save(self, x): pass\n"),
        ("shop/tools.py", "def name():\n    return helper()\n\ndef helper():\n    return 1\n"),
        ("tests/test_app.py", "from shop.app import App\n\ndef test_run():\n    App().run()\n"),
    ]);
    for link in [
        "App.__init__ > Store.__init__",
        "App.run > Store.save",
        "App.run > Base.close",
        "name > helper",
        "test_run > App.__init__",
        "test_run > App.run",
    ] {
        assert!(has(&code, link), "{link} is missing in {:#?}", links(&code));
    }
    assert!(code.files.iter().any(|f| f.path == "tests/test_app.py" && f.test));
}

#[test]
fn script_calls_go_through_imports_and_components() {
    let code = read(&[
        (
            "src/app.tsx",
            "import { Store, type Item } from \"./store\";\nimport * as tools from \"./tools.js\";\n\nexport function App() {\n  const store = new Store();\n  store.save(tools.name());\n  return <List items={store.all()} />;\n}\n\nconst List = (props: { items: Item[] }) => <ul />;\n",
        ),
        (
            "src/store.ts",
            "export interface Item { id: string }\nexport class Store {\n  constructor(private size = 0) {}\n  save(x: string) { this.touch(); }\n  all(): Item[] { return []; }\n  private touch = () => {};\n}\n",
        ),
        ("src/tools.ts", "export function name() { return \"x\"; }\n"),
        (
            "src/old.js",
            "const { name: other } = require(\"./tools\");\nmodule.exports = function () { return other(); };\n",
        ),
    ]);
    for link in [
        "App > Store.constructor",
        "App > Store.save",
        "App > Store.all",
        "App > name",
        "App > List",
        "Store.save > Store.touch",
        "List > Item",
        "old.js, top level > name",
    ] {
        assert!(has(&code, link), "{link} is missing in {:#?}", links(&code));
    }
}

#[test]
fn a_method_with_an_unknown_type_is_only_guessed_if_there_is_one() {
    let one = "class A:\n    def solve(self): pass\n\ndef f(x):\n    x.solve()\n";
    let code = read(&[("a.py", one)]);
    assert!(has(&code, "f > A.solve (guess)"));
    assert_eq!(code.calls.guessed, 1);

    let two = format!("{one}\nclass B:\n    def solve(self): pass\n");
    let code = read(&[("a.py", two.as_str())]);
    assert!(!links(&code).iter().any(|l| l.starts_with("f >")));
    assert_eq!((code.calls.guessed, code.calls.ambiguous), (0, 1));
}

#[test]
fn languages_do_not_mix() {
    // A type in Rust has just the methods that an interface in Go asks for.
    let code = read(&[
        ("a.go", "package a\n\ntype opener interface{ open() }\n\nfunc run(o opener) { o.open() }\n"),
        ("b.rs", "struct Door;\nimpl Door { fn open(&self) {} }\n"),
        ("c.py", "def f(x):\n    x.close()\n"),
        ("d.js", "class D { close() {} }\n"),
    ]);
    assert_eq!(links(&code), ["run > opener", "run > opener.open"]);
}

#[test]
fn keys_find_symbols_again() {
    let code = read(&[("a.go", "package a\n\ntype T struct{}\n\nfunc (t T) M() {}\n\nfunc f() {}\n")]);
    for (i, s) in code.symbols.iter().enumerate() {
        assert_eq!(code.find(&code.key(i)), Some(i), "{}", s.label());
    }
    assert_eq!(code.find("a.go:T.M").map(|i| code.symbols[i].kind), Some(SymbolKind::Function));
    assert_eq!(code.find("a.go:nothing"), None);
    assert_eq!(code.function_at("a.go", 6).map(|i| code.key(i)).as_deref(), Some("a.go:f"));
    assert_eq!(code.function_at("a.go", 2), None);
}

#[test]
fn trace_finds_the_shortest_way_down_and_up() {
    let code = read(&[(
        "a.go",
        "package a\n\nfunc start() {\n\tlong()\n\tshort()\n}\n\nfunc long() { short2() }\n\nfunc short2() { short() }\n\nfunc short() { end() }\n\nfunc end() { print(\"DELETE it\") }\n\nfunc other() { end() }\n",
    )]);
    let symbol = |name: &str| code.symbols.iter().position(|s| s.name == name).unwrap();
    let names = |way: &[Link]| -> Vec<String> {
        way.iter().map(|l| format!("{}>{}", code.symbols[l.from].name, code.symbols[l.to].name)).collect()
    };

    let down = code.down(symbol("start"), "delete");
    assert_eq!(down.len(), 1);
    assert_eq!((down[0].symbol, down[0].lines.as_slice()), (symbol("end"), &[13][..]));
    assert_eq!(names(&down[0].way), ["start>short", "short>end"]);

    let up = code.up(symbol("end"), "start");
    // It is also in the code of nobody else.
    assert_eq!(up.len(), 1);
    assert_eq!(names(&up[0].way), ["start>short", "short>end"]);

    let mut starts: Vec<_> =
        code.starts(symbol("end")).iter().map(|h| code.symbols[h.symbol].name.clone()).collect();
    starts.sort();
    assert_eq!(starts, ["other", "start"]);
    assert!(code.down(symbol("start"), "  ").is_empty());
    assert_eq!(code.callers(symbol("end")).len(), 2);
    assert_eq!(code.calls(symbol("start")).len(), 2);
}

#[test]
fn a_long_chain_of_calls_does_not_use_up_the_stack() {
    let mut text = "package main\n\nfunc main() { f0() }\n".to_owned();
    for i in 0..6000 {
        text += &format!("func f{i}() {{ f{}() }}\n", (i + 1) % 6000);
    }
    let code = read(&[("main.go", text.as_str())]);
    // Half of what a thread usually has.
    let run = move || {
        let flows = Flows::new(&code, "long");
        let parts = vec![0; code.symbols.len()];
        let flow = flows.follow(&code, &flows.ways[0], &parts, true);
        assert_eq!(flow.steps[0].inner.len(), 6000);
        let last = code.find("main.go:f5999").unwrap();
        assert_eq!(code.starts(last).len(), 1);
        assert_eq!(code.reached(last), [5999, 6000]);
        assert_eq!(flows.follow(&code, &Way::from(&code, last), &parts, true).steps[0].inner.len(), 5999);
    };
    std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();
}

#[test]
fn rust_calls_go_through_whole_paths() {
    let code = read(&[
        ("Cargo.toml", "[package]\nname = \"shop\"\n"),
        (
            "src/main.rs",
            "mod order;\nmod store;\n\nfn main() {\n    order::buy();\n    store::Db::open();\n}\n",
        ),
        (
            "src/order.rs",
            "use crate::store as kept;\n\npub fn buy() {\n    crate::store::save();\n    super::store::deep::dig();\n    kept::deep::fill();\n    let db = crate::store::Db::open();\n    db.close();\n}\n\nfn hold(db: &super::store::Db) { db.close() }\n",
        ),
        (
            "src/store/mod.rs",
            "pub mod deep;\npub struct Db;\nimpl Db {\n    pub fn open() -> Db { Db }\n    pub fn close(&self) {}\n}\npub fn save() {}\n",
        ),
        ("src/store/deep.rs", "pub fn dig() {}\npub fn fill() {}\n"),
        // The same names elsewhere, so that a name alone doesn't tell.
        (
            "src/other.rs",
            "pub struct Db;\nimpl Db { fn open() {} fn close(&self) {} }\nfn save() {}\nfn dig() {}\nfn fill() {}\n",
        ),
    ]);
    let calls = |name: &str| -> Vec<String> {
        let from = code.symbols.iter().position(|s| s.name == name).unwrap();
        code.calls(from).iter().map(|link| code.key(link.to)).collect()
    };
    assert_eq!(calls("main"), ["src/order.rs:buy", "src/store/mod.rs:Db.open"]);
    let store = ["mod.rs:save", "deep.rs:dig", "deep.rs:fill", "mod.rs:Db.open", "mod.rs:Db.close"];
    assert_eq!(calls("buy"), store.map(|name| format!("src/store/{name}")));
    assert_eq!(calls("hold"), ["src/store/mod.rs:Db.close"]);
}

/// `map` of a `Result` isn't the one of what is inside.
#[test]
fn rust_methods_of_options_results_and_lists_are_not_those_inside() {
    let code = read(&[
        ("Cargo.toml", "[package]\nname = \"shop\"\n"),
        (
            "src/main.rs",
            "struct Shop { rooms: Vec<Room>, best: Option<Room>, own: Box<Room> }\nstruct Room;\nimpl Room { fn map(&self) -> Option<Shop> { None } fn tidy(&self) {} }\nfn load() -> Result<Room, ()> { Ok(Room) }\nfn all() -> Result<Vec<Room>, ()> { Ok(vec![]) }\n\nfn wrapped(shop: Shop, given: Option<&Room>) {\n    load().map(f);\n    shop.rooms.iter().map(f);\n    shop.best.as_ref().map(f);\n    given.map(f);\n    let load = load();\n    load.map(f);\n    all().unwrap().iter().map(f);\n}\n\nfn inside(shop: Shop, given: Option<&Room>) -> Option<()> {\n    load().unwrap().map();\n    let load = load()?;\n    load.map();\n    given?.map();\n    shop.own.map();\n    shop.rooms[0].map();\n    shop.rooms.first()?.map();\n    let Some(best) = shop.best else { return None };\n    best.map();\n    for room in &shop.rooms { room.map(); }\n    all().ok()?.first()?.map();\n    if let Some(room) = shop.rooms.iter().next() {\n        room.map()?.best?.map();\n    }\n    None\n}\n\nfn again(room: Option<Room>, list: Option<Vec<Room>>) -> Option<()> {\n    let room = room.filter(f)?;\n    room.map();\n    let Some(list) = list else { return None };\n    list.map(f);\n    list[0].map();\n    None\n}\n\nfn scopes(room: Option<Room>, list: Vec<Room>) -> Option<()> {\n    room.map(f);\n    if let Some(room) = room {\n        room.map();\n    }\n    room.map(f);\n    list.iter().find(|list| list.map().is_some());\n    list.iter().map(f);\n    let room = room.map(f)?;\n    room.map();\n    let same = room;\n    same.map();\n    None\n}\n\nfn arms(shop: Shop, room: Option<Room>) {\n    match shop.best {\n        Some(best) => best.map(),\n        None => None,\n    };\n    match all() {\n        Ok(own) => own.map(f),\n        Err(other) => other.map(),\n    };\n    room.map(|room| room.map());\n    println!(\"{}\", load()?.map());\n}\n\nfn unknown() {\n    load().map(f).unwrap().tidy();\n}\n\nfn given() {\n    load().map(|shop| shop.tidy());\n}\n\nfn made() {\n    let room = Room::default();\n    room.map();\n}\n",
        ),
    ]);
    let lines = |name: &str| -> Vec<usize> {
        let from = code.symbols.iter().position(|s| s.name == name).unwrap();
        let calls = code.calls(from).iter().filter(|link| code.symbols[link.to].name == "map");
        calls.map(|link| link.line + 1).collect()
    };
    assert_eq!(lines("wrapped"), [0; 0]);
    assert_eq!(lines("inside"), [18, 20, 21, 22, 23, 24, 26, 27, 28, 30]);
    // `let room = room?;` leaves the name with what was inside.
    assert_eq!(lines("again"), [37, 40]);
    // Only from there on, and only in its block.
    assert_eq!(lines("scopes"), [47, 50, 53, 55]);
    assert_eq!(lines("arms"), [61, 68, 69]);
    // A derived `default` is written nowhere.
    assert_eq!(lines("made"), [82]);
    // What `f` returns isn't known, but only one thing has a `tidy`.
    for name in ["unknown", "given"] {
        let from = code.symbols.iter().position(|s| s.name == name).unwrap();
        let guessed = |link: &Link| link.kind == LinkKind::Guess && code.symbols[link.to].name == "tidy";
        assert!(code.calls(from).iter().any(guessed), "{name}");
    }
}

/// A crate can hand on what is in one of its modules, and several can have something with that name.
#[test]
fn rust_names_are_followed_to_where_they_are_handed_on_from() {
    let code = read(&[
        ("a/Cargo.toml", "[package]\nname = \"tools\"\n"),
        ("a/src/lib.rs", "mod deep;\npub use deep::{links, Code};\npub use serde::draw;\n"),
        ("a/src/deep/mod.rs", "mod inner;\npub use inner::{links, Code};\n"),
        ("a/src/deep/inner.rs", "pub fn links() {}\npub struct Code;\nimpl Code { pub fn show(&self) {} }\n"),
        ("b/Cargo.toml", "[package]\nname = \"app\"\n"),
        (
            "b/src/main.rs",
            "use tools::Code as Read;\nstruct Code;\nimpl Code { fn links(&self) {} fn draw(&self) {} fn show(&self) {} }\nfn main() {\n    tools::links();\n    tools::draw();\n    foreign::links();\n    foreign::deep::links();\n}\nfn shown(code: &tools::Code, read: &Read) {\n    code.show();\n    read.show();\n}\n",
        ),
    ]);
    let calls = |name: &str| -> Vec<(usize, &str, LinkKind)> {
        let from = code.symbols.iter().position(|symbol| symbol.name == name).unwrap();
        let calls = code.calls(from).iter().filter(|link| code.symbols[link.to].kind == SymbolKind::Function);
        calls.map(|link| (link.line + 1, code.path_of(link.to), link.kind)).collect()
    };
    assert_eq!(calls("main"), [(5, "a/src/deep/inner.rs", LinkKind::Direct)]);
    let inner = "a/src/deep/inner.rs";
    assert_eq!(calls("shown"), [(11, inner, LinkKind::Direct), (12, inner, LinkKind::Direct)]);
}
