# Decisions

Newest last. Don't edit an entry: to change a decision, add one that says which it replaces.
"User" means the user decided it. "Agent" means an agent chose it and the user has not objected.

## 1. Derive everything, ask for no upkeep (user, 2026-12-22)
Earlier notes died because they had to be kept up. Sidestack reads traces that exist anyway. It never asks
the user to enter a status or a next step.

## 2. Read-only (user, 2026-12-22)
Sidestack never changes a project: no commits, no fetch, no files. So "unpushed" means as of the last
fetch. The user said "at least for now", so this may change, but only by asking.

## 3. Only personal, playground and techscene (user, 2026-12-22)
Employer projects, which sit in folders next to them, stay out, including their agent sessions.

## 4. Rust, with the core apart from the UI (user, 2026-12-22)
The user wants a Mac app, a terminal version later and Linux as a possibility. That ruled out Swift for the
core. `crates/core` must not depend on Rune, so the UI can be replaced.

## 5. Rune for the window (user, 2026-12-22)
Chosen over Tauri, to have one language and no web layer. Rune is two months old, changes daily and takes no
pull requests. That risk is accepted for a personal tool: the revision is pinned, and Tauri is the fallback.

## 6. Keep a digest of every session (agent, 2026-12-22)
Claude Code deletes old transcripts. Each session's title, last requests and last message are stored with
secrets removed, so a project's history outlives them. Forks of a session are merged, scripted runs skipped.

## 7. The LLM explains, code states facts (agent, 2026-12-22)
Git and file facts are shown as read. Summaries may cite only sources they were given, and next steps only
sources that can hold open work, which excludes frozen plans. Undated statements get their source's date.

## 8. Claude Sonnet 5.6 through the `claude` command (user, 2026-12-22)
The local 35B model was slow, loud and presented old news as current. Rewording the instructions twice did
not help. Sonnet fixed it and needs no API key. The built-in default stays local, so that nothing leaves a
computer without the user's config saying so.

## 9. Summaries in the window only on request (agent, 2026-12-22)
Selecting a project shows the stored summary. Writing one needs a click, because moving through the list
would otherwise send every project to Claude. The command writes one when it is missing or out of date.

## 10. Plain Markdown files for plan and decisions (agent, 2026-12-22)
`AGENTS.md` stays short and points to the rest, one roadmap holds state and plan, one log holds decisions.
Checkboxes and the name `docs/roadmap.md` let Sidestack read its own plan. Split the log into `docs/adr/`,
as in another project of the user, when it gets too long to read in one go.

## 11. The app runs `claude` through the login shell, and never with an API key (agent, 2026-12-22)
The user's Claude login is a token in `~/.zprofile`, which apps started from the Dock don't read. Running
the command through the login shell gets it without storing it. The same file sets `ANTHROPIC_API_KEY`, which
Claude Code may prefer and bill per use, so Sidestack always removes it for its own calls.

## 12. Our own bundle script (agent, 2026-12-22)
`rune bundle` would need another tool built from Rune's source. For one Mac, a property list, two copies and
an ad-hoc signature do the same. Consider `rune bundle` again for Linux packages or for giving the app away.

## 13. The top bar lists work at risk (user, 2026-12-22)
Its menu shows up to five active or cooling projects whose work exists only on this computer: no git, no
remote, or unpushed commits. `Facts::work_at_risk` decides. Dormant projects are left to the weekly reminder.

## 14. Settings live in the config file, and the window edits it (user asked for settings, agent chose how, 2026-12-22)
There is one place for settings, which people can also edit by hand. A change keeps everything else in the
file and follows links into a dotfiles folder. Switching summaries back to the local model also takes back
the permission to send data.

## 15. What the reminder names (agent, 2026-12-22)
Projects untouched for a week with unfinished work: open plan items, or anything uncommitted, unpushed or
without a remote. Those not named for the longest time come first, so old projects get their turn. Changing
the day or time starts counting anew, so that a new time earlier in the week doesn't send one at once.

## 16. Running agents are found by process, not by terminal (user asked for any terminal, 2026-12-22)
The user keeps Claude Code running for weeks in tmux, where Tern doesn't see it. Resuming such a session would
start a second copy. So every process is checked for an agent, then its folder, and nothing more is read about
it unless that folder is in a group. Tern's own list adds the agents without a terminal and omp's state.

## 17. Commands are typed into a shell (agent, 2026-12-22)
A tab runs the user's shell, and Sidestack types the command there. The alternative, running the command as the
tab's program, would miss what the user's profile sets up and close the tab when the agent ends. Session ids
come from file names, so only letters, digits and dashes are accepted.

## 18. Databases of agents are read with SQLite built in (agent, 2026-12-22)
opencode and Hermes keep every project's sessions in one database. Queries name the group folders, so nothing
about other projects is read. The `sqlite3` command would save a dependency, but isn't on every Linux computer.

## 19. End-to-end tests run the app without a screen (user asked for them, 2026-12-22)
They start the real app in a made-up home folder and click by Rune's `--script`. Stand-ins for Tern, `open`,
`osascript`, `ps` and Claude note how they were called. So the app must call these by name, not by full path, and
look in `~/Applications` first. macOS doesn't let the agent click in the installed app, so the menu bar, the
top bar icon, notifications and what Tern and Ghostty do with a command still need a person.

## 20. Installed agents are looked for in the usual folders (agent, 2026-12-22)
Apps from the Dock don't get the user's search path. Asking an interactive shell would be exact, but takes half
a second and runs whatever the user's profile starts. An agent in an unusual folder is missing from the menu.

## 21. No tab for other documents (user agreed, 2026-12-22)
A project may have dozens of files in `docs/`; one of the user's has 17. An editor is better for browsing
those, and nvim is one click away. The tabs show only what tells where a project stands and how it works.

## 22. A terminal with Ghostty's engine, on Rust and Rune (user, 2026-12-23)
Tried side by side with Alacritty's engine: the same for nvim and git, and both fast enough. Ghostty's gets emoji
right and brings the handling of keys, mouse and pasting, which would be ours to maintain otherwise. The price is
Zig for building it. Rewriting Sidestack in Zig was considered and dropped: it would mean a new interface library
and gain neither speed nor memory. Agents run in tmux, so that they survive an update of Sidestack.

## 23. The terminal as a tab or a split (user asked for the split, 2026-12-23)
The tab stays for full size; the split shows the page next to it. There is one terminal per project, so it is in
one of the two, never both. ⌘J as in VSCode, because keys without ⌘ belong to the terminal. In a split all of the
page scrolls, also its buttons, since little may be left of its height.

## 24. New sessions don't get Sidestack's summary (user, 2026-12-23)
It was planned for milestone 7. What an agent has to know about a project belongs in the project's `AGENTS.md`, which
agents read anyway. Handing over a summary would be a second source for the same thing.

## 25. How a turn ended is read from the agent's own files (agent, 2026-12-23)
The alternative, hooks in each agent that report to Sidestack, would be exact but change the user's settings for each of
them. The end of a transcript says the same: an error, a stop by the user, or the last words. Agents mostly ask in plain
text, so a last message that ends with a question mark counts as a question.

## 26. The user chooses the folders in the settings (user, 2026-12-23)
Replaces decision 3: any folder can be added, and those three are only the defaults. What isn't added stays
unread, employer projects too. A folder either holds projects or is one, and the user says which when adding it. Going by
a `.git` inside would be wrong for the many projects without one. No folder may be inside another one, because its
projects would be there twice.

## 27. Groups are the user's own, and optional (user asked for them, agent chose how, 2026-12-23)
The list by activity stays the default. In the other view, projects without a group are listed by folder, so that new
ones show up without any upkeep (decision 1). Groups are kept in the data folder, not in the config: they are changed by
dragging, and nobody would edit them by hand.

## 28. Sidestack may create a project's folder (user, 2026-12-23)
The one exception to decision 2. It creates an empty folder when the user asks for a new project, and never touches
anything that is there already. What goes into it, git included, is up to the user or their agent.

## 29. The plan is what the project's files say (user, 2026-12-23)
The Plan tab reads checkboxes and tickets, and shows how old they are. An LLM could also find finished items nobody ticked
and plans in projects without a file, but it can be wrong, sends data and uses the user's limit. Keeping the file right
is up to the agents, told by the project's `AGENTS.md`.

## 30. Tickets are lines in `TODO.md`, and Sidestack changes that file (user, 2026-12-23)
The second exception to decision 2, with decision 28. The user wanted tickets that agents record and do from top to
bottom, in an order the user sets. The place in the file is the order, so agents need nothing but the file, and no LLM is
involved in moving one. Only the ticket's own lines change, and nothing when the ticket isn't as the user saw it anymore.

