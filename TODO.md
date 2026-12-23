# To do

Goal, current state and what was found out so far are in `docs/roadmap.md`.

## Next

## New

- [x] Find out why the app uses about 13% of one core while an agent works in its terminal
      Measured on 2026-12-23 with `ps -o time=` over 100 seconds. It may be drawing the terminal or the moving mark in the
      list. The mark alone took 4% at 30 frames a second, and now runs at 12.
- [ ] Open links in READMEs and summaries with a click
- [ ] Show GitHub repositories that aren't cloned, only ones the user picks
- [ ] Read tickets from the user's own ticket system as a plan
      One project moved there, and its `tickets/` folder is frozen.
- [ ] Check Hermes against real data, once it is installed on this Mac
      Finding its sessions, continuing them, and whether it takes a first message. All of it is built from its
      documentation only.
- [ ] Run on Linux
      `crates/core/src/terminals.rs` only knows Mac apps. Open a terminal there first, then try the app.
- [ ] Run Sidestack inside Tern, as a plugin
- [ ] Add a full-screen terminal interface on the same core
- [ ] Draw only the terminal when nothing else in the window changed
      Each print of an agent also builds the project list and the page again. A trial with Rune's `RetainedRegion`, which
      also left out rows that hadn't changed, took 12% of a core instead of 15. See milestone 6 in `docs/roadmap.md`.
- [ ] Draw the terminal less often while an agent prints and nobody types
      omp prints 20 times a second. Half as many prints took 9% of a core instead of 15. What is typed must still show at
      once.

## To try

Only the user can do these.

- [ ] The tabs of a project, above all Plan: is anything missing or in the way?
- [ ] The terminal with a real agent for a day, and through an update of Sidestack
- [ ] A new project in another folder, chosen in the system's folder window
- [ ] Sorting tickets in a real project
- [ ] Start next ticket: does the agent do only that one, tick it and stop?
- [ ] Minimize the window: does Sidestack go quiet in Activity Monitor?
