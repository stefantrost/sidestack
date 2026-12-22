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
- Settings (⌘,) and the weekly reminder are installed. "Show one now" asked for permission and showed a
  banner. The user set the reminder to Wednesday 15:00, so the first weekly one is due 2026-12-23.
- To see what macOS did with a notification: `/usr/bin/log show --last 15m --predicate 'process ==
  "NotificationCenter" AND eventMessage CONTAINS "sidestack"'`. "displaying as banner" means it was shown.
- Not tried yet: anything on Linux.

**Next:** the user tries the open boxes of milestones 1 to 3. All of them are built; none needs more code
unless a try fails.

## Milestone 1: a real Mac app

After this, the user starts Sidestack from Applications or the Dock like any other app.

- [x] An app icon in the repository
- [x] One command builds `Sidestack.app`, signed for this Mac
- [x] Summaries work when started from the Dock (tried with the Dock's environment, not in the bundle)
- [ ] A normal menu bar: About, Refresh, Close, Quit (the menus are there; choosing items is not tried)
- [x] The window reopens where it was, at the same size

Done when: opened with a double click, it lists the projects and writes a summary.

Found out: macOS does not let agents script other apps' menus and windows here, so menu items need the
user or a test. A full release build takes about 6 minutes, later ones seconds.

## Milestone 2: the top bar icon

After this, Sidestack is always one click away, even with its window closed.

- [x] An icon in the top bar that suits light and dark
- [ ] Its menu lists the projects that need attention; choosing one opens it in the window (tested without
      the real menu)
- [ ] The menu has Open Sidestack, Start at Login (off by default) and Quit (turning on Start at Login is
      not tried)
- [x] Closing the window keeps the icon; opening again brings the window back in the same place
- [x] No measurable CPU use while the window is closed

Done when: the window can be closed and reopened from the icon all day without restarting the app.

Found out: new icons appear at the far left of the top bar's icons. To test closing and reopening the real
window, build a throwaway version that calls `AppHandle::close` and `open` from a thread.

## Milestone 3: the weekly reminder

After this, the user hears about forgotten projects without opening anything.

- [ ] Once a week, one notification names up to three projects left hanging (the notification works, sent
      with "Show one now"; none has come by itself yet)
- [ ] Clicking it opens Sidestack on the first of them (not confirmed)
- [x] A missed week is caught up once, not repeated
- [ ] A settings window for the reminder's day and time, turning it off, start at login, and who writes
      summaries (day and time work in the installed app; the other three are only tested)

Done when: a reminder arrives from the installed app and its click opens the right project.

Pointers: `crates/core/src/reminder.rs` decides when and what, `app/src/state.rs` checks every minute.
"Show one now" in the settings sends one without counting it as the weekly one. macOS asks for permission at
the first notification. Notifications only work from the app bundle.

## Later, not planned in detail

- [ ] Actions per project from a config of Sidestack's own: open editor, open repository page, resume the last agent session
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