Not one file per ticket, as in Backlog.md: that needs another tool in each project, and is only worth it with much text per
ticket or several agents at once. Not the user's own ticket system: it needs a server. Agents add to `New`, not to `Next`,
so that none of them puts work in front of another. The rule for that is in the user's global instructions for agents.

## 31. Sidestack's own plan is in tickets (user, 2026-12-23)
Changes decision 10: `TODO.md` holds what to do, and `docs/roadmap.md` keeps its name but only goal, state and what was found
out. As a plan with everything ticked, it is still a source for summaries.

## 32. A question is settled when the user goes on elsewhere (agent, 2026-12-23)
Agents often end with a polite question, and the user leaves the session open and starts another one. The user reported that
the question mark never went away. Now it does once they wrote to another session of the project after the question. The
risk: with two agents at once, writing to one also settles what the other asked. Going away after a day, like the check
mark, would keep old ones for a day and lose real questions. A permission or choice that stops an agent always stays.

## 33. Ideas are a Markdown file beside the projects, on a page of their own (user chose the page, agent the rest, 2026-12-23)
A section in the project list would grow a list that is long already, and a project named `ideas` has no way from an idea to
a project. The file has the format of `TODO.md`, so that nvim and agents can work with it and the same careful code changes it.
It isn't in the data folder, where nobody would look for something they wrote themselves.

## 34. The ideas are in the data folder after all (user, 2026-12-23)
Changes the place in decision 33. That is where a Unix system keeps an app's data, and where the rest of Sidestack's is. The
folder with the projects can be anywhere, or not exist. A button opens the file in nvim, since nobody would type that path.
Agents don't come across the file there: one that should add ideas needs to be told where it is.

## 35. Agents that Sidestack starts do tickets on branches and don't wait for answers (user, 2026-12-24)
A question used to stop a feature, and half of it was in the way of the next ticket. The user chose a branch for every ticket,
and three ways to go on: assume and note it, split the ticket, or park it with the question. Not worktrees: tickets are done
one at a time, and each worktree needs its own build and shows up as another project. Finished branches are merged without
asking, because the next ticket starts from the main branch and its `TODO.md` has to have the tick.

The rules are given with the command that starts an agent, not written to the user's global instructions or to projects
(decision 2). They are in a file in the data folder, because the command is typed into a shell, where a long line can be cut
off. The file isn't for editing: Sidestack writes it anew when it differs.

## 36. Links to files open in nvim, and only inside the project (agent, 2026-12-25)
Most links in the user's own documents lead to files, not to the web. Those open in nvim, like everything else to edit, or in
their tab when they have one. Not with the system's `open`: it starts apps and scripts, and a README can come from anybody.
For the same reason, a link can't leave the project's folder, not even through a link in the file system, and one to another
app, such as `other:app`, is plain text. Pages and mail addresses go to `open`, which hands them to the browser or mail program.

## 37. Everything opens in Sidestack's own terminal (user, 2026-12-25)
The user works in it and didn't use the links to Tern and Ghostty anymore. So nvim, shells and agents always open there, in
tmux, and there is nothing to choose. That also takes out what only worked on a Mac, and the permission for Ghostty that macOS
asked for after every update.

Agents are still found in any terminal by process (decision 16), so that none is started twice, but only those in tmux can be
shown. Tern isn't asked for its list anymore, so agents in its own chat, which have no terminal, are missing. Config files
from before may still name a terminal: it is ignored, because refusing it would keep the app from starting.

## 38. Nothing is set until the first start asks (user agreed, 2026-12-25)
Changes the defaults in decisions 8 and 26. Three folders of the user's and a local model that hardly anybody runs made no
sense for others. Now no folder is read and nobody writes summaries until the user says so. With nobody, stored summaries are
hidden, because they would only get older. The page for it is made of the same parts as the settings, and is back when the last
folder is removed.

## 39. Our own scripts also make the release (agent, 2026-12-25)
Decision 12 left this open. `rune bundle` can sign and pack for a Mac too, but has no place for a second program such as the
`sidestack` command, and would be one more tool to build. `scripts/release.sh` needs little more than Apple's own tools. Local
builds run under the same restrictions as signed ones, so that what they forbid shows early.

## 40. The Homebrew cask is in this repository (agent, 2026-12-25)
Homebrew's own list wants apps that are widely known. A repository `homebrew-tap` would save users one line, but the release
workflow would need a key for it. Here it needs none, and the version in the cask is changed with a commit to `main`. Updates
come with `brew upgrade`; Sidestack doesn't look for them itself.

## 41. The README takes the place of summaries (user, 2026-12-25)
Ends decisions 7 and 9. A project opens on its README, which is there anyway, and what is next is in the Plan tab. Where there
is no README, a button has the chosen LLM write one: the third exception to decision 2. It never replaces a file and commits
nothing. The command never asks an LLM anymore, so `--facts` and `--refresh` are gone.

Agent's choice: the LLM gets the project's own files and commits, and nothing from sessions. A README is often published, and
what was said to an agent is private. It isn't an agent in the terminal either: that would need more of the user's limit and
work only with some of the choices in the settings. Summaries written so far stay in the data folder, but nothing reads them.

## 42. Nothing that was said in a session is kept (user, 2026-12-25)
Changes decision 6. The excerpts were there for summaries, and what isn't needed shouldn't be stored. Of each session, only the
title, folder and times are left, so that the history of a project still outlives its transcripts. An older `sessions.json`
loses the excerpts when it is read. The user's old summaries were deleted by hand.

## 43. The old terminal setting isn't accepted anymore (agent, 2026-12-25)
Ends the last part of decision 37. Nothing has been released yet, so the user's settings file was the only one known to have
it, and the line was taken out there. Any other file with `terminal` is refused with an error that names the setting.

## 44. History puts commits below the session that made them (user, 2026-12-25)
A commit belongs to a session when the agent was running a tool call that mentions "commit" at the second the commit was first
made. That time survives amending and rebasing, the hash doesn't. When two sessions fit or none does, it says "No session
found" instead of guessing. Of the calls, only the times are stored, as decision 42 asks.

Tried on real transcripts: all 57 commits of this project had exactly one session. In another project 14 of 50 did, and no
commit call was running for the other 36. Going by when a session was active would have given 22 of those to one.

Not chosen:

- A Git hook that notes the session, for agents that Sidestack starts. It is exact, but finds nothing more so far, and only new
  commits. It would help when two agents commit in the same second. Git 2.54 takes one from the environment
  (`hook.NAME.command`) and still runs the project's own.
- A mark in the commit message: Sidestack doesn't write to projects (decision 2).
- Bars or lanes for sessions at the same time. They hardly ever are, so words are enough.
- Letting the user correct a match: no upkeep (decision 1).

## 45. A session's details are read when it is opened (user asked for them, agent chose how, 2026-12-25)
A click on a session in History shows each message of the user, the last thing the agent said about it, and the commits made
until the next message. It is read from the transcript each time and stays in memory, so decision 42 holds: when the agent
deletes the transcript, only title, times and commits are left. What looks like a password is removed, as in titles.

What the agent says between its steps and what its tools print are left out, because that is most of a transcript and tells
little afterwards. Long messages and answers only begin, with a button for the rest. The newest is on top, as in the list: the
user mostly wants to know where they stopped. It takes the place of the list, because one session can fill many screens.

## 46. A session opens on what is left for the user (user, 2026-12-25)
Changes decision 45: the conversation is folded at the end. The page answers what the agent did and what the user has to do, in
the parts and order the user gave. All of it comes from git, `TODO.md` and the transcript, without an LLM, and is read when the
page opens. What can't be known is left out, or the page says so.

Agent's choices:

- A question counts as open until the user writes in that session, also when they went on in another one. The project list
  settles it then (decision 32), but here the user asks what is left of this session.
- A line in `TODO.md` is the session's when one of its commits or its editing tool added it. It is shown while it is in the
  file, a question until it has an answer or its ticket is done.
- "Merged" means into the main branch: the one the remote names, or else `main` or `master`. Before, it meant into the branch
  that is checked out, so with a ticket's branch checked out, the main branch looked unmerged.
- Files count as the session's when the agent's editing tools changed them and no commit has them since. Those changed by a
  command aren't noted anywhere.
- The cost is what the agent noted, with subagents. It is left out when some of the work has no price, as when Claude Code
  hasn't added up its last messages yet.

## 47. A commit's changes are shown in Sidestack, by Rune's own diff view (user asked for them, agent chose how, 2026-12-25)
A click on a commit, in History or on a session's page, shows its message and its diff. It takes the place of the whole page, not
only of the tab, because code needs the room, and leads back to where the click was.

