# Roadmap

Goal, current state, and how each part was built. What to do next is in `TODO.md`. Whoever works on Sidestack updates both
in the same commit as the code. History is in git.

## Goal

The user has many side projects and loses track of them: forgets where they stopped, or that a project
exists. Written notes never lasted, because keeping them up is work.

Sidestack is done when the user can open any project after weeks away and know within a minute where to
start, without ever having written a note for it, and when it reminds them of projects they left hanging.

Not a goal: managing tasks, changing projects, or tracking employer projects.

## Where it stands (2026-12-29)

- Works: finding projects, git facts, plans, sessions, the `sidestack` command, and a window with the project list and a
  page for each project.
- Since 2026-12-29, a project opens on its insights, and AGENTS.md has no tab anymore (decision 82). The user chose the order of the tabs,
  but hasn't seen it yet.
- Since 2026-12-25, the README takes the place of a summary (decision 41). Where there is none, a button has Claude
  Sonnet 5.6 write one. Tried with stand-ins only, so nobody has seen yet how good one is.
- Since 2026-12-25, the top bar holds the project's name, its tabs and icons for where it stands, and the buttons are in a menu
  "Project" in the menu bar (decision 48). Tested end to end, but nobody has seen that menu open on a Mac yet, nor tried its keys.
- Since 2026-12-25, a tab Insights shows where work on the code is hard (decision 49, milestone 13). It is a first version. The user
  says it looks great, but not yet which parts tell them something.
- Since 2026-12-25, `sidestack insights` prints the same for agents, who are told about it in their rules (decision 52). No agent
  was seen to use it because of those rules yet.
- On 2026-12-25 and 26, the code was cleaned up by its own insights, from the worst hotspot to the last function over the user's
  limits. `sidestack gate`, one of the checks, fails above them (decision 53). Since 2026-12-26, these are 30 lines, a complexity of
  10 and a cognitive complexity of 15 (decision 59). `App::new` in `app/src/state.rs` only names what doesn't start empty.
- Since 2026-12-26, code is measured by `crates/metrics`, a library that knows nothing about Sidestack (decision 54). The
  insights also have cognitive complexity, duplicated code and ignored errors, and hotspots go by what changed in the function
  itself. The user missed the duplicates that mattered, so functions that are almost the same are in that list, too. Each part
  about the code shows whether it gets better or worse (decision 55), which the user asked for but hasn't judged yet.
- Since 2026-12-26, the insights know which module uses which: loops, rules, links, how far a change reaches, and modules that
  change together (decision 56). `sidestack gate` also fails for more modules in loops and for broken rules. The user asked for
  exactly these parts, but hasn't seen them yet.
- Since 2026-12-26, a tab Map draws how the code is divided and where work piles up (decision 58, milestone 14). The user found the
  view of what a change reaches useless. In its place are Flows and Trace (decision 61). They wanted these more visual, so both are
  drawn now, and can still be a list (decision 62). They found the drawing of a flow confusing without files, so it shows
  those since 2026-12-27 (decision 63), closed until a click, as the user asked (decision 64). Trace begins with a function
  from end to end, drawn as Matomo draws visitors, to zoom into (decision 65). The user says it looks good. A first try on Flows was
  a misunderstanding. Since 2026-12-28, Trace starts with the whole project in such a picture, as they asked (decision 66). They
  haven't seen that yet.
- Since 2026-12-26, git runs the gate before each commit in the user's projects (decision 60). It is on for the user, too. No agent
  has met it in real work yet: look whether they make the code simpler, or cut it in pieces that say nothing.
- Since 2026-12-28, a tab Security shows keys and tokens that are where they don't belong (decision 67, milestone 15), updates that
  close known holes (decision 69), all packages, also as an SBOM (decision 72, which they had to ask for three times), requests by what
  runs before them (decision 70), and what runs without asking (decision 71). A red
  sign in the window's top bar tells what can't wait, and the gate refuses new keys (decision 68). The user agreed to all of it, but
  hasn't seen it yet, nor clicked "Download the lists". Without that click, the sign only knows about secrets. Since 2026-12-29, the tab
  also asks to read licenses in `~/.cargo` and `~/go` (decision 73).
- Since 2026-12-29, a tab PRs shows the open pull requests of projects on GitHub, once the user has connected it (decision 74, milestone
  16). They can comment there, in their own name (decision 77). It was only tried with a stand-in, so nobody has sent one to GitHub yet.
  Agents that answer are a ticket under New.
- Since 2026-12-30, the user can approve and merge there, and agents merge what the user has approved, with `sidestack pr merge`
  (decision 79). The first real one was #2: its approval and merge are two seconds apart, so it was one click. So GitHub counts an
  approval that comes through the app, and `reviewDecision` knows about rulesets. No agent has merged anything yet.
- Since 2026-12-30, agents can answer in a thread and resolve it with `sidestack pr resolve`, and approve with `sidestack pr approve`, in the
  name that the user chooses in the settings (decision 83). That is off at first. The findings of the review of #6 were the first threads
  that an agent has resolved on the real GitHub. Approvals were only tried with a stand-in.
- Since 2026-12-30, a button on a pull request has a fresh agent review it (decision 81). Two agents have tried the instructions with a
  stand-in for GitHub, on the code of #3 and on that of the button itself. Each needed three minutes and had five findings, all of them
  true. Those about the button are fixed, those about #3 are a ticket. Look at the first real one on GitHub.
- Since 2026-12-31, a pull request has a part Insights, which compares the code before and after it by the parts of the Insights tab
  (decision 85). The user asked for it, but hasn't seen it yet. Tried on the pull requests of this project with a stand-in for GitHub: the
  code after each one had as many lines as before the next, and after the last as many as the Insights tab shows. The real GitHub hasn't
  been asked for the commits of one yet.
- Since 2026-12-29, agents can push their branch and open a pull request with `sidestack pr` (decision 75). The first
  one is #1 of this project, for the PRs tab itself.
- Since 2026-12-29, several agents can work on a project at once, each in a worktree in `.worktrees`, and end with a pull request
  (decision 78, milestone 17). Tried end to end with stand-ins for agents. No real agent has followed the new rules yet: look whether
  it stays in its folder, ticks the ticket in the right `TODO.md`, and opens the pull request.
- Since 2026-12-31, the app deletes the folder and branch of a pull request after the merge (decision 84), in `cleaning.rs`. Look whether
  the folders are gone after the next real merge.
