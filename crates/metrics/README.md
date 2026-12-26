# Code metrics

A Rust library that measures source code and its history: text in, numbers and places out. Sidestack's Insights use it. It knows
nothing about Sidestack, so that it can become a repository of its own.

| What | How it is counted | Limit in use elsewhere |
|---|---|---|
| Lines | With code on them. Not empty lines, comments and Python's docstrings | |
| Cyclomatic complexity | One, plus one for each `if`, loop, `case`, `catch`, `&&` and `\|\|`. The case that is always taken doesn't count, nor does `?` in Rust | [10](https://github.com/ICTU/quality-time/issues/12721) (Software Improvement Group) |
| Cognitive complexity | The same for branches, but one more for each level they are nested in. A run of `&&` counts once, and so does a whole `match`. Defined by [SonarSource](https://www.sonarsource.com/docs/CognitiveComplexity.pdf) | [15](https://community.sonarsource.com/t/s3776-reason-for-the-current-default-value-of-15/127103) (SonarQube) |
| Copies | At least 6 lines of code in a row that are the same elsewhere, whatever their indentation. Not imports, nor lines with only brackets | [5.6 % of the code](https://github.com/ICTU/quality-time/issues/12721) (Software Improvement Group) |
| Changed copies | Functions with at least 8 lines in common, in the same order, and at least half of the longer one. 5 of those lines have to be in no more than 10 functions, so that what everybody writes in a language doesn't count | |
| Ignored errors | See below | |
| Changes of a function | Commits that changed its lines since it was written. It is followed back through the patches, also when its file was moved | |
| Loops | Modules of a package that need each other, directly or through others | [0](https://cwe.mitre.org/data/definitions/1047.html) (CWE-1047) |
| Links | How many modules of its package a module uses, and how many use it | |
| Propagation cost | How much of its package a change to a module can reach over any number of steps, on average and with the module itself. Defined by [MacCormack, Rusnak and Baldwin](https://www.hbs.edu/ris/Publication%20Files/05-016.pdf) | |
| Broken rules and boundaries | See below | 0 |

Languages: Rust, Go, Python, Swift, TypeScript, JavaScript and shell scripts. Of others, only the lines are counted, with
comments, and copies of the same lines are found. Tests are counted and then left out, also `mod tests` in Rust.

What research says: cognitive complexity [goes along with the time people need](https://arxiv.org/abs/2007.12520) to understand
code. Copies are disputed: in [one study](https://wwwbroy.in.tum.de/publ/papers/Wagner2009_DoCode.pdf), 28 % of the differences
between them were there by mistake, in [another](https://www.sciencedirect.com/science/article/pii/S0167642310002091), only 1 to 4 %
led to bugs. Of catastrophic failures in large systems,
[92 %](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/yuan) came from errors that the program had noticed
and handled wrongly.

## Ignored errors

| Language | What counts |
|---|---|
| Go | `if err != nil` that neither passes on nor reports it, `if x, err := f(); err == nil` without `else`, `_ = f()`, and `x, _ :=` for a few functions such as `os.ReadFile` |
| Rust | `let _ = f()`, `f().ok();`, `Err(_) =>` that does nothing, and `if let Ok(x) = f()` without `else` |
| Python | A broad `except` that does nothing visible, `except X: pass`, and `suppress(Exception)` |
| TypeScript, JavaScript | `catch` that does nothing visible, and `.catch(() => {})` |

What doesn't: places with a comment that says why, cleaning up such as closing a file, and questions where "no" is an answer, such
as whether a file exists or a text is a number.

## Modules

| Language | What a module is | What a package is |
|---|---|---|
| Rust | A name right below the crate, with all that is inside of it. Not `lib.rs`, `main.rs` and programs in `src/bin` | A folder with a `Cargo.toml` |
| Go | A folder | A folder with a `go.mod` |
| Python | A file | A folder with a `pyproject.toml` or `setup.py`, or everything |
| TypeScript, JavaScript, Svelte, Vue | A file | A folder with a `package.json`, or everything |

A module uses another one when it imports something from it or, in Rust, names a path to it. What `lib.rs` only passes on counts for
the module it comes from. Short names for folders in a `tsconfig.json` are known, and SvelteKit's `$lib`.

What a file says about itself is the first sentence of the comment at its top: `//!` in Rust, the comment above `package` in Go, the
docstring in Python, and in TypeScript and JavaScript a comment that isn't right above some code.

A rule says that one file or folder must not use another one, or something from outside. A boundary is passed by an import from
outside of a folder that goes past its index, when that passes on what is in there (TypeScript, JavaScript), or that takes something
with an underscore in front of its name (Python).

## What it can't do

- That a function calls itself isn't noticed. SonarSource's definition has a point for it.
- A function that moved to another file counts as new there. Only whole files are followed.
- An inner function with a name counts for itself. One without a name counts for the function around it.
- Code in Rust's macros isn't read.
- Which module uses which isn't known for Swift and shell scripts. A `tsconfig.json` that extends another one doesn't get its short
  names, and an import whose path is put together while the program runs isn't seen.

## Use

`read` takes the path and the text of a file. `copies` compares the files it returned, and finds both kinds of copies. `changes` needs what git prints: run it with
`UNCOMMITTED` and `COMMITTED`, each with `PATCH` behind it, and hand over the output. `links` finds what the files take from each other.
It also needs the text of each file that `is_manifest` is true for, and leads to `modules`, `breaches` and what is `between` two files. Nothing here opens a file or
runs a program.

## Making it a repository of its own

1. Copy this folder, and write the versions of the dependencies and what `[workspace.package]` says into its `Cargo.toml`.
2. In Sidestack's `Cargo.toml`, replace `path = "crates/metrics"` by the repository, and take the folder out of `members`.
3. Give the new one a `LICENSE`, which `scripts/notices.sh` looks for.