- Rune's diff view does the drawing: words that changed, folded lines, keys, large files. An own one would be a lot of code, and
  a pager in the terminal would need a program for that.
- Syntax colors make the app 1.7 MB larger, of 55. The user reads code there, so they are on.
- One column with wrapped lines, because the user has the terminal next to it. Two columns are left out until someone asks.
- git sends the whole files, so that folded lines open without asking it again. Above 8 MB it sends three lines around each change,
  and above 32 MB the page says that the commit is too large.
- "Open in nvim" on each file only opens it, for now (user). A file that is gone, isn't text or leads out of the project has no
  such button, for the reason in decision 36.

## 48. Where a project stands is in the top bar, and what to do with it in the menu bar (user, 2026-12-25)
The name, the tabs and an icon for each fact share the window's top bar, so the page begins with its text. It is the bar that was
there: one inside the page would show the name twice, and next to the terminal it would be too narrow. The buttons are items of a
menu "Project" in the Mac's menu bar, with keys. That changes decision 23: with a split, only the page scrolls.

The user chose from proposals:

- The folder and the branch are always there, the other icons only when there is something to tell, with the number beside them.
  Pointing at one shows the sentence that was on the page.
- The way back to work stays one click away: the icon for the agent goes to it, continues the last session or starts one. It is
  there without an agent, too.

Agent's choices: what is only on this computer has the color of a warning, as the menu of the icon in the system's top bar lists
it. That a plan is frozen has no icon, because the Plan tab says it. In a small window the name goes first, then the tabs scroll.

## 49. Insights are ranked lists with a bar behind each line (user chose what to show, agent how, 2026-12-25)
The user asked for lines of code, function length, complexity, hotspots, relative churn, past bug fixes, change coupling and
change entropy, and had no idea yet how to show them. All are on one page. Each part says first what it comes to, in a sentence.

- Lists, not a map of circles or rectangles as CodeScene has: people compare lengths side by side better than areas (Cleveland
  and McGill), a list also has room for the names, and a click on a line leads to the code. A map helps with thousands of files.
- Function length and complexity: one bar of four classes, because a few very long functions disappear in an average. The limits
  are those of the Software Improvement Group: 15, 30 and 60 lines, and a complexity of 5, 10 and 25.
- Hotspots: lines of the function times the changes of its file, for functions above 30 lines, as the user defined them. Since
  decision 54, they are measured in another way.
- Relative churn: lines replaced, compared to the file's size now. Of each commit, that is the smaller of added and removed. The
  study it comes from (Nagappan and Ball, 2005) counts all changed lines. Tried on real projects, that put every file of a young
  one at about 1.4 times its size, only because it had been written since.
- Past bug fixes: a dot for each on a line of time, which shows whether bugs come back or all came in one week. A fix is told by
  words in the commit's subject. That misses those that don't say so, and the page says how it counts.
- Change coupling: pairs, not a graph. The limits are Code Maat's: together at least 5 times and in 30 % of their changes. Pairs in
  different folders have a color, because one doesn't expect those.
- Change entropy: as a number of files, two to the power of the entropy. "Spread over about 9 files" says something, "3.2 bits"
  doesn't. Compared with what is usual in the project, because there is no limit for good or bad (Hassan, 2009).

History is the year before the latest commit, so that a project left alone still has some. Commits that change more than 30 files
are left out, as a new formatting would hide everything else. Tests are only counted: long ones are normal. A file has the past of
its earlier names, but not that of a deleted file whose name it got, unless that one was brought back as it was.

## 50. Functions are read with tree-sitter (agent, 2026-12-25)
Its parsers know where a function ends and what is a decision, also in code that doesn't compile. The languages are those of the
user's projects. They make the app 11 MB larger, of 56 before, most of it for Swift and TypeScript. The command doesn't use them
and stays as it is. To count another language takes one line in `LANGUAGES` in `crates/metrics/src/language.rs`, to read its
functions also a parser and its kinds of nodes.

Not chosen: Lizard, which knows more languages but has to be installed, and an own reader that counts braces, which gets strings,
templates and macros wrong.

## 51. Agents mark bug fixes with `fix:` (user, 2026-12-25)
Most of the user's commits don't say when they fix a bug, so "Past bug fixes" stayed nearly empty. Now the rules that Sidestack
gives to agents (decision 35) ask for the mark. Unlike the rest of those rules, this one is also for work without a ticket,
because many bugs are fixed right away. It counts whatever the subject says behind it. Commits from before stay as they are, and
nothing guesses about them.

Tried with two agents in throwaway repositories whose commits look different, with and without tickets: both marked only the bug,
not the features nor a typo.

## 52. Agents read Sidestack with its command (user asked for a way, agent proposed how, user agreed, 2026-12-25)
An agent asked to clean up by the insights had to write a program to see them. Now there is `sidestack insights`, and what
agents need next gets a command of its own in the same way. Any agent can run a command, without being set up for it.

- Text in few words, not JSON: for this project, `show` prints 0.8 KB and `show --json` 59 KB, which would all go through the
  agent. It starts with the worst five of each list and names the command for the rest. All of it takes 3 KB.
- The project is the one of the current folder, and functions are printed as `path:line`, which agents can open.
- Agents learn of it from the rules that Sidestack gives them (decision 35). `scripts/bundle.sh --install` links the command
  into Homebrew's folder, where the cask does it too. `~/.local/bin` can be a part of somebody's dotfiles.

This replaces the end of decision 50, that the command doesn't use the parsers: they make it 16 MB, of 5 before.

Not chosen: an MCP server, which has to be set up for each agent and describes its tools in every session, whether they are
needed or not. It can be added on the same core. Also not a report in the project: it would be out of date, and Sidestack writes
there only after a click.

## 53. A gate fails by the insights (user, 2026-12-26)
After the cleanup, no function had more than 60 lines or a complexity above 10. `sidestack gate` keeps it so: it measures as the
insights do and fails with the functions that are over. It is one of the checks before a commit, run from the source, so that it
measures as this version does.

- The limits are the user's, and the same as in the insights: where a function gets red for its length, and where it counts as
  complex. They are the same for each project until one needs others.
- Only functions: hotspots or files that change together come from work already done, and are no reason to refuse a commit.
- It fails, too, when it can't measure, such as in a folder that isn't among the user's.

Not chosen: a test, which the user didn't want, and which only this project would have. Clippy has limits for both, but counts in
other ways, and only Rust.

## 54. Code is measured by a library of our own, which knows more now (user, 2026-12-26)
The user had written a program that measures code, `code-metrics`, and asked whether to publish it as a library for Sidestack. It
isn't published. What Sidestack needs of it comes over step by step, into `crates/metrics`, which never knows about Sidestack: text
goes in, numbers and places come out. It opens no files and runs no programs, so it can become a repository of its own later, as
its README describes. Cargo keeps it so, because the core depends on it and not the other way around.

First came what helps to decide where to work:

- Cognitive complexity, next to cyclomatic complexity. That one tells how many tests a function needs, this one how hard it is to
  read. A flat `match` with ten arms has 10 and 1. The limits are SonarQube's: 15, and 25 for what is red.
- Hotspots are now a function's own changes since it was written, times its cognitive complexity. Before, one line changed
  anywhere in a file made each long function in it a hotspot. The worst one here was `App::new`, 60 plain lines, one for each field.
  A function counts with a cognitive complexity above 5 and at least 2 changes.
- Duplicated code and ignored errors. A comment that says why takes an ignored error off the list.
- Duplicated code also has functions that are only almost the same, by name and in yellow. At first there were exact copies only.
  In a project of the user's, two parsers for the same files had drifted apart, which was a bug, and they showed as two nameless
  pieces of 12 and 8 lines. They have 35 of 61 lines in common. Exact copies are found in any language, such as HTML and Svelte.
  The part is always there: that there are no duplicates is worth knowing, too.
- The gate stays as it is, with cyclomatic complexity.

Sidestack's own reader stayed and got the new numbers, instead of the other way around: it knows Swift and shell scripts. So both
count in the same way, and nothing was measured twice.

Not chosen: `code-metrics` as a dependency. It can do much more than needed, such as its own page and comparisons with other
projects, and would have to be on GitHub for the release to build. Its page shows how a program works from the request to the
database, which most of the user's projects don't have. Left out until something needs them: which code uses which, code in
circles, and what tests don't reach.

## 55. Each number shows whether it gets better or worse (user, 2026-12-26)
A share such as 31 % says little without what it was before. So the parts about the code have a small line, from the first version
of the last year to now, and a sentence such as "Worse: it was 26 % on 13 Nov 2026." Parts about the history have none: they are
about time already.

