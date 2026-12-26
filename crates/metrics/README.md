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

## What it can't do

- That a function calls itself isn't noticed. SonarSource's definition has a point for it.
- A function that moved to another file counts as new there. Only whole files are followed.
- An inner function with a name counts for itself. One without a name counts for the function around it.
- Code in Rust's macros isn't read.

## Use

`read` takes the path and the text of a file. `copies` compares the files it returned, and finds both kinds of copies. `changes` needs what git prints: run it with
`UNCOMMITTED` and `COMMITTED`, each with `PATCH` behind it, and hand over the output. Nothing here opens a file or runs a program.

## Making it a repository of its own

1. Copy this folder, and write the versions of the dependencies and what `[workspace.package]` says into its `Cargo.toml`.
2. In Sidestack's `Cargo.toml`, replace `path = "crates/metrics"` by the repository, and take the folder out of `members`.
3. Give the new one a `LICENSE`, which `scripts/notices.sh` looks for.
