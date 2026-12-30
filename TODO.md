# To do

Goal, current state and what was found out so far are in `docs/roadmap.md`.

## Next

- [x] Find out why the app uses about 13% of one core while an agent works in its terminal
      Measured on 2026-12-23 with `ps -o time=` over 100 seconds. It may be drawing the terminal or the moving mark in the
      list. The mark alone took 4% at 30 frames a second, and now runs at 12.
- [x] Draw only the terminal when nothing else in the window changed
      Each print of an agent also builds the project list and the page again. A trial with Rune's `RetainedRegion`, which
      also left out rows that hadn't changed, took 12% of a core instead of 15. See milestone 6 in `docs/roadmap.md`.
- [x] Open links in READMEs and summaries with a click
      Assumed: a link to a file of the project opens in nvim, or in its tab when it has one. To change that, see `follow` in
      `app/src/state/page.rs`.
- [x] Make Insights the first and default tab, then Plan, History, Map, Security, and Readme. throw agends.md as tab away
      Assumed: the tabs that the ticket doesn't name come after README: PRs, then Terminal. To change that, see `tabs` in
      `app/src/state/tabs.rs`. CLAUDE.md has no tab anymore either, and links to both files open in nvim.

## New

- [ ] Show GitHub repositories that aren't cloned, only ones the user picks
- [ ] Read tickets from the user's own ticket system as a plan
      One project moved there, and its `tickets/` folder is frozen.
- [ ] Check Hermes against real data, once it is installed on this Mac
      Finding its sessions and continuing them. Both are built from its documentation only. In a trial on 2026-12-24,
      `sidestack show` didn't list a session of Hermes 1.1.0, whose id began with `local-`. The cause isn't known.
- [ ] Run on Linux
      Do the tickets for Linux below first, then try the app on a real desktop with GNOME.
- [ ] Add a full-screen terminal interface on the same core
- [ ] Draw the terminal less often while an agent prints and nobody types
      omp prints 20 times a second. Half as many prints took 9% of a core instead of 15. What is typed must still show at
      once.
- [ ] Draw only the terminal also when the user types, scrolls or selects in it
      What a program prints is drawn alone now, but each key and each step of the wheel still builds the whole window.
- [ ] Answer a ticket's question in the Plan tab, without opening the file
- [ ] Scroll to the heading when a link in a README leads to one, as in a table of contents
      Those links are plain text now, because Rune's Markdown has nothing to scroll to at a heading.
- [x] Add the MIT license
      `LICENSE`, and `license` in each `Cargo.toml`. Packages also need the notices of what is in them: Rune, Ghostty's engine,
      the fonts and the other crates.
- [x] Ask for a folder on the first start
      The default folders in `crates/core/src/config.rs` are the user's own, so anybody else only sees "No projects found."
      The user's config has no `folders`: write those three into it before changing the default, or their projects disappear.
- [x] Let the user choose on the first start who writes summaries: Claude, a local model or nobody
      The default is a model at `localhost:1234`, which hardly anybody has. Nothing may leave the computer without a choice.
- [x] Say so when git or nvim isn't installed
      `tmux.rs` does it for tmux. nvim is typed into a shell without looking for it first.
- [x] Put the `sidestack` command into the Mac app
      `scripts/bundle.sh` only packs the window. Homebrew can link the command from inside the bundle.
- [ ] Sign the Mac app with a Developer ID, notarize it and pack it as a `.dmg`
      `scripts/release.sh` does all of it. Tried with `--trial`, so without a certificate and without Apple's check.
      Question: are the five secrets from `docs/releasing.md` on GitHub? Only the user can get them from Apple.
- [ ] Build releases with GitHub Actions from a tag
      The workflow is written but has never run. Needs the secrets, and the user's word before the first tag is pushed.
- [ ] Install on a Mac with Homebrew, from a tap of our own
      `Casks/sidestack.rb` in this repository. It installed a trial `.dmg` from a local copy of the tap on 2026-12-25. Try it
      from GitHub once there is a release.