- At most 15 earlier versions, spread evenly over the commits that changed code. Only those that HEAD itself went through count:
  what was half done on a branch never was the state of the project.
- They are measured from git's own data, without checking anything out. Most files are the same in several versions and are read
  once. That takes 0.1 to 0.2 s more. The open tab keeps the result until there is a new commit, and nothing is stored on disk.
- The line starts at zero, because otherwise a small change would look large. Below 3 points, it is called neither better nor
  worse, as one long function more or less makes as much of a difference. The size is never called either.
- Versions with less than a fifth of today's code are left out, as shares of little code jump up and down. So are projects where
  it would mean reading more than 40 MB.
- It is compared with the first version, not with the last week: the line shows the way there. This can change if the user wants to
  see what the latest work did.

## 56. The insights know which module uses which (user chose what to show, agent how, 2026-12-26)
The user asked for five things: loops, forbidden uses, direct links, how far a change can reach, and what really changes together.
The first two are for the gate, the others to watch. Agent's choices:

- A module is what the language treats as one: in Rust a name right below its crate with all that is inside of it, in Go a folder, in
  Python, TypeScript, JavaScript, Svelte and Vue a file. By files, each parent and child in Rust would be a loop. The file a crate
  begins with is left out, because it only puts the others together. Swift doesn't say in a file what it uses from others.
- All numbers are within a package, such as a crate. How far a change can reach is the propagation cost as MacCormack defined it, with
  the module itself. Packages with fewer than 5 modules only count for loops.
- The gate compares loops with the last commit and fails when more modules are in one. Failing for any loop would have stopped all
  commits here: 16 of the 19 modules in `app` need each other, and 10 of 24 in `crates/core`. It looks at how many there are, not
  which, so that a file can get a new name.
- For each loop, there are a few links without which it would be gone. Finding the fewest takes too long for large loops. For the two
  here, it was computed once: 28 are needed, and 31 are shown.
- Rules are sentences in `AGENTS.md` or `CLAUDE.md`: "`core` must not use `ui`". Agents read them there anyway, so there is one
  place for both, and no settings file to keep up (decision 1). A rule about code that isn't there says so, or a typo would look like
  a rule that holds. The gate fails for each place that breaks one, whatever was committed.
- What is too deep is found without a rule: past an index file that passes on what its folder has for others (TypeScript,
  JavaScript), or a name with an underscore in front from another folder (Python). The compilers of Rust and Go refuse it.
- Modules that change together are a list of their own, by the number of commits. When each module is a file, it would be the same
  as the change coupling of files, and is left out.
- Svelte and Vue have only the imports in their scripts read. Without those, code that only such pages use looked unused.

Not chosen: a drawing of all modules. With 16 of them in a loop, it is a ball of lines. It can still come for one module and what
is around it. Also not `code-metrics` as a whole, which follows each call: imports are enough for modules.

## 57. Modules use each other in one direction only (user asked for it, agent chose how, 2026-12-26)
In `app`, 16 of 19 modules needed each other, and in `crates/core` 10 of 24, with three smaller loops. Now none do. A change to a
module can reach 32 % of `app` on average, of 85 before, and 30 % of `crates/core`, of 52.

- The state of the window is below all pages and calls none. What a page remembers, such as which parts are open, is a type in
  `state/`. For the menu bar, the icon's menu and the settings, the state only takes what is made elsewhere: `poll` in `main.rs`
  has the menus brought up to date, and `settings::show` hands over its window.
- `view.rs` has what pages are made of, and `window.rs` puts them together. Both in one file made a loop with every page.
- The terminal doesn't know the window: `terminal/` runs a session and draws its rows, `terminal_view.rs` puts them on a page.
- In the core, what several modules need went below them: `tools.rs` (the agents and their commands), `programs.rs` (finding and
  running commands), `markdown.rs`, and `scope.rs` (what the insights count, and their limits).

Not chosen: traits or functions that the state is given to call the pages with. The tool would show no loop then, but the state
would still depend on them. Also not one module with all pages, which only hides the loops inside of it.

## 58. A tab with pictures of the code (user asked for it with code-viz as a model, agent chose how, 2026-12-26)
The user asked for visualizations in a tab of their own. The model is the page Parts of `code-viz`, a prototype of the user's: boxes
in rows, each above those it uses. This changes decisions 49 and 56, which had no drawing. What spoke against one, loops, is
gone since decision 57, and the lists stay for comparing.

- At most 30 boxes, unless a single folder has more modules. Above that, packages come first, then folders, opened from the top down
  as long as there is room. A click goes one step deeper. When one package has more than two thirds of the code, its folders are
  shown at once.
- A line is left out when a longer way leads to the same box. Pointing at a box shows all of its links. Four or more boxes with the
  same links share a frame and its lines. Without that, a module that 22 others use was a staircase of lines.
- Two things can be colored, one at a time: hotspots, as the insights count them, and how far a change goes. For that, the user picks
  what isn't committed or one of the latest 20 commits. Also those with more than 30 files, which the insights leave out.
  (Changed by decision 61: how far a change goes is gone.)
- What a box is for is the first sentence of the comment at the top of its file. Nothing is made up: without one, its longest
  functions are named.
- The file a crate begins with is in the picture, as the way into it, unless its own modules use it. Then it would be in a loop with
  nearly all of them (decision 56).
- The map is read apart from the insights, because it doesn't need the earlier versions, which take the longest.
- The layout is our own, after Sugiyama. It takes 0.3 ms for the largest picture here, so it is made anew whenever the window is.

Not chosen:

- `code-viz` as a dependency. It isn't published, and would read all code a second time in its own way. It knows which function calls
  which, so its other pages, such as Flows and Trace, need it or something like it.
- Rune's `NodeGraph`, an editor whose boxes the user places, and its Mermaid diagrams, whose boxes can't be clicked.
- Zooming and moving a large sheet. Rows as wide as the window only need scrolling, and the text stays readable.

## 59. The gate wants at most 30 lines, and code that is easy to follow (user, 2026-12-26)
This replaces the limits of decision 53. A function fails above 30 lines, a complexity of 10 or a cognitive complexity of 15: where
it gets yellow in the insights. Before, 60 lines passed, and cognitive complexity didn't count. The user found 30 to 60 lines too
much, and wanted the lower limit unless there is evidence that functions of up to 30 lines are too small. There is none that holds:

- For it: in 785,000 Java methods, those of up to 24 lines, without comments and blank lines, were changed less often and had fewer
  bugs. Several small ones together also needed less work than a large one that could have been split like them (Chowdhury, Uddin
  and Holmes, 2022). It shows that they go together, not that one causes the other.
- Against it, the studies that `Code Complete` lists: in Fortran of the 1980s, small modules had more errors for each line, and those
  of up to 32 lines weren't cheaper (Basili and Perricone, 1984; Card, Church and Agresti, 1986). El Emam and others showed in 2002
  for classes that more errors per line in small ones come from the arithmetic: lines are on both sides of the comparison.
- Too small does exist, but far below 30: with something trivial in a method of its own, such as the area of a square, beginners
  looked at the code more than twice as long. For other tasks, such a method saved them time (an eye-tracking study with Java, 2026).
  So a split needs a name that saves reading what is inside.
- Cognitive complexity goes together with the time people need to understand code (Muñoz Barón, Wyrich and Wagner, 2020). The limit
  of 15 is SonarQube's, not theirs.

59 functions here were over and have been split. Most were pages of the window, long but simple.

## 60. Git runs the gate before each commit, by a hook in the user's git config (user, details by agent, 2026-12-26)
Nothing ran the gate unless somebody thought of it. Now a switch has git do it in all of the user's projects. It is on for new users,
who see it on the welcome page before it does anything, and off for those who had Sidestack before. The user turned it on.

- Since version 2.54, git takes hooks from its config, next to those of a project. So nothing is written to projects (decision 2).
  `~/.gitconfig` gets one `include.path`. The rest is in two files in the data folder: one names the user's folders, so that employer
  projects are left alone (decision 3), and one has the hook.
- How things stand is read from git's config and not kept in Sidestack's own, or the two could disagree.
- `sidestack gate --staged` compares with the last commit, and in a merge with both. A function fails when it is new over a limit, or
  further over one than before. One that was moved or renamed isn't new. The user's other projects have 363 old ones, up to 156 in
  one: with those, no commit would get through. For broken rules and loops it is the same. Plain `sidestack gate` stays strict.
- It reads what is staged from git and not from disk, as the two can differ. With `git commit FILE`, git names another list of files in
  `GIT_INDEX_FILE`.
- When in doubt, a commit goes through: without the command, after a crash, with a broken config. Only exit code 1 holds it back.
- The hook keeps its command as long as that is there. Otherwise, each trial version that is started would take over.

