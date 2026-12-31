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
5. Tick the ticket if you saw it working, and put new ones under New: in the same commit, or in `../../TODO.md` when you work below
   `.worktrees`. In `docs/roadmap.md`, update "Where it stands" and note what the next session would have to find out again.
6. Record a decision in `docs/decisions.md` when you choose between real alternatives.
7. Don't install the app from a branch. After a merge on GitHub, run `scripts/bundle.sh --install`, without being asked: it only takes `main`.

## Checks

Run `scripts/zig.sh` once: building the app needs Zig, the core and the command don't.

    cargo fmt --check
    cargo clippy --workspace --all-targets
    cargo test --workspace
    cargo run -q -p sidestack -- gate

All must pass before a commit. A linker warning about `__eh_frame` in debug builds of the app is known.

Render the window without opening it, with a home folder of its own (add `--script FILE.json` for clicks, see Rune's README):

    scripts/try.sh /tmp/trial --realtime --at 3 --snap out.png --size 1040x860 --theme dark

You run in the user's tmux. Never run `tmux kill-server`: it once ended all their agents. The script stops its own tmux.

## Where things are

- `crates/core`: everything Sidestack knows and does. Wording shared by both front ends is in `describe.rs`. `security/` never shows or stores a secret, and tests make up theirs when they run. `github/` keeps the user's login, and never prints it.
- `crates/cli`: the `sidestack` command. Libraries that never know about Sidestack: `crates/metrics` measures code, `crates/flows` follows calls.
- `gate` checks this: `crates/core` must not use `rune` or `rune_kit`, `crates/metrics` must not use `crates/core`, `crates/flows` must not use `crates/core`. New loops fail, too.
- `app`: the window, built with Rune. `window` joins the pages, which draw what `state/` holds. The state knows no page: `main.rs`
  connects them. Slow work reports to `state/news.rs`. `scripts/bundle.sh` makes a Mac app, `docs/releasing.md` publishes it.
- `crates/core/tests/traces.rs`: tests on real files, repositories and stand-in LLMs. Copy from it for new ones.
- `app/tests/e2e.rs`: starts the real app without a screen, clicks, and checks which commands it runs.

## Rules

- Write only to `config::data_dir`, and when the user clicks: `TODO.md`, a missing README, a new folder, `.worktrees`, `~/.gitconfig`, a file they pick. Only `cleaning.rs` deletes without a click: folders in `.worktrees` and branches whose pull request is merged.
- Never open anything outside the configured folders: employer projects sit next to them. `package_folders` allows licenses in `~/.cargo` and `~/go`.
- Project data leaves the computer only when the user asks for a README and `llm.allow_remote` is set. Only `known_holes` allows downloads, and GitHub is only asked once the user has connected it. Only `sending.rs` pushes: an agent's branch, never the main one, tags or by force.
- What Sidestack says about a project comes from code, never from the LLM. That one only writes a missing README.
- Rune is pinned to one revision in `Cargo.toml`. Read its source and `examples/` at that revision under
  `~/.cargo/git/checkouts/rune-*`, because the API changes quickly.

## Ask first

- "Write a README" in the app sends the user's data to Claude and uses up their limit. Test with a stand-in, as the tests do.
- Changing login items, notifications, the user's git config, or anything on GitHub with their login. `SIDESTACK_GITHUB` is the address of a stand-in.
- Pushing, also a tag, which publishes a release, and merging a pull request. Adding a remote, or updating Rune.
