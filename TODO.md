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
      `app/src/state.rs`.

## New

- [ ] Show GitHub repositories that aren't cloned, only ones the user picks
- [ ] Read tickets from the user's own ticket system as a plan
      One project moved there, and its `tickets/` folder is frozen.
- [ ] Check Hermes against real data, once it is installed on this Mac
      Finding its sessions and continuing them. Both are built from its documentation only. In a trial on 2026-12-24,
      `sidestack show --facts` didn't list a session of Hermes 1.1.0, whose id began with `local-`. The cause isn't known.
- [ ] Run Sidestack inside Tern, as a plugin
- [ ] Run on Linux
      `crates/core/src/terminals.rs` only knows Mac apps. Open a terminal there first, then try the app.
- [ ] Add a full-screen terminal interface on the same core
- [ ] Draw the terminal less often while an agent prints and nobody types
      omp prints 20 times a second. Half as many prints took 9% of a core instead of 15. What is typed must still show at
      once.
- [ ] Draw only the terminal also when the user types, scrolls or selects in it
      What a program prints is drawn alone now, but each key and each step of the wheel still builds the whole window.
- [ ] Answer a ticket's question in the Plan tab, without opening the file
- [ ] Scroll to the heading when a link in a README leads to one, as in a table of contents
      Those links are plain text now, because Rune's Markdown has nothing to scroll to at a heading.

## To try

Only the user can do these.

- [ ] The tabs of a project, above all Plan: is anything missing or in the way?
- [ ] The terminal with a real agent for a day, and through an update of Sidestack
- [ ] A new project in another folder, chosen in the system's folder window
- [ ] Sorting tickets in a real project
- [ ] Start next ticket: does the agent do only that one, tick it and stop?
- [ ] The Ideas page: is it the right place, and what should happen to an idea's description when its project starts?
- [ ] Minimize the window: does Sidestack go quiet in Activity Monitor?