Not chosen:

- `core.hooksPath` in the user's config: it would turn off the hooks that projects have.
- A file in each project's `.git/hooks`: that writes to projects, misses new ones, and collides with hooks that are there.
- Only telling agents: they forget, and it leaves out everybody else. The rules for agents say not to skip the check.

## 61. Flows and Trace in the Map, on a library of our own (user, details by agent, 2026-12-26)
The user found the view Changes useless. It followed links between whole modules, so in the last 20 commits here, one reached 80 % of
the files in the middle. They chose Flows and Trace from `code-viz` in its place, and wanted what is needed for that in a package that can
become a library later, not `code-viz` as a dependency.

- `crates/flows` is that package. Like `crates/metrics`, it gets text and knows nothing about Sidestack. It doesn't use
  `crates/metrics` either, so that each can go its own way. The price is that code is read and parsed twice, at the same time.
- A step of a flow is a visit to one box of the picture. So one flow is short for the whole project and gets longer inside of a package.
- Only the boxes that a flow passes are drawn, by its own calls. First, they were colored in the whole map. But of 30 boxes it
  often passes 6, and those were a thousand points down the page.
- In Trace, a call opens the code behind it right below its line. `code-viz` had boxes side by side on a sheet to move and zoom. That
  needs more width than the window has, and here the text stays readable. On the way to something, only the lines that lead on are shown.
  (Changed by decision 62: this is the list now, next to a drawing.)
- What a list says behind a request or command is what it changes and runs. Nearly all of them read tables and use the network.
- A call that could lead to several places is left out, as in `code-viz`, and the page says so when it is more than 5 % of all. A wrong
  step is worse than a missing one.
- What is open stays when the code changes, found again by the name of each function.

Not chosen:

- Lists of tables and types, the page Things: only 2 of the 11 projects tried have tables.
- Keeping Changes, by functions instead of modules. That is about one commit, so it belongs on its page in History, and is a ticket.
- `serde` and `rayon`, which `code-viz` has: nothing here writes JSON, and threads of the standard library are enough.

## 62. Flows and Trace are drawn, and can be a list (user asked for it, agent chose how, 2026-12-27)
The user wanted a more visual form of both, next to what was there. The model is again `code-viz`, whose Trace they liked most. The
drawing comes first, and a switch leads to the list from decision 61.

- A flow has a lane for each part, in the order it gets there. Each step has a row of its own, so that lines only cross empty lanes. A
  line that would pass behind a step of its own lane goes around it, or it would seem to come from there.
- What a step does outside of the code has a lane, too. When the window has no room for that, it is at the end of the step's card. So
  the drawing of a request with six parts still shows which tables it changes.
- The names of the lanes stay in view, as a flow is often longer than the window.
- In Trace, a function that isn't open is a small box. With all calls of all functions open, the code one reads would be lost. A click
  opens it and moves the drawing so far that its own calls are in view.
- Those that call a function only have boxes with at least 960 points of room. With less, they are buttons above the drawing, because
  what it calls would be out of view.
- Both drawings are as high as they need and only move sideways on their own. The page does the rest, as everywhere else.

Not chosen:

- A sheet to move and zoom, as in `code-viz`: two ways to scroll on one page, and small text can't be read.
- Only names in Trace, as a graph: it shows less than the list, and the code is what tells why something is called.

## 63. Flows show files (user asked for it, agent chose how, 2026-12-27)
The user found the drawing of a flow confusing: columns for packages, boxes for functions, and nothing that tells which file one is in.

- Functions are in a box for their file now, and those after each other in the same one share it. The columns stay parts of the code.
- “By file” ends a step where the code goes to another file, not only to another part. This shows what was hidden as “+126 inside”:
  `sidestack list` has 49 steps instead of 10. It is a choice, because the short form is the better overview.
- By file, the column says how deep a call is, not which file it is in. So each line goes one column to the right, and none cross.
  Flows here and in four other projects are 3 to 8 calls deep in the middle, but go through up to 107 files.
- A file is named with as many of its folders as tell it apart from the others in the flow, such as `a/mod.rs`.
- A long flow shows 100 more steps with each click, not all: the app's own has 1,273 by file.

Not chosen:

- A column for each file, as in `code-viz`: tried first. With 28 of them, the steps went diagonally over the page, and most of what
  was in view was empty.
- By file from the start: 164 steps instead of 54 for the longest command here.

## 64. Files in a flow are closed at first (user, details by agent, 2026-12-27)
The user wants to see only the names of the files, and open one to see its functions. So the first look tells where the code goes, and
the first 40 steps of the longest command here fit in a high window.

- As long as a file is closed, the lines lead to it, and what its functions do outside of the code stands behind it, taken together.
  Without room for that lane, it is in the help of the file, and in the cards once it is open.
- Steps in the same file only share a box when what calls them is above it or in it. Otherwise, a line would lead up.
- A click on the name opens and closes the file. nvim is behind ⌘-click now, and the help says so.
- “Open all files” is there for those who want what decision 63 had. It isn't remembered for the next flow.
- What is open stays when the code changes. A box goes by the first function in it, as its number changes with the code.

## 65. A trace from end to end, drawn like the visitors of a website (user asked for it, agent chose how, 2026-12-27)
The user wants to see a trace from end to end: what a function begins with, such as a request or a command, and what it does in the
end, such as changing a table. For the diagram, they named the visitor flows in Matomo and Google Analytics, to zoom into. It is
what Trace starts with now.

- The function is in the middle. What it begins with is in the first column, and what happens outside of the code in the last one.
- Each file on the way has a box at first. Half of the functions here have at most 14 boxes, and at most 6 to 10 in four other
  projects. With a box for each function, it is 47 here and 11 to 18 there, so that is a choice.
- A box is as far from the middle as the longest way to it. With the shortest way, there were fewer columns, but a quarter of the
  calls here led back or sideways, and nearly a fifth of the boxes had nothing that led to them. Now only calls in a circle are
  missing.
- A band goes past the columns in between, and has room there. So none runs over a box.
- A band is as wide as the number of places it leads to: where it begins on the left, and what it does in the end on the right. This
  can be read from the code. How often something happens can't.
- All commands of a program go through `main`, but not all of them come to each function. So each call has the requests and commands
  that take it. Without that, a function that one command uses began with all 23.
- A command that sends a request to the project itself leads on into the code for that request.
- Zooming makes the picture larger, but not the text. Small boxes get room for their names, and the text stays sharp.
- Two fingers move the picture, and the page once its edge is reached. Without that, one couldn't scroll past it.
- The code stays: that of the function, or of the box that is chosen, is below the picture. “Around it” is as it was.
- At most 24 boxes are in a column. The others share one, those that do nothing outside of the code first.

Not chosen:

- The same picture for all requests and commands together, as the start of Flows. That was tried first, by mistake. The user wants
  Flows as it was. Trace starts with it since decision 66.
- Rune's `NodeGraph`: its lines all have the same width. `El::scale`: it also makes the text larger.

## 66. Trace starts with the whole project (user asked for it, agent chose how, 2026-12-28)
The user likes the picture of a function from end to end, and wants one of everything to start with. So all requests, commands and
programs are in the same kind of picture, before a function is chosen.

- In seven of eight projects, 85 to 100 % of the functions are in it. The other one is a web app, whose pages aren't known as a
  program. How many functions are missing stands above the picture, as “everything” would be wrong otherwise.
- The parts of the Map are the boxes at first: 9 to 49 boxes in the eight projects. With files, there are up to 150 in 34 columns
  here, so that is a choice, the same one as for a flow.
- A band is as wide as the number of requests, commands and programs that go that way. Around a function, it counts where things
  begin and end, because there is only one thing to pass.
- A click on a box marks only those that pass it, with their share of each band. Without that, one command would mark all that the
  others do, too, as they share `main` and the core.
- Each table and program has a box of its own, so that one can ask what changes a table. The 23 that the most lead to are shown, and
  the others share one.
- A request that the project sends to itself ends at “Calls its own API” here. Going on would put all requests behind the commands
  that send some, though most come from elsewhere. The trace of a function does go on.
- All of it is in view at first, as long as the names have room. Otherwise, it begins at the left in its usual size.
- Only the whole project has this picture. A package or folder still starts with the list of its functions.

## 67. A tab for security, and first of all for leaked secrets (user asked for a tab, agent proposed what, user agreed, 2026-12-28)
Each part was tried on real projects before it was proposed. Agents note all that a command prints, also a login token. So their
sessions are searched like files and commits.

