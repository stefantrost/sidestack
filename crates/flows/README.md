# Code flows

A Rust library that finds out how source code works without running it: who calls whom, and what happens on a request or command.
Text in, data out. Sidestack's Map uses it. It knows nothing about Sidestack, so that it can become a repository of its own.

It comes from `code-viz`, a prototype that did more: it also read git, compared versions and measured code. What is here gave the same
links on seven projects before it went its own way.

| Question | Where |
|---|---|
| What does a function call, and what calls it? | `Code::calls`, `Code::callers` |
| How does the code get from here to there? | `Code::down`, `Code::up`, and `Code::starts` for where it all begins |
| Which requests, commands and programs are there? | `Flows::new` |
| What happens on one of them, step by step? | `Flows::follow` |

Languages: Rust, Go, Python, TypeScript and JavaScript. Others can be searched, but not followed.

## Use

```rust
let code = Code::read(vec![Source { path: "src/main.rs".into(), text }]);
let flows = Flows::new(&code, "name of the project");
// Which part of the code each function is in. A step is a visit to one of them.
let parts: Vec<usize> = code.symbols.iter().map(|symbol| symbol.file).collect();
for way in &flows.ways {
    let flow = flows.follow(&code, way, &parts, false);
    println!("{}: {} steps", way.name, flow.steps.len());
}
```

`Code::read` needs `Cargo.toml` and `go.mod` too, see `is_manifest`: they say how packages are called. Nothing here opens a file or
runs a program. Reading 18,000 lines of Go takes 0.1 s, and its 103 flows 0.15 s. Lines count from 0.

## How a call is linked

1. **Facts** (`facts/`): for each file, its functions, types, imports and calls, as they are written.
2. **Names** (`resolve/`): which function a call means. For `a.b()`, the type of `a` is followed through declarations, fields, results
   and imports. An interface leads to all types that fit.
3. When the type isn't known but only one method in the project has that name, the link is kept and marked as `LinkKind::Guess`. When
   there are several, it is left out and counted in `CallStats::ambiguous`.

In Rust, a method called on an `Option`, a `Result` or a list is never the one of what is inside, until that is taken out with `?`,
`unwrap`, a pattern or a loop.

## Where something begins

| What | How it is found |
|---|---|
| Request | A path next to a function that is handed over: Go's own router, Express, axum, Flask |
| Command | Words that a `switch` or `match` compares with, from `main` down; cobra; tables of commands and `@cli.command()` in Python |
| Program | A `main` without commands |

For a command, code of other commands is skipped. In Rust, that also works when the word becomes the value of an enum first, as in
`["list"] => Request::List`, and only `match request` decides. With clap, the names of the values are those of the commands.

What reaches outside, such as files, the network and other programs, is found from a list of library functions in `flows/outside.rs`.
Tables are found from `CREATE TABLE` and the SQL in quotes.

## What it can't do

- It says what can happen, not what did. One run may skip steps or repeat them.
- What is picked while the program runs can't be followed, like a function found by its name. That a click on a button starts something
  isn't known either.
- In Rust, closures only get a type for a name that was known before, as in `room.map(|room| ..)`. Macros are read roughly.
- Go is the most reliable: its links were compared with Go's own type checker in `code-viz`. In the other languages, more are missing.
- Tables that are defined through a library aren't found.

## Making it a repository of its own

1. Copy this folder, and write the versions of the dependencies and what `[workspace.package]` says into its `Cargo.toml`.
2. In Sidestack's `Cargo.toml`, replace `path = "crates/flows"` by the repository, and take the folder out of `members`.
3. Give the new one a `LICENSE`, which `scripts/notices.sh` looks for.
