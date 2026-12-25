# Sidestack

A Mac app and a command that show where each side project stands: current state, what happened last,
what's next. It works all of that out from git, docs and coding-agent sessions, so nobody has to keep
notes up to date.

This file is loaded into every session. Keep it under 60 lines and put detail in `docs/`.

## Working on it

1. Read `docs/roadmap.md` for goal and state, then do the first ticket under Next in `TODO.md`, or what the user asks.
2. Before changing how something fundamental works, read `docs/decisions.md`.
3. Do one ticket at a time. Change behavior and its test together.
4. Run the checks below. Also try the change for real: use the command, or render the window (see below).
5. In the same commit, tick the ticket if you saw it working, and put new ones under New. In `docs/roadmap.md`, update
   "Where it stands" and note anything the next session would otherwise have to find out again.
6. Record a decision in `docs/decisions.md` when you choose between real alternatives.
7. After a change to the app, run `scripts/bundle.sh --install`. It closes, updates and reopens the app on the
   user's screen; the user wants that after every new version, without being asked.

## Checks

Run `scripts/zig.sh` once: building the app needs Zig, the core and the command don't.

    cargo fmt --check
    cargo clippy --workspace --all-targets
    cargo test --workspace

All must pass before a commit. A linker warning about `__eh_frame` in debug builds of the app is known.

Render the window without opening it (add `--script FILE.json` for clicks, see Rune's README):

    cargo build -p sidestack-app
    target/debug/sidestack-app --realtime --at 3 --snap out.png --size 1040x860 --theme dark

## Where things are

- `crates/core`: everything Sidestack knows and does. No UI, no Rune. Wording shared by both front ends is in `describe.rs`.
- `crates/cli`: the `sidestack` command. Prints what the core returns.
- `app`: the window, built with Rune. `state.rs` runs slow work in the background; `view.rs`, `sidebar.rs` and `tabs.rs` draw.
  `app/macos` and `scripts/bundle.sh` make it a Mac app, `docs/releasing.md` publishes it. `terminal/` is the terminal tab.
- `crates/core/tests/traces.rs`: tests on real files, repositories and stand-in LLMs. Copy from it for new ones.
- `app/tests/e2e.rs`: starts the real app without a screen, clicks, and checks which commands it runs.

## Rules

- Write to a user's project only when they click: `TODO.md` in `todo.rs`, or a new folder. Own data: `config::data_dir`.
- Never open sessions or files outside the configured folders. The user's employer projects sit next to them.
- Project data leaves the computer only when `llm.allow_remote` is set, and only when the user asks for a summary.
- Git and file facts come from code, never from the LLM. Every LLM statement names its sources.
- Rune is pinned to one revision in `Cargo.toml`. Read its source and `examples/` at that revision under
  `~/.cargo/git/checkouts/rune-*`, because the API changes quickly.

## Ask first

- `sidestack show` without `--facts`, and the summary buttons in the app, send the user's data to Claude and
  use up their limit. For testing, use `--facts` or a stand-in LLM as the tests do.
- Changing login items or notifications.
- Pushing, also a tag, which publishes a release. Adding a remote, or updating Rune.