- What is found is told by its form, such as `ghp_` and 36 characters. Passwords have none. Words around them, such as
  `PGPASSWORD=`, only count in the settings of agents: elsewhere, all 44 places in the projects tried were documentation or tests. In
  those settings they matter, because Claude Code keeps each command there that was allowed for good, with all that was typed in it.
  Of 1,122 such files with secrets on GitHub, two well-known programs both missed 215 (Apiiro, 2026).
- A secret is never shown, printed or stored: only its kind, where it is and since when. What the user has revoked is noted by the
  first 8 bytes of a SHA-256 sum, which don't lead back to it.
- “Revoked” is a click, against decision 1, because nothing on this computer tells whether a key still works. Asking the service it is
  for would send it there. It is asked once for each secret, wherever that is.
- A comment “not a secret” takes a made-up one off the list, also out of commits and sessions. Other words, such as “example”, don't,
  as they are beside real ones, too.
- A file such as `.env` is where secrets belong, so what is in it is no leak. It is listed when git doesn't ignore it.
- Everything is searched anew each time: at most 1.2 s for a project with 137 MB of transcripts.

Not chosen: gitleaks, betterleaks or TruffleHog, which have to be installed and don't know which transcripts belong to a project. No
grade for the whole project either, as it doesn't tell what to do.

## 68. The check of commits refuses keys and tokens (user agreed, 2026-12-28)
Once a token is pushed, only a new one helps. Before that, taking it out is enough. So the gate looks for them, in what is staged for
the next commit and otherwise in all files.

- Only what is told by its form counts, no passwords: with false alarms, one gets used to `--no-verify`.
- As with the code, only what is new holds a commit back. A token that was in a file already doesn't, also when it moves.
- Neither does one that the user has revoked or that a comment calls “not a secret”.
- The message of a commit isn't looked at, as git asks before there is one. The tab finds a token there afterwards.

## 69. Known holes are listed as updates, by public lists that are downloaded (user agreed, 2026-12-28)
The user asked about CVEs and SBOMs. Both are in the tab, but not as lists of their own.

- One line for each package, with the first version that has no known hole. One old version of Go had 30 holes, and one update closes
  them. The holes, most of which have a CVE, are behind a click.
- They come from OSV, which also has those without a CVE, such as most of Rust's. NVD, the usual list of CVEs, doesn't tell which
  version of which package is meant in a way that a lockfile can be compared with, and had left nearly half of 2026 undone by August.
- The order is: packages that are an attack themselves, holes that attackers are known to use (KEV), then how likely that is in the next
  30 days (EPSS). Not by severity: 140 of 196 holes in the projects tried have none, and one that is rated as moderate was in use. A hole
  that nobody has rated comes before those below 1 %.
- The lists are downloaded and compared here, instead of asking OSV about each package. That would be less to download, but tell others
  what each project is made of. Now it only tells the languages. That of npm has 226 MB, nearly all about malicious packages. After
  that, only what changed is asked for, once a day at most and only while the tab is used.
- Nothing is downloaded until the user says so in the tab. It is a setting then, `known_holes`.
- For Go itself, the version on this computer counts, as `go.mod` only says which one is needed at least.
- In a project without a commit by the user, only what can't wait is shown at first. The rest is up to others.
- `sidestack security uses PACKAGE` and a field in the tab tell which projects have a package. That is what an SBOM is good for, and the
  lockfiles have it. Writing one to a file isn't offered: it is out of date with the next update, and `npm sbom`, `uv export` and
  `cargo cyclonedx` do it.

Whether the project calls the code with the hole isn't known, and the page doesn't say that it does. `govulncheck` can tell for Go.

Not chosen: `osv-scanner`, which would have to be installed, and a grade such as “B”, which doesn't tell what to do.

## 70. Requests are grouped by what runs before them, without a verdict (user agreed, 2026-12-28)
Among many requests, the one that skips the check for the login is hard to see. In groups by what runs before them, it is.

- The page doesn't say “login checked” or “open to all”. In a trial on three projects, a function called `gate` checked the role of a
  database, and nothing was named after a login where there was a check. So it has the names, and what each function says about itself.
- What runs before all requests is told once, so that the groups only have what differs. The one with the least comes first, and in a
  group those that change a table.
- What counts: functions around the handler in Go, handlers before the last one in Express, decorators below the route in Python, and
  what FastAPI is told with `Depends`. A decorator above the route has no effect in Flask, so it isn't named.
- Middleware for many requests at once, such as `app.use(auth)`, is only named: for which requests it runs depends on paths and order.
- A request without anything before it isn't marked as a problem: a login page has to be like that, and a function can check on its own.

Not chosen: asking an LLM whether a check is one. What Sidestack says about a project comes from code.

## 71. A sign for what can't wait, and a short list of what runs without asking (user agreed, 2026-12-28)
- A red sign beside the icons for the project counts secrets that leaked, packages that are an attack and holes that attackers are known
  to use. Nothing else: with every hole, it would be there all the time, and one stops looking.
- For it, a project is searched when it is selected, at most once an hour. That took up to 1.2 s in the background in the projects tried.
  What was found is only kept while the app runs. The lists of known holes are also renewed then, no longer only while the tab is used.
- The menu of the icon in the system's top bar doesn't have it, as that would mean to search all projects.
- A workflow is listed when neither it nor each of its jobs has `permissions`, because the settings of a repository aren't in its files.
- For agents, only rules with an open end count, such as `Bash(python3:*)`. `Bash(python3 check.py:*)` is fine. The settings that the user
  has for all projects aren't read: they are outside of the folders that Sidestack may open.

Not looked at: actions that aren't pinned to a commit, and MCP servers. Both would be on the list in nearly every project that has them.

## 72. An overview of all packages, and an SBOM (user asked, 2026-12-28)
Decision 69 left out the SBOM, because a search in all projects seemed to do. The user had asked for it three times and wants to see what
a project is built from, not only what has a hole.

- The Security tab lists the packages that the project itself asks for, with how many each one brings along. A click shows those, and a
  button all of them, with what they come with. In a flat list, 250 names say little.
- Packages from a repository are on the list, too. The lists of known holes have nothing about them, so the part about updates still
  leaves them out.
- “Save as SBOM…” and `sidestack security sbom` write CycloneDX 1.6. `npm sbom` and `uv export` write that format, too, and it is made
  for security, where SPDX comes from licenses. One format is enough until somebody needs the other.
- All of it is read from the lockfiles, without running `cargo`, `npm` or `uv`: those can download things, and not everybody has them.
- Licenses are only known for npm and Python, where they are in the lockfile or the project's folder. Those of Rust and Go are in
  folders of the user, such as `~/.cargo`, and Sidestack only opens the folders that the user has chosen.
- `go.mod` doesn't tell which module needs which, so neither do the list and the SBOM.

## 73. Licenses of Rust and Go packages, once the user allows it (user asked, 2026-12-29)
Decision 72 left them out, because they are outside of the folders that the user has chosen. The user wants to be asked instead.

- The question is in the list of all packages, and only while a Rust or Go package there has no license. The answer is a setting,
  `package_folders`, off at first. The question names both folders in each project, because the answer counts for all of them.
- Only `~/.cargo/registry/src`, `~/.cargo/git/checkouts` and `~/go/pkg/mod` are looked at, and in there the `Cargo.toml` and the text of the
  license. Links and names in a lockfile that lead elsewhere aren't followed. `~/.cargo` also has the user's login for crates.io.
- Folders that were moved with `CARGO_HOME` or `GOPATH` aren't found. An app that is opened from the Dock doesn't see these variables, and
  the user has only allowed the two.
- Go modules only have the text of their license. It is told by phrases that only one license has. When a text has several, all are named
  with “and”, because it isn't known whether one can choose. A text without such a phrase stays unknown.
- Licenses that one can choose from are always in the same order, or `MIT OR Apache-2.0` and `Apache-2.0 OR MIT` would count as two.

Not chosen: `cargo metadata` and `go list`, which can download things, and asking crates.io, which would tell it the packages.

## 74. Pull requests, through a GitHub app of the user's own (user, details by agent, 2026-12-29)
The user wants to see pull requests, comment on them for coworkers or agents, and have agents comment, too, all of it also on GitHub.
Agents should have an identity of their own there. This is the first time that Sidestack talks to GitHub: decision 2 still holds for
projects, which it doesn't fetch into, and the changes come from GitHub.

- Each user creates an app on GitHub. In its own name, it can write for agents, as `NAME[bot]`, and in the user's name for them. There
  can't be one for all, because its private key would have to be in Sidestack, where anybody could take it out.
- The app is private. So it can't be installed by others, but only works in repositories of the user's own account. The user said that
  this is enough. For organizations, it would have to be public, or belong to the organization.
- It may read code and write on pull requests. Pushing and merging need the right to write code, which it doesn't have. GitHub has no
  smaller right for comments, so it could also approve: Sidestack must never send that.