- [ ] Build and test on Linux
      `scripts/zig.sh` only knows Macs with Apple silicon, and `app/tests/e2e.rs` only runs on macOS. Rune's own tests install
      `mesa-vulkan-drivers libvulkan1 libxkbcommon-dev libwayland-dev` first.
- [ ] Give the terminal its Ctrl keys on Linux
      Rune sets `mods.cmd` for Ctrl there and sends `Key::Command`. So `terminal_key` in `app/src/state/terminal.rs` copies on Ctrl+C
      and keeps the other Ctrl keys from the program, and `physical` in `app/src/terminal/ghostty.rs` has to know them.
      Assumed: copy and paste are Ctrl+Shift+C and Ctrl+Shift+V, as in other terminals.
- [ ] Bring the window back on Linux when the app is opened again
      The app goes on when its window is closed, but GNOME shows no tray icon without an extension, and a second start opens a
      second copy. Rune has `single_instance`, `set_app_id` and `Tray::host_shown`. There must be a way to quit, too.
- [ ] Find running agents on Linux without `lsof`
      It isn't always installed. `folders` in `crates/core/src/terminals.rs` can read `/proc/PID/cwd` there.
- [ ] Make icons and wording fit Linux
      The tray icon is black, also on a dark panel. The app icon is only there for Macs. `icon_font` in
      `app/src/terminal/mod.rs` only looks in a Mac's folders. Some texts name ⌘, System Settings, `brew` or `xcode-select`.
- [ ] Pack a `.deb` with `cargo-deb`
      The window, the command, a desktop entry named like the app's id, and the icon. It must name git, tmux and the libraries
      Rune loads while it runs, which no tool finds by itself: Vulkan, Wayland, xcb and xkbcommon. Build it on the oldest
      Ubuntu it should run on. Not with `rune bundle`: that can't name dependencies or add a second command.
- [ ] Pack an AppImage, for other kinds of Linux
- [x] Stop keeping what was said in sessions, if nothing needs it anymore
      Each session's last requests and last message were kept for summaries. Now only `sidestack show --json` has them.
      Question: may they go? What agents have deleted since is only there, in `sessions.json` in the data folder.
      Answer: yes, and the old summaries too.
- [ ] Show in History which session probably made a commit that none is found for
      By the files: a session changed the same ones shortly before. Only a guess, so it says "probably". In a trial on
      2026-12-25, this found 9 more of 36, but only 6 of 14 whose session was known (decision 44).
      Question: may Sidestack store which files a session changed, and when? Decision 42 allows only title, folder and times.
- [ ] Find the commits of opencode, Hermes and subagents in History
      Only the calls in transcripts of Claude Code, omp and pi are read, so the others' commits have no session. What a
      subagent does while its session waits for it is found.
- [ ] Show in a session what happened, only the turning points
      Between "Asked" and "Came out" on the session's page (decision 46): checks that failed and when they passed again,
      whether they ran after the last file change, and when the agent stopped with an error or the user stopped it. For
      example "10:31 Tests failed, passing since 10:44" and "11:38 Last file change. Tests not run since".
      Needs the commands and their results from the transcript, which `read` in `crates/core/src/sessions.rs` goes through.
      To find out first: how to tell that a command is a check, and that it failed, in each agent's transcripts. Files changed
      by commands aren't known, so "not run since" must not claim more than that.
- [x] Tell bug fixes also without the word "fix" in the subject
      Most of the user's commits don't have it, so "Past bug fixes" in the Insights tab stays empty there. Other signs could be a
      ticket that says so, or lines that were changed again days after they were written.
      Question: should agents mark a fix in the commit's subject, as with `fix:`? That would be exact, but only from then on.
      Answer: yes, by the rules that Sidestack gives them.
- [ ] Count how often each function changed, not only its file
      For hotspots in the Insights tab: in a file with one busy function, all long ones look hot now. `git log -L` tells, but it
      runs once for each function. `edit_line` in `app/src/state/terminal.rs` opens them.
