# Roadmap

A living plan. Whoever works on Sidestack updates it in the same commit as the code. History is in git.

## Goal

The user has many side projects and loses track of them: forgets where they stopped, or that a project
exists. Written notes never lasted, because keeping them up is work.

Sidestack is done when the user can open any project after weeks away and know within a minute where to
start, without ever having written a note for it, and when it reminds them of projects they left hanging.

Not a goal: managing tasks, changing projects, or tracking employer projects.

## Where it stands (2026-12-22)

- Works: finding projects, git facts, plans, sessions, summaries with sources, the `sidestack` command,
  and a window with the project list and briefings.
- The user's config uses Claude Sonnet 5.6 for summaries. Checked by hand on three projects:
  good, with one wrong ticket number. The local Qwen model presents old news as current.
- Not tried yet: writing a summary by clicking in the real window (only with scripted clicks and a
  stand-in for Claude), and anything on Linux.
- The app only starts from a terminal. It has no icon, no menu and is not installed.

**Next:** milestone 1.

## Milestone 1: a real Mac app

After this, the user starts Sidestack from Applications or the Dock like any other app.

- [ ] An app icon in the repository
- [ ] One command builds `Sidestack.app`, signed for this Mac
- [ ] Summaries work when started from the Dock, where `claude` is not on the search path
- [ ] A normal menu bar: About, Refresh, Close, Quit
- [ ] The window reopens where it was, at the same size

Done when: opened with a double click, it lists the projects and writes a summary.

Pointers: `rune bundle` (from Rune's `rune-cli`, not installed yet) takes `--id`, `--icon` and
`--sign-identity -`. Menus: `App::menu_item`. Window: `App::on_placement`, `App::window_placement`.
Command lookup: `llm.command` in `crates/core/src/llm.rs`.

## Milestone 2: the top bar icon

After this, Sidestack is always one click away, even with its window closed.

- [ ] An icon in the top bar that suits light and dark
- [ ] Its menu lists the projects that need attention; choosing one opens it in the window
- [ ] The menu has Open Sidestack, Start at Login (off by default) and Quit
- [ ] Closing the window keeps the icon; opening again shows current facts
- [ ] No measurable CPU use while the window is closed

Done when: the window can be closed and reopened from the icon all day without restarting the app.

Open question: which projects "need attention"? Proposal: active or cooling ones where work could get lost
(no git, no remote, unpushed commits), at most five.

Pointers: `rune::Tray`, `TraySpec`, `App::keep_running`, `App::release_gpu_when_closed`,
`rune::login_item`. Rune's `examples/background` does nearly all of this.

## Milestone 3: the weekly reminder

After this, the user hears about forgotten projects without opening anything.

- [ ] Once a week, one notification names up to three projects left hanging
- [ ] Clicking it opens Sidestack on the first of them
- [ ] A missed week is caught up once, not repeated
- [ ] It can be turned off

Done when: a reminder arrives from the installed app and its click opens the right project.

Pointers: the `rune-notify` crate, which needs the signed bundle from milestone 1. Choose projects with
code from facts, so no data is sent anywhere without being asked.

## Later, not planned in detail

- [ ] Actions per project from a config of Sidestack's own: open editor, open repository page, resume the last agent session
- [ ] Tickets of the user's own ticket system as a plan source: one project moved there, and its `tickets/` folder
      is frozen
- [ ] GitHub repositories that aren't cloned, only ones the user picks
- [ ] A full-screen terminal interface on the same core
- [ ] Linux: open a terminal (`app/src/terminal.rs` only knows Ghostty on the Mac), then try the app
- [ ] Links in READMEs and briefings that open when clicked

## Known problems

- Closing the app while a summary is being written loses that summary.
- A session from a deleted folder whose name looks like a group, such as `techscene-x`, is opened before
  it is recognized and dropped.
- Build files take several GB. `cargo clean` frees them; the next build takes a few minutes.