- GitHub fills in the app's settings from a form and leads back to a page on this computer. A random word tells its answers from those
  of others, and only requests to this very address are answered. The port stays the same, as the app on GitHub knows it.
- The login is in a file that only the user can read, like the keys in `~/.ssh`. The keychain would ask again after each update of a
  local build, once for the app and once for the command, as macOS doesn't know them again (decision 37 had that with Ghostty).
- Being connected is the setting. There is no switch in the config file that could say something else.
- GitHub is asked when the tab is opened, when the user comes back to the window and with ⌘R. When only something on this computer has
  changed, not again within five minutes. Nothing is stored.
- Threads are below their lines, by Rune's diff view. Those whose line is gone or not among the changes are in the conversation.

Not chosen:

- GitHub's `gh` command, which the agent had proposed first. It would keep the login and need no app, but agents would write in the
  user's name, and each agent on the computer could do all that the user can.
- A second account for agents. GitHub allows one, but it needs an e-mail address and an invitation to each repository.
- Reading the changes with `git fetch`. It would write to the project, and GitHub's line numbers are those of its own changes. The price
  is that only three lines around each change are there.

## 75. Agents push their own branch, in the name of the app (user, details by agent, 2026-12-29)
The user wants agents to open pull requests, and gave the app the right to write code for it. This changes decision 74, where the app
couldn't push, and is an exception to decision 2: Sidestack pushes, but only what an agent has committed, and only when it is told to.

GitHub has no right for pushing only. The one it takes also allows merging, tags and releases, and in this project a tag publishes a
release. The user knows that. So the limits are in two places:

- `sidestack pr` only pushes the branch that is checked out, never the main one or a tag, and never by force. Git's settings of the
  user don't count for it, as they could send it there in the user's name.
- Rulesets on GitHub keep the app from the main branch, whatever an agent does with its token. The user sets them up. They can't stop an
  agent that takes the user's own login from the file, which the README says.

Agent's choices:

- New apps still begin without the right. Who only wants to look at pull requests shouldn't have to give it. The README has the steps,
  and the command names what is missing, with the address.
- It refuses when the branch has commits of the main branch that GitHub doesn't have. The first real case had 33 of those: they would
  have become public with a pull request about one. There is no option for it, because an agent would use it.
- It looks for keys and tokens in each commit, not only in the files, as what is pushed once is public for good.
- A branch that is on GitHub without a pull request is left alone. It could be the pages of a website or somebody's work.
- The token is for one repository and ends after an hour. Git gets it through its environment, not as an argument that every program can
  read. It isn't stored.
- Agents only open a pull request when the user asks for it. Tickets are still merged here (decision 35).
- `aws-lc-rs` signs for the app. It was there already, for HTTPS.

Not chosen:

- The user's SSH key or login: the pull request would be the user's, who couldn't approve it then.
- Asking the user in the app before each push. They have asked the agent for it, and can look at the pull request before they merge it.

## 76. The right to push is chosen before the app is created (agent, 2026-12-29)
Changes decision 75, where new apps began without the right and the user had to add it on GitHub. The user wanted it from the start, and
it is hard to find there: GitHub has two pages for it that look alike, and only one of them can change it.

- “Let agents push” is a switch above the button that connects GitHub. It is off at first and says what the right includes.
- An app that is there already can't be changed from here, as GitHub has no way for that. Disconnecting and connecting again creates a
  new one, or the user changes it on GitHub.
- The command asks GitHub whether the app lacks the right or the user has yet to accept it, and only names the step that is missing.

## 77. A comment is sent at once and by itself, and a draft stays in memory (agent, 2026-12-29)
The user wants to comment on pull requests in Sidestack, in their own name.

- Each comment goes to GitHub with a click on “Send”, not as part of a review that is finished later. Coworkers and agents see it right
  away, and there is no second place with comments that others don't see. Several comments send several e-mails, which is the price.
- A draft belongs to its pull request, not to the page. It survives a change of page or project, and new changes: when its lines are
  gone, it moves to the conversation. It isn't stored on disk, so quitting loses it, and the README says so.
- When GitHub refuses a comment, the text stays with the reason. Nothing is sent again by itself, as it could be there twice.
- Whether the user can comment is asked with the app's key, before they type: their login can read all that is public, also where the app
  isn't installed.

Not chosen: approving, asking for changes and merging. The page on GitHub is one click away, and shows checks and conflicts that
Sidestack doesn't know.

## 78. Agents work at once, each in a worktree in the project, and end with a pull request (user, details by agent, 2026-12-29)
The user wants agents to work on different branches at the same time, and to open pull requests at the end. This changes decision 35:
no worktrees, one ticket at a time, and a merge at the end.

- The worktrees are in `.worktrees` in the project's folder. There, sessions, running agents and the check before commits count as the
  project's without more code, and nothing outside of the configured folders is touched. A `.gitignore` in there with `*` hides them from
  git, without a change to the project's own files.
- Each ticket that is started gets one, not only the second at a time. So there is one way that work goes, and the project's folder stays
  the user's.
- Which ticket a worktree is for is kept in git's description of its branch. That is a field of git's own, survives renaming, and needs
  no notes of ours. A ticket whose agent was stopped goes on in the same one.
- Agents read and change `TODO.md` only in the project's folder, and don't commit it. On branches, ticks of neighboring tickets would be
  conflicts, a question would only be seen after a merge, and tickets that the user has just added wouldn't be there.
- Whether it ends with a pull request is what the user has allowed on GitHub: the app may push to this repository, or not. There is
  no second switch. Without that, the agent merges on this computer as before.
- Sidestack doesn't fetch. The agent does, with the user's login for git, and merges the main branch before it begins and before it ends.
- A worktree is deleted by the user, not by the agent: they may want changes after looking at the pull request. It is refused while
  something isn't committed, and the branch only goes when the main one has all of it.

Not chosen:

- Worktrees in Sidestack's data folder or beside the project. They would need code for sessions, agents and the check, and the ones beside
  it would show up as projects.
- One tmux session for each agent. The user finds all of a project in one, as before, now with names on the tabs.
- Copying dependencies and builds. What a project needs differs, and agents can tell. They are told how to do it without using space.

## 79. The user merges with a click, and agents merge what the user has approved (user, details by agent, 2026-12-30)
The user wants both: a button that merges in the PRs tab, and agents that can merge. This changes decision 77, which left approving and
merging to GitHub, and decision 74, by which Sidestack never sends an approval. Now it does, but only for a click of the user.

- An agent merges only when the user has approved the last commit. That approval is on GitHub, where others see it, and says more than an
  agent's word that it was told to. Without one, the command says that it is missing, and never gives it.
- The command checks that itself, also where GitHub demands no approval. GitHub's rule alone takes anybody's who can write there, and
  keeps an old one after new commits, unless “Dismiss stale pull request approvals” is on.
- Whose approval it has to be is the user who is signed in. An agent acts as the app and never as the user, whose token is only used to
  know their name.
- GitHub gets the commit that the user saw, for the approval and for the merge. If there is another one by then, it refuses.
- “Merge…” asks once more, as nobody can take it back. “Approve” doesn't. The question says whether it also approves, how many threads
  are open, and whether checks have failed. Those don't stop it: GitHub does where the rules say so.
- It makes a merge commit if the repository allows that, and otherwise what it allows. One commit out of many would lose those that begin
  with `fix:`, which Insights counts.
- Nothing changes on this computer. Sidestack doesn't fetch (decision 2), and says that `git pull` gets it.

Not chosen:

- An agent that merges as soon as the user says so in the chat. GitHub can't check that, and text from elsewhere could tell it the same.
- Merging by itself once it is approved, which GitHub offers. The user would have to turn it on for each repository, and couldn't say yes to
  the code without starting the merge.
- Deleting the branch after the merge. GitHub has a setting for its own, and the one here goes with its folder in the Plan tab.

## 80. The app is only installed from the main branch (user, details by agent, 2026-12-30)
Agents installed the app after each change. Since several work at once (decision 78), the last one to finish would have replaced the app
with one that lacks what the others had brought. The user wants it to come from the main branch only.

- `scripts/bundle.sh --install` checks that, as a sentence in `AGENTS.md` alone would be overlooked sooner or later. It has no option to
  skip it, because an agent would use that.
- It compares the files with those of `main` on GitHub, not the name of the branch. So it also works in the folder of an agent whose
  branch was merged, and the user's folder doesn't have to be on `main`. It stops before it builds anything.
- It fetches over HTTPS from the address in `Cargo.toml`, which needs no login. Agents often can't use the user's SSH key.
- `TODO.md` may differ, as the user and agents change it all the time without a commit.
- Somebody who changes Sidestack for themselves can still build it, and copy the app from `target`.