- An unfinished split of `crates/metrics/src/uses.rs` by language, with an example `probe`, is set aside in `git stash`, because the
  user asked for the map first.
- Since 2026-12-26, no modules in `app` or `crates/core` need each other anymore (decision 57). Only two in `crates/metrics` do.
  So the gate fails for nearly every new loop. All rules held, also by a script that only looks at the text.
- `row` in `app/src/terminal/draw.rs` runs for each row that changes: time it before and after, a slower lookup shows at once.
- Installed in Applications, with an icon in the top bar that stays when the window is closed.
  `scripts/bundle.sh --install` updates and reopens it, since 2026-12-30 only with what `main` has on GitHub (decision 80).
- The user tried the menus, the top bar icon, the settings and clicking a notification in the installed app:
  all work. A weekly reminder came by itself on 2026-12-22 at 17:00, the time the user had set.
- To see what macOS did with a notification: `/usr/bin/log show --last 15m --predicate 'process ==
  "NotificationCenter" AND eventMessage CONTAINS "sidestack"'`. "displaying as banner" means it was shown.
- Not tried yet: anything on Linux.

- Milestone 4 is installed, and the user tried its buttons. Since 2026-12-25 they open everything in Sidestack's own
  terminal: the links to Tern and Ghostty are gone, because the user didn't use them anymore (decision 37).

- Milestone 5 is installed. The user has not said yet how the tabs work for them. Since 2026-12-25, links in documents and
  plans open with a click, and History shows commits below the session that made them (decision 44). A click on a commit shows
  its diff (decision 47).

- Milestone 6 is built and installed: a Terminal tab, with programs in tmux. Tested end to end with stand-ins and
  drawn with nvim and a shell on a real project. The user chose it as their terminal and likes the split and ⌘J.
- Milestone 7 is done: marks in the project list for what agents are doing. The user says they look good.
- Milestone 8 is built and installed: folders in the settings, and a second view of the list with the user's own groups,
  which the user says works great. New since then: creating a project. The user tried it and found that the system's
  folder picker didn't open. That is fixed, but the user hasn't confirmed it. A new project gets no `git init`: the user
  is fine with that.
- What a program prints in the terminal is drawn without building the rest of the window. That took the app from about 12 %
  of a core to 10 with a stand-in for omp; most of the rest is painting. Drawing less often is a ticket under New.
- The repository is on GitHub and public: keep private details of the user and their projects out of it.

- Milestone 9 is built and installed: the Plan tab shows only what is left and follows the file. The user hasn't said yet
  how it works for them.
- Milestone 10 is built and installed: tickets in `TODO.md`, sorted in the Plan tab and done by agents from top to bottom.
  The user says deleting them works great. Since 2026-12-24, agents get rules for branches and open questions. Those were
  tried in throwaway repositories, not on a real ticket yet.

- The Ideas page is a prototype, installed for the user to judge: see milestone 11.

- Milestone 12, installing on other Macs, is built except for what needs the user's certificate from Apple. No version is
  released yet, so what `README.md` says about installing doesn't work so far.

**Next:** the first ticket under Next in `TODO.md`. When there is none, ask the user. What only the user can try is under
"To try" there: ask how it went, and tick what works.

## Milestone 1: a real Mac app

After this, the user starts Sidestack from Applications or the Dock like any other app.