- [ ] Open the commit of a bug fix with a click on its dot in the Insights tab
      `shows_commit` in `app/src/state/page.rs` only knows the History tab, and the way back leads there.
- [ ] Reach the Project menu on Linux
      Continue, New Session, nvim, Terminal and the repository page are only in the menu bar, which GNOME doesn't show. Rune can
      draw one in the window: `native_menu_bar` in `rune_kit`. Its keys use Ctrl there, which the terminal needs.
- [x] Don't count the changes of a deleted file for another one that got its name
      In the insights: delete `b.rs`, then move `a.rs` to `b.rs`. Relative churn lists the new one with the old one's changes.
      The same when `b.rs` is written anew. One that is brought back as it was keeps its past.
- [x] Take the dependency loops of `app` and `crates/core` apart
      16 of the 19 modules in `app` need each other, and 10 of 24 in `crates/core`. `sidestack insights loops` lists the links that
      close them. In `app`, most pages take `App` from `state`, which in turn knows the pages.
- [ ] Take the last loop apart, `copies` and `similar` in `crates/metrics`
      `similar` takes only `is_worth` from `copies`. That can move to `text.rs`.
- [ ] Let rules and loops see what is used inside of macros
      `format!("{}", rune::x())` in `crates/core` passes `sidestack gate`, tried on 2026-12-26 in a copy. `rust` in
      `crates/metrics/src/uses.rs` looks for paths, and tree-sitter has only single words inside of a macro. Nothing in this
      project is hidden that way: a script that looks at the text found as many links.
- [ ] Finish or drop the split of `crates/metrics/src/uses.rs` by language
      It was begun on 2026-12-26 and is in `git stash`, together with an example `probe`. The files are written, but `uses.rs`
      doesn't use them yet. Its functions `rust` and `names` were split since, so the files in there have older versions.
- [x] Follow a command or a request through the code, as the page Flows of `code-viz` does
      Needs to know which function calls which. `crates/metrics` only knows what files take from each other.
      Question: should that come over from `code-viz` into `crates/metrics`, about 2,000 lines for Rust, Go, Python and TypeScript?
      Answer: yes, but into a package of its own that can become a library later, together with Trace. It is `crates/flows`.
- [ ] Show on a commit's page in History which functions use what it changed and stayed the same
      The view Changes in the Map tab went by modules, where nearly everything was reached. By functions, a commit here is used by
      20 others in the middle, tried with `code-viz` on 2026-12-26. Its `changes/` compares two versions, about 850 lines.
- [x] Have git run the gate before each commit in the user's projects
      Nothing runs it now. Since 2.54, git takes hooks from its config: one entry for the user's folders in `~/.gitconfig`, tried on
      2026-12-26. It ran next to a project's own hook, and not outside of the folders. First needed: fail only for functions that
      are new above a limit or got worse, as all six other projects have old ones, up to 156. Measure what is staged, not what is
      on disk. Let commits pass when Sidestack is gone, and say so when git is too old.
      Question: on by default for new users, with a switch on the welcome page and in the settings, and off for those who have
      Sidestack already? Suggested: yes.
      Answer: yes, and turn it on for me, too.
- [ ] Start flows of the app itself at clicks and keys
      The window is one flow of hundreds of steps, because functions handed to `on_press` and the like aren't known as ways in. In
      `crates/flows/src/flows/marks.rs`, `hands` already has functions that are handed over next to a text.
- [ ] Flows: follow a command that sends a request to the project's own API into what that request does
      Trace does this already, see `with_sent` in `crates/core/src/leads.rs`. Two of five projects send some.
- [ ] Follow `pub use a::*` in Rust to where a name is written
      `handed_on` in `crates/flows/src/resolve/index.rs` knows only names that are written out.
- [ ] Flows and Trace: know the pages of a web app as programs
      `main.tsx` isn't one, so the picture that Trace starts with has only 9 % of the functions of one project. `program_in` in
      `crates/flows/src/flows/programs.rs` knows Go, Rust and Python. The script is named in `index.html`, and the way from there leads
      over values (`import { router }`) and `<Page />`, not over calls.