Not chosen: building it on GitHub after each merge. That takes a certificate of Apple's (decision 39), or macOS refuses the download.

## 81. A fresh agent reviews a pull request, and says what each line says (user, details by agent, 2026-12-30)
The user wants a button that has a new agent review a pull request, and its findings in there at the right place.

- The agent writes JSON, and `sidestack pr review` sends it as one review in the name of the app. Line by line, others would get an e-mail
  for each finding, and one that GitHub refuses would leave half a review.
- For each finding, it gives the numbers of the lines and what the first one says. The command compares both with the changes, and names
  all that is wrong at once. Agents miscount, and a finding at the wrong place is worse than none. When one is wrong, nothing is sent.
- It works in a worktree without a branch, at the last commit of the pull request. So it can read around the changes and run the tests,
  while others work on the branch. The commit is kept under `refs/sidestack`, where nothing takes it for work of the user.
- That folder is nobody's place to work. The next review puts back what a build or test has changed in it, and deleting it asks for nothing
  to be committed, unlike with the folders of branches.
- Sidestack fetches that commit, as an exception to decisions 2 and 78, with a click of the user and the app's token. Agents often can't
  use the user's SSH key, and the pull request may be on no branch here.
- The page stays, unlike when a ticket is started. The findings come to where the user is, and the page says when the agent needs them.
- The token for it can't push. The review neither approves nor asks for changes, as only the user decides that.
- Not for pull requests from forks. The agent would work among files by strangers, some of which agents take for instructions, such as
  `AGENTS.md`. `sidestack pr show` leaves out what strangers have written, for the same reason.
- The instructions ask for few findings that were checked, as a list of maybes costs the user more time than it saves.

Not chosen:

- Reviewing each pull request by itself. It uses up the user's limit, and they may not want it for a small one.
- Only telling agents that the lines must be right. A check can't be overlooked.
- Findings elsewhere than among the changes, which GitHub doesn't take at a line. They go to the changed line that they come from.

## 82. A project opens on its insights, and AGENTS.md has no tab (user, 2026-12-29)
Changes decisions 36 and 41. The user chose the order: Insights, Plan, History, Map, Security, README.

Agent's choices:

- PRs, which the user didn't name, comes after these, and Terminal is the last. It comes and goes, and there it moves no other.
- CLAUDE.md has no tab either, as it is the same kind of file. Links to both open in nvim, like those to other files. Both are still
  read for rules about modules.
- An empty project has no insights, so it opens on its plan, where its first ticket is added. It stays there when it gets its first code:
  the page shouldn't change while the user reads or types. The next time, it opens on its insights.
- The insights are read each time a project is selected, which takes 0.05 to 0.5 s. They aren't kept for the next time, as the code may
  have changed.

## 83. Agents resolve threads, and approve in the name that the user chooses (user, details by agent, 2026-12-30)
The user wants agents to resolve threads and approve pull requests. For approvals, they were shown three ways, and wanted all of them, as
a setting. This changes decisions 74, 79 and 81, by which no agent approves.

- Pull requests by agents belong to the app, and GitHub lets nobody approve their own. So the app can approve those of the user and of
  others, and only the user's login those of agents. That is why there are two names to choose from.
- It is off at first. In the user's name, an agent can write, approve and merge without anybody looking, which decision 79 was there to
  prevent. The user knows that, and the settings and the README say so.
- An approval by the app never lets an agent merge. One in the user's name does, but only as long as the setting is there: its text begins
  with “Approved by an agent”, by which `sidestack pr merge` and the PRs tab tell it from a click.
- It is for the commit that is checked out where the agent is, which has to be the last one, without changes to its files. So the code that
  it has tried is what it approves, and what is pushed in between isn't.
- It takes back nothing that the user has said: not a wish for changes, and it doesn't replace an approval by click. When a review of the
  user on the last commit was dismissed, only they can approve that commit, whether it was a yes or a no: the review doesn't tell that
  anymore, and asking costs them one click. New commits allow a new approval, as GitHub itself may dismiss old ones then. Not for forks
  either, for the reasons in decision 81.
- In the user's name, their own pull requests are approved by the app, as GitHub refuses the other. Agents still can't merge those.
- Resolving has no setting, as the user can open a thread again with a click. It always comes with an answer, or nobody would know why it
  is closed. It is refused while that branch has changes or commits here that aren't on GitHub, as the answer may be about those. `TODO.md`
  may differ, as in decision 80, and so may new files, which can be anything.
- GitHub only lets an app resolve threads if it may also write code, though that changes none. So it takes the right to push.

Not chosen:

- A setting for each project. GitHub's rulesets are for each repository already, and one place is easier to check.
- A second app that only approves. It could approve what the first one has opened, but the user would have to create and install it, and
  would know as little about the code.

## 84. What a merged pull request leaves here is deleted without a click (user, details by agent, 2026-12-31)
Six folders and six branches had piled up after six pull requests. The user wants them gone after a merge. This changes decision 78, by
which only the user deletes a folder, and decision 79, which left it to them after a merge.

- The app does it, not the agent that merges: most merges are clicks of the user, here or on GitHub, and an agent can't delete the folder
  that it runs in.
- GitHub says what is merged. The main branch here doesn't have it before a `git pull`, and never has these commits when GitHub made one
  out of them. So a branch goes when its last commit here was in a merged pull request of the same name. That is looked at again right
  before, as somebody may commit while GitHub is asked.
- A folder stays while an agent is open in it, also an idle one: the user may still want to ask it something. It goes once that one is
  closed. It also stays when something isn't committed or git doesn't delete it, such as a locked one. The bin says why.
- An agent that was started in the project's own folder, and made one with `sidestack branch`, doesn't keep that: nothing tells which one
  it works in, as only its shell goes there. The user leaves such agents open for days, so all folders would pile up again. They are told
  that it goes.
- Folders for reviews go, too. A branch only goes when its pull request came from the app, with a folder or without, as the user may go on
  with one of their own, such as `develop`. Its folder stays with it, as one that was made to go on after the merge looks just like a
  leftover. The bin is there for those.
- It looks when the app starts, when the user comes back to the window, with ⌘R, after a merge in the PRs tab, and when an agent begins,
  stops or ends, but not at each of its steps: GitHub only answers so many questions an hour. It is asked only about projects that have
  such folders or branches. When it doesn't answer, nothing is said: the next time does it, and the PRs tab shows the reason.
- What git ignores is deleted with the folder, such as builds, as the bin does.

Not chosen:

- Telling agents to do it in their instructions. They don't notice when the user merges, and may be gone by then.
- Deleting the branch on GitHub. It has a setting for that, which also counts for merges elsewhere. The README names it.
- A setting. What is deleted is on GitHub, and `git fetch` gets it back.

## 85. What a pull request does to the insights (user, details by agent, 2026-12-31)
The user wants to see in the PRs tab how the new code would change the parts of the Insights tab.

- It is a third part of the pull request, beside the changes and the conversation. All that can be told from code is compared, in the order of
  the Insights tab. A part that stays as it is has no list, only its name at the end. What comes from commits alone is left out, as the
  code says nothing about it: churn, bug fixes, coupling, modules that change together and focus.
- It compares with the commit that the changes begin at, like the changes themselves. So what others have brought to the main branch since
  isn't blamed on the pull request. The price is that a loop which only comes from both together isn't seen before the merge.
- Whether functions get worse goes by the limits of the gate (decision 53), and loops and rules by the gate itself. The share of all code
  would hardly move with one pull request, and gets “better” with each small function. It only decides when some get better and others
  worse. The rules are those that the pull request brings, for both sides.
- A function is the same when it has its name in the same file, then its name in another one, then the same three numbers. Otherwise, each
  one that was moved would be new and gone.
- For hotspots, a pull request is one change, as it is after a merge.
- A click leads to the changes, not to nvim: that would open the file as it is in the project's folder, which is another version.
- The commits are read from git without checking them out. When they aren't here, Sidestack fetches them with the app's token once the user
  opens this part, as an exception to decision 2 like the one for reviews (decision 81), and also when the pull request gets others while the
  part is open. No branch or other name leads to them, so git deletes them by itself. It is fine for forks, too: the code is only
  counted, and no agent reads it.

Not chosen:

- Reading the files from GitHub one by one. Loops, copies and rules need all of the code, not only what has changed.
- Putting the patch from GitHub on top of the main branch here, which would need no fetch. That often lags behind, and GitHub sends no patch
  that is too large.
- The numbers of the whole tab, once for before and once for after. One would have to look for the difference.
- A verdict in one number, or keeping a pull request from being merged. The gate does that for each commit already.
