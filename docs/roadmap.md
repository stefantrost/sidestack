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
- Installed in Applications, with an icon in the top bar that stays when the window is closed.
  `scripts/bundle.sh --install` updates it; Sidestack must not be running.
- The user tried the menus, the top bar icon, the settings and clicking a notification in the installed app:
  all work. The user set the reminder to Wednesday 15:00, so the first weekly one is due 2026-12-23.
- To see what macOS did with a notification: `/usr/bin/log show --last 15m --predicate 'process ==
  "NotificationCenter" AND eventMessage CONTAINS "sidestack"'`. "displaying as banner" means it was shown.
- Not tried yet: anything on Linux.

**Next:** milestone 4. Also see whether the weekly reminder arrives by itself, the only open box of milestones
1 to 3.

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

- [ ] Once a week, one notification names up to three projects left hanging (the notification works, sent
      with "Show one now"; none has come by itself yet)
- [x] Clicking it opens Sidestack on the first of them
- [x] A missed week is caught up once, not repeated
- [x] A settings window for the reminder's day and time, turning it off, start at login, and who writes
      summaries

Done when: a reminder arrives from the installed app and its click opens the right project.

Pointers: `crates/core/src/reminder.rs` decides when and what, `app/src/state.rs` checks every minute.
"Show one now" in the settings sends one without counting it as the weekly one. macOS asks for permission at
the first notification. Notifications only work from the app bundle.

## Milestone 4: continue where you left off

After this, one click in Sidestack puts the user back to work on a project. They mostly want a coding agent
and use nvim as editor. They switch between terminals: Tern and Ghostty, often with one tmux session per
project that keeps Claude Code running for weeks.

- [ ] Choose Tern or Ghostty next to the buttons; the last choice is remembered
- [ ] Continue the project's last agent session in a new tab
- [ ] Start a new omp session in the project
- [ ] Open the project in nvim
- [ ] Open the repository page, when there is a remote
- [ ] Go to the agent when one is already running in the project, in any terminal, instead of starting a second one
- [ ] Show in the list which projects have an agent working or waiting for the user

Planned behavior, told to the user:

- One main button. An agent is running in the project: go to it, one that waits for the user first. Otherwise:
  continue the newest session, in the folder and the tool it was started in. No session: start omp.
- A session whose transcript or folder is gone can't be continued, so the button starts omp instead.
- Running agents are found by process and folder, whatever terminal they are in. Status is refreshed while the
  window is open, not while it is closed.
- An agent in a tmux session no terminal shows: open a tab attached to that session.
- An agent in a terminal that can't be told to show a tab: say where it runs, don't start a second one.

Try first, because the rest depends on it: whether Tern comes to the front, and what happens with no Tern
window open. The user allows opening test tabs in Tern, closing only those, and one short message to Claude.
Ghostty needs macOS's permission to be controlled, which shows a prompt: ask first.

Done when: the user gets from a project in Sidestack to its last conversation with one click.

Found out (2026-12-22, Tern 1.0.2, omp 19.8.9): `tern docs` is the manual. `tern agents --json` lists running
agents with folder, state and omp session file, also from outside Tern. It covers every project, so drop those
outside the groups at once, before looking at anything but the folder. By the manual, not tried:
`tern new tab --cwd DIR -- COMMAND` and `tern focus BLOCK`. `omp --resume` takes an id or a path,
`claude --resume` an id. `sessions.json` is keyed by transcript path but holds no ids. Of 27 sessions, 23
are Claude Code's. The terminal button opens Ghostty.

Claude Code 2.1.345 keeps `~/.claude/sessions/PID.json` for each running session: folder, session id, `status`
(only `idle` seen so far) and its place in tmux. It is undocumented, so do without it when it is missing or
different. The folder holds every project's files: get the process's folder first and open only those in the
groups. omp has no such file found; its status comes from Tern. Ghostty 1.4.0 can be scripted: `Ghostty.sdef`
in its bundle has terminals with `tty`, `pid` and `focus`. For tmux, match the agent's tty with
`tmux list-panes -a`, then the client's tty with the terminal's tab.

## Milestone 5: a new project view

The user wants to change how the window shows a project. What to change is not discussed yet: ask first.

## Milestone 6: closer to the agent

- [ ] Give a new session Sidestack's summary, so it knows where the project stands. Tell the agent to check it
      against the project, because summaries can be wrong
- [ ] Sidestack inside Tern, as a plugin

## Later, not planned in detail

- [ ] Tickets of the user's own ticket system as a plan source: one project moved there, and its `tickets/` folder
      is frozen
- [ ] GitHub repositories that aren't cloned, only ones the user picks
- [ ] A full-screen terminal interface on the same core
- [ ] Linux: open a terminal (`app/src/terminal.rs` only knows Ghostty on the Mac), then try the app
- [ ] Links in READMEs and briefings that open when clicked
- [ ] Choosing the project folders in the settings; for now only in the config file

## Known problems

- While an earlier reminder is still in Notification Center, macOS adds the next one there without a banner.
  Giving each its own id didn't change that. The user is fine with it: leave it.
- Starting at login also opens the window. Rune can't tell a login start from a normal one.
- Closing the app while a summary is being written loses that summary.
- A session from a deleted folder whose name looks like a group, such as `techscene-x`, is opened before
  it is recognized and dropped.
- Build files take several GB. `cargo clean` frees them; the next build takes a few minutes.