- [x] An app icon in the repository
- [x] One command builds `Sidestack.app`, signed for this Mac
- [x] Summaries work when started from the Dock (tried with the Dock's environment, not in the bundle)
- [x] A normal menu bar: About, Refresh, Close, Quit
- [x] The window reopens where it was, at the same size

Done when: opened with a double click, it lists the projects and writes a summary.

Found out: macOS does not let agents script other apps' menus and windows here, so menu items need the
user or a test. A full release build takes about 6 minutes, later ones seconds.

## Milestone 2: the top bar icon

After this, Sidestack is always one click away, even with its window closed.

- [x] An icon in the top bar that suits light and dark
- [x] Its menu lists the projects that need attention; choosing one opens it in the window
- [x] The menu has Open Sidestack, Start at Login (off by default) and Quit
- [x] Closing the window keeps the icon; opening again brings the window back in the same place
- [x] No measurable CPU use while the window is closed

Done when: the window can be closed and reopened from the icon all day without restarting the app.

Found out: new icons appear at the far left of the top bar's icons. To test closing and reopening the real
window, build a throwaway version that calls `AppHandle::close` and `open` from a thread.

## Milestone 3: the weekly reminder

After this, the user hears about forgotten projects without opening anything.

- [x] Once a week, one notification names up to three projects left hanging
- [x] Clicking it opens Sidestack on the first of them
- [x] A missed week is caught up once, not repeated
- [x] A settings window for the reminder's day and time, turning it off, start at login, and who writes
      summaries

Done when: a reminder arrives from the installed app and its click opens the right project.

Pointers: `crates/core/src/reminder.rs` decides when and what, `app/src/state/reminders.rs` checks every minute.
"Show one now" in the settings sends one without counting it as the weekly one. macOS asks for permission at
the first notification. Notifications only work from the app bundle.

## Milestone 4: continue where you left off

After this, one click in Sidestack puts the user back to work on a project. They mostly want a coding agent
and use nvim as editor. They often have one tmux session per project that keeps Claude Code running for weeks. The
buttons first opened Tern or Ghostty. Milestone 6 added Sidestack's own terminal, and decision 37 made it the only one.

- [x] Continue the project's last agent session
- [x] Start a new session in the project with any installed agent, also one never used there
- [x] Continue any earlier session, not only the newest
- [x] Open the project in nvim
- [x] Open the repository page, when there is a remote
- [x] Go to the agent when one is already running in the project, instead of starting a second one
- [x] Show in the list which projects have an agent working or waiting for the user
- [x] opencode: find it, continue its sessions, show whether it is working (tried on real sessions; a running one
      only in tests)

Hermes has the same without a status. It is built from its documentation, and a real session of Hermes 1.1.0 wasn't found:
there is a ticket for it.

Planned behavior, told to the user:

- One main button, now the agent's icon in the top bar and the first item of the Project menu.
  An agent is running in the project: go to it, one that waits for the user first. Otherwise:
  continue the newest session, in the folder and the tool it was started in. No session: start omp, or the
  first agent installed. Running agents are looked up again at the click.
- A session whose transcript or folder is gone can't be continued, so the button starts a new one instead.
- Running agents are found by process and folder, whatever terminal they are in. Status is refreshed while the
  window is open, not while it is closed.
- An agent in tmux is shown in the Terminal tab, whoever started it. One outside of tmux can't move: say where it runs,
  don't start a second one.

Done when: the user gets from a project in Sidestack to its last conversation with one click.

Pointers: `crates/core/src/agents.rs` finds agents and goes to them, `terminals.rs` reads which processes run, `tmux.rs` opens
windows, `tools.rs` knows the command of each agent.

Found out (2026-12-22, omp 19.8.9, Claude Code 2.1.345):

- `claude` typed in Tern opens Tern's own chat. Its `claude` process has no terminal, so Sidestack doesn't see it.
- Claude Code's state comes from `~/.claude/sessions/PID.json`, which is undocumented. It says `idle`, `busy` or
  `waiting`, all three seen on 2026-12-23. An unknown word shows no state.
- `omp`'s path contains a space, and tmux replaces tabs in its output when the environment names no UTF-8 language.
- opencode 2.6 keeps all projects in `~/.local/share/opencode/opencode.db`. What its agent says is in
  `session_part`, in older messages in `session_message` itself. It is working when `time_busy` is later than
  `time_idle`; waiting for a permission also counts as working. Hermes uses `~/.hermes/state.db`. Both layouts can
  change with an update: then their sessions are missing and stderr says why.

## Milestone 5: a new project view

The user asked for tabs for the summary, the README and AGENTS.md. The agent proposed History and Plan, and the
user agreed to all five. Later the user dropped the summary (decision 41), then the tab for AGENTS.md, and chose the order:
Insights comes first, and a project opens on it (decision 82). Tabs are only there when they have something to show.

- [x] The status and the tabs are in the top bar, the buttons in the menu bar (decision 48)
- [x] README, or a button that has the LLM write one
- [x] History: uncommitted files, then the sessions of each day with the commits they made, and those without a session.
      Only the latest 50 commits, also from branches that aren't merged. A button continues a session; this replaces the
      "Other sessions…" menu
- [x] A click on a session in History shows how it stands, what is left for the user, what was asked and what came out, with the
      conversation folded (decision 46)
- [ ] The same page shows the turning points: a ticket under New
- [x] A click on a commit shows its message and what it changed, with Rune's diff view (decision 47). Each file opens in nvim,
      for now at its start
- [x] Plan: open items first, then the whole file (changed in milestone 9). A folder of tickets shows only its open tickets
- [x] Links in READMEs and plans open with a click: pages in the browser, files of the project in nvim, the README in its tab
      (decision 36). Pointing at a link shows where it leads

Done when: the user finds what they need about a project without leaving Sidestack.

Found out about transcripts (2026-12-25, omp 19.8.14, Claude Code 2.1):

- omp notes the cost with each message, and in `model_usage` lines for what it asks a model beside the conversation. Subagents
  have files of their own in a folder named after the transcript.
- Claude Code writes the total in a `cost-state` line now and then. A fork starts at zero.
- Both put the diff of an edit into its result: Claude Code in `toolUseResult`, omp in `details`, with line numbers.
- omp writes a command down before it runs it. So a commit can be seen while its command has no result yet, and such a command
  counts for ten minutes (`UNANSWERED` in `sessions.rs`).

Found out about the menu bar (2026-12-25): Rune replaces all of the app's items at once, so `app/src/menu.rs` makes all of them
from what they depend on, and `poll` in `app/src/main.rs` sets them when that has changed. In scripts for the window,
`{"t": 5, "menu": "edit"}` chooses an item by its id. Before the projects are read, most items are disabled.

Pointers: `app/src/top_bar.rs` draws the top bar, from `signs` in `crates/core/src/describe.rs`.
`app/src/state/tabs.rs` decides which tabs there are, `app/src/tabs.rs` draws them. `crates/core/src/readme.rs` writes a README, and
decides which files the LLM gets to see. `app/src/history.rs` draws History. `timeline` in `crates/core/src/describe.rs` makes its
days, from what `digest` in `sessions.rs` notes of each transcript. `app/src/details.rs` draws a session. What it shows is put together in
`crates/core/src/review.rs`, from what `recall` in `sessions.rs` reads again. `app/src/commit.rs` draws a commit, from what `show` in
`crates/core/src/git.rs` reads. The diff itself is `App::diff`, which Rune's view scrolls and folds.
`markdown` in `app/src/view.rs` draws text with links, `follow` in `app/src/state/page.rs` opens them. A test clicks a link by its
address, as in `window.click("https://a.dev")`.

## Milestone 6: a terminal tab

After this, the user works with a project's agent inside Sidestack.

- [x] A script gets Zig 0.17 for building the engine, checked by its sum and kept outside `target`, so that
      `cargo clean` doesn't remove it. `crates/core` and the `sidestack` command build without it
- [x] A Terminal tab on each project, drawn with Ghostty's engine, in light and dark
- [x] Every button that opens a terminal uses the tab: continue, new session, nvim and Terminal
- [x] Each project gets one tmux session, and each agent or shell a window in it. They go on when Sidestack is
      closed or updated, and are there again when it is back
- [x] An agent already running in tmux, started anywhere, shows in the tab instead of being started again
- [x] Typing, accents, pasting, selecting, copying and scrolling back work. ⌘ keys stay Sidestack's, all others
      go to the terminal
- [x] Links open with ⌘ and a click
- [x] End-to-end test: click Continue, and the right command runs in a real tmux server of the test's own
- [x] A split shows the terminal below or beside the page, with a divider to drag. Two buttons in the title bar
      and ⌘J open and close it. It is remembered, and programs open there once it was used

Planned behavior, told to the user:

- The tab appears once something runs in it. Pressing a button opens it.
- tmux sessions are on the user's own tmux server, named after the project, so any terminal can show them too.
- An agent running without tmux can't move: the button says where it runs.
- Without tmux installed, the buttons say so. Sidestack doesn't run agents that would end with it.
- Not in this milestone: images, several terminals side by side (tmux can do that), Linux.

Risks: the engine's Rust package is young and pinned to a revision; its newest one didn't compile with Rust 1.99.1.
If it gets in the way, call the C interface directly, which is stable. tmux draws the screen itself, so wide emoji
may be a column off where its idea of their width differs.

Found out:

- With tmux's mouse on, as in sessions Sidestack starts, tmux gets the wheel and selecting. It copies when the button
  is let go, without ⌘C. Shift selects in Sidestack instead. In sessions started elsewhere with the mouse off,
  selecting is Sidestack's and the wheel moves like the arrow keys.
- The engine's package: revision `2ebb50de3415` fails on Rust 1.99.1. By default it keeps fewer than 1000 lines.
- To see it without tmux, run the app with `sandbox-exec` and a profile that denies reading tmux.
- In scripts for the window, `{"hold": "cmd"}` holds ⌘ for clicks.
- Tests must give tmux their own `HOME` too, not only `TMUX_TMPDIR`: its programs get the server's environment.
- Inside of tmux, the variable `TMUX` counts more than `TMUX_TMPDIR`. On 2026-12-29, an agent that had tried the app cleaned up with
  `env TMUX_TMPDIR=… tmux kill-server`, and ended the user's own tmux with five agents in it. So trials go through
  `scripts/try.sh`, which names its tmux by the socket, and the rules for agents forbid that command in all projects.
- While an agent worked in the terminal, the app took 13 to 20 % of a core (2026-12-23), nearly all of it for drawing.
  omp prints 20 times a second to animate its status line, and each time the whole window was built and drawn again, at
  about 6 ms of CPU time. 40 % of that was building and laying out the list, the page and the terminal, 6 % reading what
  was printed, and most of the rest painting. Half as many prints took 9 % instead of 15.
- Since then the terminal's rows are a `RetainedRegion` of Rune, which `poll` in `app/src/state.rs` has drawn alone. Rune
  builds the whole window anyway, without saying so, when the region holds the place for input methods or has the focus.
  `retained_stats` in a test tells: `fallbacks` must stay 0. So the place for input methods is beside the region and
  follows the cursor with `live_offset`. The region needs a fixed size, or the whole window is laid out again.
- The moving mark isn't the cause: with a quiet terminal, the app took 0.3 % while the mark moved. Rune lets macOS move it,
  without drawing the window, unless something covers the mark. The 4 % measured before didn't come back.
- To measure this, build with `CARGO_PROFILE_RELEASE_STRIP=none`, `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` and
  `LIBGHOSTTY_VT_SYS_OPTIMIZE=ReleaseFast` into another target folder, then use `sample`. Without the last one, the engine
  becomes a debug build, which is much slower. Start it as `scripts/try.sh` does, and let a script in its tmux print like an agent.

Done when: the user continues a project's last conversation and works in it without leaving Sidestack, and it
survives an update of Sidestack.

## Milestone 7: see what the agents are doing

After this, a look at the project list tells where an agent is working, has finished, failed or has a question. The user
asked for this instead of giving new sessions Sidestack's summary (decision 24).

- [x] A mark for each: working, finished, failed, a question. Pointing at the project says which agent it is
- [x] With several agents in a project, each different state is marked, the one that needs the user most at the edge
- [x] Claude Code and omp in any terminal, and opencode
- [x] The user finds the marks right and useful

Planned behavior, told to the user:

- A question is a permission or choice the agent waits for, or a last message that ends with a question mark. It stays
  until it is answered, however old it is. One at the end of a last message also goes away once the user has written to
  another session of the project (decision 32). A check mark goes away after a day.
- No mark: the user stopped the agent, or it wasn't asked anything yet. An agent that was closed has none either.

Done when: the user knows from the list alone which agent to go to.

Pointers: `crates/core/src/turns.rs` reads how the last turn ended, `agents.rs` asks for it, `mark` in
`app/src/sidebar.rs` draws it.

Found out (2026-12-23):

- omp notes the transcript open in a terminal in `~/.omp/agent/terminal-sessions/TTY`: folder, then transcript. After a
  stopped or failed message it still adds results for the calls that were cut off.
- opencode notes `idle_outcome`: `succeeded`, `failed` or `interrupted`. Questions it asks with its tool are seen, but one
  that waits for a permission looks like one that is working.
- pi and Hermes show no mark. pi doesn't note which transcript is open.
- What the user wrote is read with a scan, so an old question goes away when the window next comes to the front.
- To see an agent in every state without using the user's limit, give it a stand-in LLM, and a home folder of its own:
  - Claude Code: `ANTHROPIC_BASE_URL` and any `ANTHROPIC_API_KEY`. It asks nothing at its start when `.claude.json` has
    `hasCompletedOnboarding`, the end of the key under `customApiKeyResponses.approved`, and the folder under `projects`
    with `hasTrustDialogAccepted`.
  - omp: the same variables, with `--model anthropic/...` and `-p`. Without `-p`, a new home folder gets its setup first.
  - opencode: a provider in the config. Its service needs a port of its own, `opencode service set port N`, because the
    user's service has the usual one.
  - Hermes: `provider: custom` with a `base_url` in `.hermes/config.yaml`. It wants OpenAI's format, the others Anthropic's.
  - Sidestack also finds the agents in `/opt/homebrew/bin` then, and may start another one than the one to be tried.

## Milestone 8: organize projects

After this, the user decides which folders Sidestack looks in, and sorts projects into groups of their own.

- [x] The settings list the folders, add others with the system's folder picker and remove them. A folder can hold
      projects or be one
- [x] Above the list, a switch between Activity, the list as it was, and Groups. The choice is remembered
- [x] Groups: add, rename, move up and down, close, remove. Projects get in by dragging or with a right click
- [x] Projects without a group are listed by folder, below the groups
- [x] The user finds their way with their own groups
- [x] A new project: the user gives a name and a place, one of the folders or any other, and Sidestack creates the empty
      folder and shows it. One in another place is added to the settings

Done when: the user has added a folder, works with groups of their own and starts projects from Sidestack.

Pointers: `Places` in `crates/core/src/project.rs` knows where projects are, `arrangement.rs` keeps the groups,
`app/src/sidebar.rs` draws both views, `new_project.rs` the dialog.

Found out: a button or tab keeps the focus after a click, and so does the button of a menu that was closed. It then reacts
to a space, while letters still reach the terminal. So `main.rs` gives the terminal its keys with `on_key_capture`, before
Rune looks at the focus. A new menu or field next to the terminal must be in `keys_are_taken` in `app/src/state/terminal.rs`, or the
terminal gets what is typed there. To draw the settings, let `main.rs` use `settings::view`
for the main window for a moment. Some of Rune is optional and missing without an error at build time, like the folder
picker: `features` in Rune's `Cargo.toml` lists it. Tests answer such windows themselves, so open each new one for real.

## Milestone 9: a plan that is always current

After this, the Plan tab tells what is left without anything finished, and the user can trust that it is up to date.

- [x] Open items under their headings, with how much of each part is done. The whole file is one click away
- [x] A change to a plan, README.md or AGENTS.md shows within seconds, also while an agent works in Sidestack's terminal.
      Since 2026-12-25 also commits, changed files and branches: before, History kept showing files as uncommitted
- [x] When the plan last changed, and how many commits came after
- [x] Plans up to two folders deep are found
- [x] Looking for agents costs about a third of what it did

It should cost nothing while the window is minimized. Nobody has checked: agents can't minimize it here.

Planned behavior, told to the user:

- The plan comes from files in the project. Without one there is no tab, and what nobody ticked stays open.
- A plan without checkboxes is shown in full, because nothing tells what is done.
- An agent started outside of Sidestack and tmux can take 15 seconds to appear.

Done when: the user knows from the tab alone what is left in a project.

Pointers: `outline` in `crates/core/src/docs.rs` reads headings and checkboxes, `look` there notices changes, `look` and
`watch` in `app/src/state/news.rs` decide when.

Found out (2026-12-23):

- Listing all processes and their folders takes about 0.2 s of CPU time, everything else in a look together 8 ms. So
  only that is done less often. The program in front in each tmux pane (6 ms) tells when an agent may have come or gone.
- Agents keep todo lists of their own, which could show what they do right now: omp in the transcript (`toolResult` of
  `todo`, `details.phases`), opencode in its table `todo`. Claude Code has none by default on models after Opus 4.7,
  Sonnet 4.6 and Haiku 4.5.

## Milestone 10: tickets

After this, the user decides what is done next in a project by sorting tickets, and agents do them from top to bottom.

- [x] `TODO.md` in the project's top folder holds the tickets: `Next` in the order of work, `New` for what agents find
- [x] In the Plan tab: drag tickets within and between both lists, add one, tick one and take that back
- [x] The first ticket creates the file. In an existing one only the ticket's own lines change
- [x] Start next ticket: opens an agent with the first ticket. Not while an agent works in the project
- [x] Delete a ticket, with an undo in its place until the tab is left
- [x] Any plan opens in nvim, to reword a ticket
- [x] A rule for agents in the user's global instructions
- [x] Agents started or continued here get rules for tickets: a branch for each, and what to do with open questions
- [x] A ticket that waits for an answer is marked, and Start next ticket skips it
- [ ] An agent has parked a real ticket, and another one has finished it after the answer

Planned behavior, told to the user:

- Changing the order involves no agent. The next time one picks a ticket, it reads the file.
- A ticket that was changed or removed meanwhile isn't written: the tab shows the file as it is now.
- Sidestack doesn't commit. The change goes in with the next commit.
- A ticket waits while its last `Question:` line has no `Answer:` line below it. The user answers in the file.

Done when: the user keeps tickets in a project for a week, without sorting them anywhere else.

Pointers: `crates/core/src/todo.rs` reads and changes the file, `app/src/tickets.rs` draws both lists.

Found out:

- The rule is in `~/.claude/CLAUDE.md`, which opencode reads too when it has none of its own, and in
  `~/.omp/agent/AGENTS.md`, because omp reads no other tool's file. pi and Hermes don't have it. Since 2026-12-25, both files also
  ask for `fix:` (decision 51), except where a project has written rules for commit messages: they count for all projects.
- `claude`, `omp` and `pi` take the first message as an argument, opencode with `--prompt`, Hermes with `chat -q`. Claude
  Code, opencode and Hermes 1.1.0 send it at once and stay open, seen with a stand-in LLM. For omp and pi, their help says
  so. Hermes from before September 2026 answers and ends.
- `crates/core/src/ticket-rules.md` is what agents are told. Claude Code keeps what `--append-system-prompt-file` gave a new
  session when it is continued, and ignores the flag for one that began without it. omp forgets it unless it is given again.
  Both seen with a stand-in LLM (Claude Code 2.1.345, omp 19.8.14). For pi, its docs say it takes a file too.
- opencode 2 has no flag for instructions. `OPENCODE_CONFIG_CONTENT` isn't documented anymore, and all its sessions share one
  service, which was started without it. So the rules are behind its first message, and sessions without one don't have them.
- Hermes gets the rules the same way. Its `HERMES_EPHEMERAL_SYSTEM_PROMPT` would reach every session, but takes the place of
  a system prompt or personality from the user's own Hermes config.
- Start next ticket takes the agent used last in the project. As long as Hermes' sessions aren't found, that is never
  Hermes, so it only gets tickets when no other agent is installed.
- To try Hermes without installing it: its source with `uv pip install -e .` on Python 3.14, in a home folder of its own.
- To try new wording of the rules, give them to agents in throwaway repositories. On 2026-12-24, one agent each parked a
  ticket, finished an answered one on its branch, assumed an answer and split a ticket, all as the rules say.
- Sorting is an optional part of `rune-kit` too: `sortable`. A field that is emptied with `TextEdit::clear` keeps the
  focus, one that gets a new `TextEdit` loses it.

## Milestone 11: ideas (prototype)

After this, the user has one place for what they might build, and gets from an idea to a project with one click.

- [x] An Ideas row above the project list opens a page: add, sort, tick, change the words and the description
- [x] Delete an idea, with an undo until the page is left
- [x] Start project opens the dialog for a new project with a name made from the idea, and ticks the idea
- [ ] The user finds the page right

Planned behavior, told to the user:

- The ideas are in `ideas.md` in Sidestack's data folder, as a list like the tickets. One that is ticked, because it was
  started or dropped, stays in the file and is gone from the page the next time it is opened.
- Edit in nvim shows the file in place of the list until nvim ends.
- An idea's description doesn't go into the new project.

Pointers: `todo.rs` in the core reads and changes both kinds of file, `Kind` tells them apart. `app/src/ideas.rs` draws the
page. While it is shown, no project is selected, and what `app/src/state/tickets.rs` does with tickets is done with the ideas. nvim runs in a
tmux session of its own, `sidestack/ideas`.

Not done, as it is a prototype: a change to the file shows only when the page is opened or the window comes to the front, the
file's place can't be chosen, and the top bar icon has no "New idea…".

## Milestone 12: install on other Macs

After this, anybody with a Mac can install Sidestack with Homebrew or from a disk image, and find their way at the first start.

- [x] The MIT license, and the licenses of everything built in
- [x] The first start asks for folders and who writes missing READMEs, and says which programs are missing
- [x] The app brings the `sidestack` command
- [x] One script builds the disk image, a workflow publishes it for a tag, and a cask installs it
- [ ] Signed and checked by Apple: needs the user's certificate
- [ ] A first release, installed from GitHub on a Mac that never had Sidestack

Done when: somebody else has installed it and sees their projects.

Pointers: `docs/releasing.md`, `scripts/release.sh`, `app/src/welcome.rs`.

Found out (2026-12-25):

- Without Apple's developer tools, a Mac's `git` opens a window at every call that offers to install them. `xcode-select -p`
  tells without one.
- In zsh, `exec` of a missing program ends the shell, so its message is gone. Hence `nvim ideas.md && exit`.
- What Homebrew installs is in quarantine: macOS holds back an unsigned command from there without a word in the terminal.
- To see the first start, give the app an empty `HOME`. `sandbox-exec` hides programs, but then `ps` doesn't run either.

## Milestone 13: code insights (first version)

After this, the user knows which code of a project is worth cleaning up before going on.

- [x] A tab Insights, also in the View menu with ⌘I: size, function length, complexity, hotspots, relative churn, past bug fixes,
      change coupling and focus
- [x] A click opens the function or file in nvim, for a pair both side by side
- [x] `sidestack insights` for agents: the worst of each list, one list, or one file
- [x] `sidestack gate` fails when a function is too long or too complex
- [x] Cognitive complexity, duplicated code and ignored errors, and hotspots by the changes of the function itself
- [x] Functions that are almost the same, in the list of duplicated code
- [x] A line in each part about the code that shows whether it gets better or worse
- [x] Modules: dependency loops, rules from `AGENTS.md`, links in and out, propagation cost, and which change together
- [x] `sidestack gate` fails for broken rules, and when more modules are in loops than at the last commit
- [x] `sidestack gate` fails above 30 lines, and for code that is hard to follow
- [x] Git runs the gate before each commit, with a switch in the settings and on the welcome page
- [ ] The user finds the page useful, and says which parts to keep

Done when: the user cleaned something up because of this page.

Pointers: `crates/metrics` measures files and follows functions through patches, `changes` and `patches` in `git.rs` read what each
commit did, `crates/core/src/insights.rs` puts it together. `trend.rs` beside it measures earlier versions, `scope.rs` has the limits
and which files count.
`app/src/insights.rs` draws the page. It is read when the tab opens, and again after each scan while it is shown.
`crates/cli/src/insights.rs` prints it. The sentences of both are in `crates/core/src/describe/insights.rs`. What is about modules
has a file `architecture.rs` in each of these places. In `crates/metrics`, `uses.rs` reads what a file takes from elsewhere,
`resolve.rs` finds which file that is, `modules.rs` puts files together, and `links.rs` checks rules.
In `crates/core`, `gate.rs` is the gate, `hook.rs` changes git's config, and `blobs.rs` reads code from git without checking it out.
`crates/cli/tests/commits.rs` makes real commits.

Found out (2026-12-25), on the user's projects:

- Reading takes 0.05 to 0.5 s, the longest with 260 files. `git log --numstat` is most of it with a long history: 0.4 s for 1900
  commits. So nothing is stored. Since files are read by several threads and git runs meanwhile, `sidestack insights` takes 0.5 s
  here, most of it for the project's facts and 15 earlier versions.
- `cursor.depth()` of tree-sitter counts anew at each call. With code nested 20,000 deep, that took 14 s.
- With `CARGO_TARGET_DIR` set, `scripts/bundle.sh` packed an old window without a word. It sets its own now. The command and the
  window are two programs: that one is new says nothing about the other.
- `git diff` rewrites the index although `GIT_OPTIONAL_LOCKS=0` is set. Only `diff.autoRefreshIndex=false` keeps it from that.
- The trend was checked against real copies of 45 earlier commits of five projects: all numbers were the same.
- `crates/metrics` was compared with `code-metrics`, where it comes from, on eight projects with 3,290 functions: the changes of each
  are the same, also the copies and ignored errors outside of tests. Cognitive complexity is one less where a function calls
  itself, and an inner function with a name counts for itself. In a repository with zero bytes in its code, `code-metrics` loses
  the history before them.
- Which module uses which was checked on 2026-12-26: against `go list` in a project with Go (39 of 39 links), against Python's own
  parser in another one (263 of 263), and against a script that only looks at the text here (143 of 143). Nothing was missing or
  too much. It takes no measurable time.
- The user's own commits hardly say "fix": 2 of 119 in one project, none here. For those projects, "Past bug fixes" is empty until
  agents have marked some (decision 51).
- `tree-sitter-typescript` is published without its license, so `scripts/licenses` has it. `scripts/notices.sh` stops when a new
  package lacks one, too.
- To render a project from a closed group in the list, give the app its own `SIDESTACK_DATA`. With `TMUX_TMPDIR` too, the window
  has no split.

## Milestone 14: a map of the code (first version)

After this, the user sees at a glance what a project is made of, and how it works.

- [x] A tab Map, also in the View menu with ⇧⌘M: packages, folders and modules as boxes above those they use
- [x] A click leads from the whole project to a package, to a module with what is around it, and to its functions in nvim
- [x] Colors for hotspots
- [x] Flows: what happens on a request or command, by the parts it passes and step by step
- [x] Trace: a function with its code, and in it the code of those it calls. Also the way to another function or a text
- [x] Both as a drawing: lanes for a flow, and cards of code joined by lines for a trace
- [x] A flow shows the files it goes through, or goes from file to file. A click on a file shows its functions
- [x] A function from end to end in one picture to zoom into: what it begins with, what is in between, and what it does in the end
- [x] The same for the whole project, as the start of Trace
- [ ] The user finds the pictures useful, and says what is missing

Done when: the user understood a project from the picture without opening the code.

Pointers: `crates/core/src/map.rs` decides which boxes there are and which of them a flow passes, `describe/map.rs` words it.
`app/src/map.rs` draws it, `app/src/map/layout.rs` places boxes and lines, and `app/src/state/map.rs` keeps what is shown.
`crates/metrics/src/about.rs` finds what a file says about itself.
For Flows and Trace, `crates/flows` finds the calls. `crates/core/src/calls.rs` reads the code for it, `trace.rs` has the tree of
functions that are open, and `describe/flows.rs` the words. In `app/src/map/`, `start.rs` is the list one starts with, `flow.rs`
and `trace.rs` are the two pages with their lists, `lanes.rs` and `sheet.rs` draw them, and `listing.rs` has the code in colors.
For a function from end to end, `crates/core/src/leads.rs` knows what leads to what, `river.rs` puts it in columns,
`app/src/map/river.rs` places and draws it, and `app/src/state/river.rs` has what is marked and how far it is zoomed.
The whole project goes the same way: `Leads::whole` in `river.rs`, which also has the requests and commands that pass each box.

Found out (2026-12-26):

- Reading takes 0.2 s here and for a Go project with 18,000 lines. The calls are read at the same time and take as long.
- `rune::memo::layout_size` tells how much room an element had in the last frame, and builds the window again when that changes.
- In scripts for the window, an event moves the pointer without a click only with `"type": "move"`. In a small window, tabs can be
  scrolled out of the bar. Then choose them from the menu, as in `{"t": 2, "menu": "map"}`.
- `crates/flows` gave the same links as `code-viz` on seven projects before it was changed. Since then, it knows whole paths in Rust
  (`crate::a::b()`), what is inside of an `Option`, `Result` or list, and commands that become an enum. All links that this
  added or took away here were looked at. `sidestack list` had 97 steps, like each other command, and has 10 since.
- In Rust, calls on what a closure gets are the most that is missing, as its type isn't known. They are only counted as unclear when
  no library has a method with that name, or `map` and `iter` alone would be a quarter of all calls here.
- `sticky_top` also holds inside of something that only scrolls sideways. `Tx::scroll_into_view` moves both ways, and to something that
  the same click adds. So an empty element can tell how much should be in view.
- In scripts for the window, `{"t": 3, "type": "type", "text": "..."}` types into the field that has the focus.
- `--snap` only works in debug builds. Others open a real window. To time a drawing, build with optimization and these switched on:
  `CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo build --release --target-dir /tmp/perf-target -p sidestack-app`.
  The largest trace here, `main` of the app with 711 boxes, took 10 ms a frame that way (p95) while pointing and moving.
  The whole project by file, with all of its 1,486 bands in view, took 16 ms, and by part 10 ms in the largest project.
- What a Rust module only hands on (`pub use`) was guessed by its name until 2026-12-27, and `code_metrics::links()` led to a method
  in the app. It is followed to where it is written now: 29 certain links from the core to `crates/metrics` instead of 2.
  `pub use a::*` isn't followed yet.
- To render without touching the user's git config, give the app its own `HOME` with a `.config/sidestack/config.json`, too.

## Milestone 15: security

After this, the user knows what in a project could do harm, and what to do about it.

- [x] A tab Security, also in the View menu with ⇧⌘S, and `sidestack security` for agents
- [x] Keys and tokens in files, commits and sessions. One that was revoked is taken off the list with a click
- [x] Files such as `.env` that git doesn't ignore
- [x] The check of commits refuses new keys and tokens
- [x] Updates that close known holes, the ones that are used by attackers first, and a search for a package in all projects
- [x] Requests, by what runs before them, such as a check for the login
- [x] Workflows on GitHub without set permissions, agents that may do too much, and an icon in the top bar for what can't wait
- [x] An overview of all packages with what brings them, and an SBOM as CycloneDX
- [x] Licenses of Rust and Go packages, from `~/.cargo` and `~/go` once the user allows it
- [ ] The user finds the tab useful, and says what is missing

Done when: the user has fixed something because of this tab.

Pointers: `crates/core/src/security/patterns.rs` knows what keys look like, `secrets.rs` beside it where to look. `packages.rs` reads
lockfiles with `lockfiles.rs`, `download.rs` gets the lists of known holes, `lists.rs` keeps them in `known-holes.db`, and `updates.rs`
compares both. `licenses.rs` looks for licenses, `downloaded.rs` for those outside of the project, and `sbom.rs` writes the SBOM.
`requests.rs` groups requests. What runs before them is found in `crates/flows/src/flows/`, `requests.rs` and `around.rs`. `rights.rs`
has workflows and agents. `look_for_harm` in `app/src/state/security.rs` searches for the sign in the top bar.
`crates/core/src/describe/security.rs` has the words, `app/src/security.rs` draws the page, `app/src/state/security.rs` keeps it.

Found out (2026-12-28):

- In a transcript, a token behind a line break looks like `\nsk-ant-...`, and one that was printed in color has an `m` in front. A pattern
  that wants a word to begin there misses both. `begins` in `patterns.rs` knows them.
- Private keys of the same kind all begin with the same 40 to 70 characters. So more of them has to count to tell them apart.
- One-off runs that scripts start (`claude -p`) are no sessions of the user, and aren't searched.
- All four lists of holes take 60 MB in the database. npm's takes 13 s the first time, the others 1 to 5 s. Within a week, about 1,000
  entries of npm change.
- Results were compared with a separate script on eleven projects: the same but for six holes, where the script was wrong.
- The SBOMs of four projects fit the official schema. Packages and links were the same as those of `npm sbom`, `uv export` and
  `cargo metadata`. pnpm, Yarn, Bun and Poetry were only tried with small files in the tests.
- The licenses of the 205 packages that `cargo metadata` lists for this project are the same as there (2026-12-29).
- To see the tab with real lists without the network or the user's settings, give the app its own `HOME` and `SIDESTACK_DATA`, set
  `known_holes`, and copy `known-holes.db` there.
- Tests make up their tokens when they run. One that is written out would be on the list, and GitHub refuses to take it.

## Milestone 16: pull requests

After this, the user reviews pull requests in Sidestack, and agents work on what was said, all of it also on GitHub.

- [x] A GitHub app of the user's own, created from the PRs tab, also in the View menu with ⇧⌘P
- [x] The open pull requests, and one with its changes, the threads below their lines, and the conversation
- [x] The user connects their real account
- [x] Agents push their branch and open a pull request, in the name of the app: `sidestack pr create` and `sidestack pr push`
- [x] Comments, answers and resolved threads in the user's name
- [x] The user approves and merges with a click, and agents merge what the user has approved: `sidestack pr merge`
- [x] A fresh agent reviews a pull request after a click, and writes its findings at their lines: `sidestack pr show` and `review`
- [x] Agents answer the threads that they have dealt with and resolve them, in the name of the app: `sidestack pr resolve`
- [x] Agents approve, as the app or in the user's name, if the user has chosen that: `sidestack pr approve`
- [x] What a pull request does to the insights, part by part
- [ ] Agents answer without resolving, and a button starts one on a pull request

Done when: an agent has fixed something that the user or a coworker asked for in a comment, and answered there.

Pointers: in `crates/core/src/github/`, `connect.rs` leads the user through GitHub, `login.rs` keeps and renews the login, and
`pulls.rs` reads. `bot.rs` there acts in the name of the app, and `crates/core/src/sending.rs` decides what may be pushed. Its tests
in `crates/core/tests/sending.rs` push to a real repository. `crates/core/src/describe/pulls.rs` has the words, `app/src/pulls.rs`
and `app/src/pulls/page.rs` draw the tab and a pull request, `app/src/state/pulls.rs` keeps them. `app/src/changes.rs` has the
changes themselves and the list of their files, also for commits. `crates/core/tests/github.rs` has the stand-in for GitHub and for
the browser. Comments are sent by `crates/core/src/github/writing.rs`, kept until then by `app/src/state/writing.rs`, and written in
`app/src/pulls/writing.rs`. Approving and merging has a `merging.rs` in the same three places: the one in the core also decides what an
agent may merge, which `crates/core/tests/sending.rs` tests. `crates/core/src/reviewing.rs` prepares a review and checks what comes of it,
with the instructions in `review-rules.md` beside it. `app/src/state/reviewing.rs` starts it and knows how far it is. The stand-in for
GitHub with a real repository is `crates/core/tests/hub/mod.rs`, which the tests of the window use, too. Agents resolve and approve through
`crates/core/src/settling.rs`, and `merging.rs` in the core decides in whose name. What one does to the insights is measured by
`crates/core/src/effect.rs`, with an `effect.rs` for the words in `describe/`, for the page in `app/src/pulls/`, and for what it keeps in
`app/src/state/`.

Found out (2026-12-29):

- To see the tab without GitHub, set `SIDESTACK_GITHUB` to the address of a stand-in, whose API is below `/api`, and give the app its own
  `HOME` and `SIDESTACK_DATA` with a `github.json`, as `sign_in` in the tests writes it.
- GitHub publishes the schema of its GraphQL API at `https://docs.github.com/public/fpt/schema.docs.graphql`. Both queries were checked
  against it with `graphql-core` for Python. Do that again after a change to them, as the stand-in in the tests takes any query.
- A token of the user works for 8 hours. What renews it works once, and for 6 months. So `token` in `login.rs` holds a lock, also against
  the command.
- A new right for the app only counts once the user has accepted it on the page of the installation, which is another one than that of
  the app. That is hard to find, so the right is a switch before the app is created. `sidestack pr push` on a branch
  without a pull request tries all of it, without writing anything.
- GitHub's list of rights says what a comment needs, but not what `resolveReviewThread` needs, as that is GraphQL. The buttons go by
  `viewerCanResolve` and `viewerCanUnresolve`. If GitHub refuses it all the same, the page shows why. Others found out that it wants
  `contents: write` besides `pull_requests: write`, also of an app (https://github.com/orgs/community/discussions/204269). With both, it
  worked for the app on 2026-12-30. The stand-in in `crates/core/tests/hub/mod.rs` refuses it without. Whether the user's own click needs
  it, too, isn't known.
- Git's own server is a program that comes with git, `git http-backend`. So a test can push over HTTP without anything else.
- Rune's diff view only draws the lines in sight when it scrolls itself, so the page of a pull request scrolls around it. What is below its
  title is as high as the window, and `scroll_pull` in `app/src/state/pulls.rs` has the wheel move the page first. Rune only brings
  things into view in the innermost of two such areas: what opens something further down also calls `scroll_to_bottom(PULL_PAGE)`.
- To swipe in a test, use `wheel_event` with its phases, as `wheel` doesn't belong to a swipe that `wheel_began` has begun.
- `baseRefOid` of a pull request is the main branch as of the last push to it. What `git merge-base` finds with that is where its changes
  begin, also when the main branch was merged into it or has moved on: so it was for #2 to #7 of this project (2026-12-31).
- Comparing one takes 0.5 s here. In a debug build, it takes about 10, so give scripts for the window time.
- GitHub answers a request for a repository that the app doesn't have with `NOT_FOUND`, also when it exists. Public ones can always be
  read.

## Milestone 17: several agents at once

After this, the user starts one ticket after the other without waiting, and gets a pull request for each.

- [x] A folder and a branch of its own for each ticket that is started, and for sessions without one
- [x] The Plan tab lists them with what their agents do, goes on there, and deletes them
- [x] `sidestack` commands are about what is checked out in the folder they run in
- [x] Agents that were started elsewhere get such a folder with `sidestack branch`
- [x] Each one is deleted once its pull request is merged and no agent is in it anymore
- [ ] Each one shows its pull request

Done when: two agents have worked on two tickets of a real project at the same time, and both pull requests were merged.

Pointers: `crates/core/src/worktrees.rs` makes, lists and deletes them, with tests in `crates/core/tests/worktrees.rs`. `is_for` tells which
ticket one is for, by git's description of its branch. `app/src/state/branches.rs` starts agents there, `app/src/branches.rs` draws the
list. What agents are told is the part "A folder of your own" in `crates/core/src/ticket-rules.md`.

Found out (2026-12-29):

- Building this project in a new worktree takes 45 seconds and 2 GB with a copy of `target/debug` that keeps the dates (`cp -cRp`), and 94
  seconds and 5 GB without them. The copy of 45 GB took 22 seconds and no space. Leave `incremental` out, it is of no use there.
- Until then, `sidestack gate` in a worktree inside a project measured the project's own folder, and `sidestack pr` would have pushed
  the branch that is checked out there. The check before each commit was right.
- Git's description of a branch goes along when the branch is renamed. The names of tabs in tmux don't.
- `git worktree remove` also deletes what git ignores, and refuses a locked folder and one with submodules (2026-12-31).

## Known problems

- Twice, the first shell of a new tmux server said `can't open pseudo terminal: device not configured`, from a zsh
  plugin of the user's prompt. It didn't come back in over 50 more shells, with and without Sidestack. The Mac had
  far fewer terminals open than it allows. If the user sees it, look at what else opened terminals at that moment.
- While an earlier reminder is still in Notification Center, macOS adds the next one there without a banner.
  Giving each its own id didn't change that. The user is fine with it: leave it.
- Starting at login also opens the window. Rune can't tell a login start from a normal one.
- Closing the app while a README is being written loses it.
- Agents name a project's transcript folder after its path, with `/` and `-` looking the same. With `my-app` in the
  settings, sessions of `my/app` are opened before they are recognized and dropped. With `my` in the settings and `my-app`
  beside it, those of `my/app` are missing.
- Build files take several GB. `cargo clean` frees them; the next build takes a few minutes.