- [x] Security: a tab with keys and tokens that leaked
      In files, commits and sessions, and files such as `.env` that git doesn't ignore. Also `sidestack security` for agents. Milestone 15
      in `docs/roadmap.md`.
- [x] Security: have the check of commits refuse new keys and tokens
- [x] Security: list the updates that close known holes
      From the public lists OSV, KEV and EPSS, downloaded for the languages in use. Also `sidestack security uses PACKAGE` for all projects.
- [x] Security: group requests by what runs before them
- [x] Security: loose ends
      Workflows on GitHub without set permissions, agents that may do too much, and an icon in the top bar for what can't wait.
- [x] Security: an overview of all packages, and an SBOM
- [x] Security: ask to read the licenses of Rust and Go packages in `~/.cargo` and `~/go`
- [ ] Give the field in the Map tab its keys while the terminal is beside it
      `map-search` in `app/src/map/start.rs` isn't in `keys_are_taken` in `app/src/state/terminal.rs`, so the terminal should get what is typed
      there. Read in the code on 2026-12-28, not tried. The field in the Security tab has it.
- [x] PRs: connect GitHub with an app of the user's own, and show the open pull requests with their changes and comments
      A tab PRs. The app is private, so it works in the user's own repositories, not in those of organizations (decision 74).
- [x] PRs: write comments, answer them and resolve threads in the user's name
      A “+” beside each line, “Answer” and “Resolve” in the threads, and a field below the conversation (decision 77).
- [ ] PRs: agents read the open threads and answer them, in the name of the app
      More for the command `sidestack pr`, and a button that starts an agent on a pull request. `bot.rs` in `crates/core/src/github/` acts
      in the name of the app. Only pass on comments of the owner, members and collaborators (`authorAssociation`), as anybody can write
      in a public repository. An answer about a fix waits until its commit is pushed, with `sidestack pr push`. Each comment begins with
      the name of the agent, and none approves.
- [x] PRs: agents push their branch and open a pull request, in the name of the app
      `sidestack pr create` and `sidestack pr push`, once the user has given the app the right to write code (decision 75).

## To try

Only the user can do these.

- [ ] The tabs of a project, above all Plan: is anything missing or in the way?
- [ ] The Insights tab: which parts tell you something, and which can go?
- [ ] The Map tab: can you tell from it what a project is made of? What is missing?
- [ ] Flows and Trace in the Map tab, best in a project that you haven't touched for a while: do they tell you how it works? Do you use
      the drawing or the list?
- [ ] The Security tab: does it tell you what to do, up to the click on Revoked? Is anything on it that isn't worth your time?
- [ ] Connect GitHub in the PRs tab of a project, as `README.md` describes it, and open a pull request. So far, only a stand-in for
      GitHub was tried: does each step work, and does the README say what you need to know?
- [ ] The top bar: are the icons clear without pointing at them?
- [ ] The Project menu in the menu bar and its keys: ⌘↩, ⌘E, ⌘T and ⇧⌘R. Also with the window closed, which should come back
- [ ] The terminal with a real agent for a day, and through an update of Sidestack
- [ ] A new project in another folder, chosen in the system's folder window
- [ ] Sorting tickets in a real project
- [ ] Start next ticket: does the agent do only that one, tick it and stop?
- [ ] The Ideas page: is it the right place, and what should happen to an idea's description when its project starts?
- [ ] Minimize the window: does Sidestack go quiet in Activity Monitor?
- [ ] Write a README for a project that has none: is it right, and is anything in it that shouldn't be?
- [ ] Join the Apple Developer Program, about $99 a year
      The first step in `docs/releasing.md`. Without it, macOS refuses Sidestack on other Macs.
- [ ] Make the certificate and the key, and add the five secrets on GitHub
      Steps 2 to 5 in `docs/releasing.md`. Then answer the question in the ticket about signing, under New.
- [ ] Allow the first release: pushing `main` and the tag `v0.1.0`
      Tell an agent, which then pushes, watches the workflow and tries the install from GitHub.
