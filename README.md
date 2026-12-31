# Sidestack

Shows where your side projects stand, so you can pick one up again within a minute. For each project:
current state, what happened last and what's next, each with its sources.

It uses git, READMEs and plans, and sessions from Claude Code, omp, pi, opencode and Hermes. It only reads them, except for
`TODO.md`, where you can keep tickets, a README that it writes when you ask for a missing one, and [folders for
agents](#several-agents-at-once) that you start. Once you connect GitHub, it also shows [pull requests](#pull-requests).

## Install

On a Mac with Apple silicon and macOS 13 or later, with [Homebrew](https://brew.sh):

    brew tap stefantrost/sidestack https://github.com/stefantrost/sidestack
    brew install --cask stefantrost/sidestack/sidestack

That also installs the `sidestack` command and tmux, which the app needs. `brew upgrade` updates it.

Or download the `.dmg` from the [releases](https://github.com/stefantrost/sidestack/releases) and drag Sidestack to
Applications. Then install tmux yourself. The command is in the app: `Sidestack.app/Contents/MacOS/sidestack`.

At the first start, Sidestack asks which folders your projects are in and who should write missing READMEs. Files open in
[nvim](https://neovim.io), if you have it.

To build it yourself, you need Xcode and Rust. `scripts/bundle.sh --install` builds the app, copies it to Applications and
opens it. It also links the command into Homebrew's folder. The first time, it downloads Zig into `.zig`, to build the terminal. It only
installs what the main branch has on GitHub. If you have changed something, run it without `--install`: the app is in `target` then.

## Use

The app keeps an icon in the top bar when its window is closed. Quit it from there or with ⌘Q.

The command shows the most important in a terminal:

    sidestack list          # all projects, most recently active first
    sidestack show my-app   # one project: its state, latest commits and sessions, and plans
    sidestack insights      # where the code of the project in this folder needs work
    sidestack security      # which keys of that project leaked, and which updates close known holes

In the window, ⌘R reads your projects again. It also does that when you switch back to it, and within seconds of a new commit
or changed files in the project on screen.

The top bar has the project's name, its tabs, and icons for where it stands: its folder, the branch, and what there is to tell,
such as changed files or commits that aren't pushed. Point at one to read more. A click on the folder copies its path. The round
icon goes to the project's agent, continues its last session or starts one.

The **Project** menu in the menu bar does the same with ⌘↩. It also starts a new session with any agent you have, opens nvim (⌘E)
or a shell (⌘T) in the project, and its repository's page (⇧⌘R).

Each project opens on its insights, which show where work on the code is hard (see [below](#insights)). An empty one opens on its
plan.

If a project has no README, **Write a README** in the README tab has an LLM write one from the project's files and commits. It is a
new file that isn't committed, so you can change it first.

A click on a link in a README or plan opens it: a page in the browser, the README in its tab, and other files of the project in nvim.

The History tab shows for each day which agent sessions you worked in and the commits they made. Other commits are under "No
session found": yours, a script's, or those an agent made in a way Sidestack can't see.

A click on a session shows how it stands and what is left for you: a question you haven't answered, what the agent assumed,
branches that aren't merged, and files that aren't committed. Below are what you asked for, the tickets and commits that came
out, and the whole conversation. Files that the agent changed with a command, such as `sed`, are not among those that aren't
committed, because its notes don't tell.

A click on a commit shows what it changed. Unchanged lines are folded and open with a click. `]` and `[` go to the next and
the previous file, `j` and `k` to the next and the previous change. While the terminal is next to it, that gets all keys.
**Open in nvim** opens a file as it is now, not as it was in the commit.

When a commit or pull request changes several files, they are listed beside the changes, and a click leads to one. In a pull request, a
number in color says how many open threads a file has. The list goes away while the terminal is shown below or beside the page, and in a
narrow window, as the code needs the room then.

## Insights

The Insights tab (⌘I) shows where work on the code is hard. Each list starts with the worst, and a click opens the file in nvim:

- **Size**, **Function length** and **Complexity**: lines of code, and how much of it is in long or complex functions
- **Cognitive complexity**: how hard functions are to follow, where branches inside of others count more
- **Duplicated code**: the same lines in several places, and functions that are almost the same. A click opens two side by side
- **Ignored errors**: places where something can go wrong and the code goes on without telling anyone
- **Dependency loops**: modules that need each other, and the links that would have to go
- **Rule violations**: uses that your `AGENTS.md` forbids, or that reach past a boundary
- **Links in and out**: how many modules each one uses, and how many use it
- **Propagation cost**: how much of its package a change to a module can reach
- **Modules that change together**: in how many commits, and whether the code says that they belong together
- **Hotspots**: functions that are hard to follow and were changed again and again
- **Relative churn**: files whose lines are replaced again and again, for their size
- **Past bug fixes**: files that were part of more than one fix, with a dot for each
- **Change coupling**: files that change together, above all those in different folders
- **Focus**: whether work went into a few files or many, by day, week or month

A small line in the parts above the hotspots shows the way from earlier versions to now: green when it got better, yellow when it
got worse. Versions with less than a fifth of today's code are left out.

Which module uses which is known in Rust, Go, Python, TypeScript, JavaScript, Svelte and Vue. A module is a name right below its
crate in Rust, a folder in Go, and otherwise a file.

What comes from commits is about the year before the latest one, and needs five commits that change code. Functions are read in
Rust, Go, Python, Swift, TypeScript, JavaScript and shell scripts. Of other languages, lines are counted and duplicates found.
Tests are counted and then left out. Nothing leaves your computer for this. How each number is counted, and where the limits
come from, is in [`crates/metrics`](crates/metrics/README.md).

`sidestack insights` prints the same in a terminal, above all for coding agents: the worst of each list, in few words. Agents
that Sidestack starts are told about it. Tell others in their global instructions.

    sidestack insights                # the worst of each list
    sidestack insights hotspots       # one list: size, length, complexity, cognitive, duplicates, errors, loops, rules,
                                      # links, reach, pairs, hotspots, churn, fixes, coupling or focus
    sidestack insights src/main.rs    # one file: its long functions, changes, fixes, and files that change with it

`sidestack gate` keeps functions small, modules apart and secrets out. Run it with your other checks before a commit, and list it
in the project's instructions for agents. It fails, and names the places, when

- a function has more than 30 lines, a complexity above 10 or a cognitive complexity above 15
- more modules are in dependency loops, or more places reach past a boundary, than at the last commit
- a key or token is in a file that is committed or could be. See [Security](#security)
- a rule is broken. That is a sentence in `AGENTS.md` or `CLAUDE.md` such as this one, with files, folders or packages:

      `crates/core` must not use `rune` or `crates/cli`.

### Before each commit

Git can run the gate before each commit in your projects, whoever makes it: you, an agent or an editor. The switch **Check the code
before each commit** is in the settings, and on the welcome page, where it is on unless you turn it off. This needs git 2.54 or
newer. Older ones ignore it, and the settings say so.

A commit is then refused when it would make the code worse or bring a new key or token. Code that was there before doesn't hold it
up, unless a function that is already over a limit grows. The same goes for a token that was there, or that you have revoked. What
counts is what you commit, not what else is on disk. If Sidestack is gone or can't measure the code, commits go through.

- Nothing is written to your projects. Your own git config gets one line, which leads to two files in Sidestack's data folder. It
  goes away when you turn the switch off. A project's own hooks still run.
- Only repositories in your folders are checked, with the worktrees in there. A worktree somewhere else isn't.
- To leave out one project: `git config hook.sidestack.enabled false` in its folder. For a single commit: `git commit --no-verify`.
- `sidestack gate --staged` tells the same without a commit. Tests aren't measured, nor are functions in languages that Sidestack can't
  read.

## Map

The Map tab (⇧⌘M) shows how the code is divided. Each box is a package, a folder or a module, and stands above those it uses. What
it is for comes from the comment at the top of its file. A click on a box shows what is inside, and in the end one module with all
that is around it, its hotspots and its functions, which open in nvim.

- **Lines** lead from a box to those it uses. One is left out when a longer way over other boxes leads there, too. Point at a box to
  see all of its links
- **A red frame** is around modules that need each other, a gray one around boxes with the same links
- **Hotspots** colors the boxes where work on code that is hard to follow piles up
- **Flows** lists the requests, commands and programs in the code. Choose one to see it step by step, from top to bottom, with the
  tables, files and programs it uses. “By part” has a column for each part of the code it passes, with boxes for the files in there.
  “By file” has more steps: each box is a file, and what it calls in other files is to the right. A click on a file opens it to show
  the functions in there that run, and ⌘-click opens it in nvim. Point at a step or a file to see how the code gets there. Any
  function can be followed, too: type its name. You can also look for what happens, such as “runs git”
- **Trace** starts with the whole project in one picture, like the visitors of a website: all requests, commands and programs on the
  left, the parts of the code or the files that they go through, and what they do on the right, such as the tables they change. A
  wider band has more of them. A click on a box marks those that go through it, for example all that change a table, and lists them
  below. Zoom with a pinch or ⌘ and the wheel, and move with two fingers or by dragging
- **The trace of a function** opens with a click on one in that list, or type its name. It is in the middle then, between the requests
  and commands that it begins with and what it does in the end. A click on a box marks what is on the way through it, and shows its
  code below. “Around it” has lines that lead from the calls in the code to what is behind them. “Down to” finds the way to another
  function or any text, such as `INSERT INTO`, and “Up to” finds what leads to it

A flow and what is around a function can also be a list, which is easier to read when there is a lot, or in a small window.

Flows and Trace know Rust, Go, Python, TypeScript and JavaScript. They tell what can happen, read from the code, not what did. A call
that could lead to several places is left out. Requests are found for Go's own router, Express, axum and Flask, and commands where a
word is compared in a `switch` or `match`, for clap and cobra, and in tables in Python. More is in
[`crates/flows`](crates/flows/README.md).

## Tickets

The Plan tab lists the tickets in a project's `TODO.md`. Adding the first one creates the file:

    ## Next

    - [ ] Done first
          Indented lines belong to the ticket.
    - [ ] Done after that

    ## New

    - [ ] Found by an agent

Drag tickets to change their order, or from New to Next. The place in the file is the order. The bin deletes a ticket, and
Undo puts it back until you leave the tab. "Start next ticket" has an agent do the first one, on a [branch of its
own](#several-agents-at-once).

Agents started or continued from Sidestack don't wait when a question comes up. If the answer is easy to change later, they assume one and note it below the ticket. If it is only
about a part, that part becomes a ticket under New. Otherwise they park the ticket:

    - [ ] Export plans as PDF
          Question: one file per project, or one for all?
          Started on branch `pdf-export`.

"Start next ticket" skips it until you add a line `Answer: ...` below the question. Then it goes on where the work stopped. What exactly agents are told is in
`crates/core/src/ticket-rules.md`. opencode and Hermes get it only with "Start next ticket", and Claude Code not in sessions
that were started elsewhere. For those, and for agents you start yourself, add rules to their global instructions.

They are also told two things that don't need a ticket: to begin the subject of each commit that fixes a bug with `fix:`, and to
ask `sidestack insights` when you want something cleaned up. "Past bug fixes" in the Insights tab counts those commits, besides
words such as "fix" and "bug".

### Several agents at once

Each agent that you start with "Start next ticket" gets a folder of its own with a branch of its own, so you can start the next one
while others are still working. For work without a ticket, use **New Session on a Branch** in the menu Project.

- **The Plan tab lists them** under “On branches of their own”: what each one is about, its branch, and what its agent is doing. From
  there you go to the agent, or go on with its last session. In the terminal, each has a tab with its name.
- **At the end, an agent opens a pull request**, if the project is on GitHub and you [let agents push](#let-agents-push) there. Otherwise
  it merges its branch into the main one on your computer, as long as your project's folder has that checked out.
- **`TODO.md` stays yours**: all agents tick and note things in the one in your project's folder, and don't commit it. That way you see
  it at once, and branches don't get in each other's way.
- **After a merge, the folder and its branch are deleted**, no matter whether you merged in Sidestack or on GitHub, or an agent did. The
  same goes for the folder of a review, and for a branch without a folder. That needs a [connection to GitHub](#connect-github), and
  happens while Sidestack is open. Its sessions can't go on after that.
- **What you may need stays**: a folder while an agent is open that was started in there, something isn't committed, or it has commits
  that weren't in the pull request. An agent that was started in your project's folder and made another one with `sidestack branch`
  doesn't count. A branch stays with its folder if its pull request didn't come from your app, such as a `develop` of yours.
- **On GitHub, the branch stays** unless you turn on **Automatically delete head branches** in the settings of the repository, under
  General.
- **The bin deletes a folder** that you don't need for another reason. It refuses while something in there isn't committed. The branch
  stays, unless your main branch has all of it.

The folders are in `.worktrees` in the project, as [worktrees of git](https://git-scm.com/docs/git-worktree), and git ignores them. They
need room on your disk: dependencies and builds are there again for each one. Agents are told to copy those in a way that takes no
space on a Mac until something changes.

Agents that you started elsewhere can do the same: `sidestack branch NAME` makes such a folder and prints where it is. Tell them in their
global instructions. A project without git or without a commit has no branches. There, one agent works at a time, in the project's
folder.

## Pull requests

The PRs tab (⇧⌘P) lists the open pull requests of a project whose repository is on GitHub: who made each one, how it was reviewed, and
how many threads aren't resolved.

A click on one shows what it changes, with the comments below the lines they are about. A resolved thread is one line that opens with a
click. `]`, `[`, `j` and `k` work as for a commit. **Conversation** has all that was said elsewhere: the description, general comments
and reviews, and threads about code that has changed since. ⌘R asks GitHub again, and so does coming back to the window.

Scroll down, and the title and description move away, so that the code has the whole page. The switch between **Changes**,
**Conversation** and **Insights** stays at the top. To get back to the list from there, click **PRs** in the bar of the window.

### What it does to the insights

**Insights** in a pull request compares the code before and after it, by the parts of the [Insights tab](#insights). The first line says
which of them get better or worse. Below, each part that changes has a sentence and a list: files that grow or shrink, functions that get
longer or harder to follow, new copies, ignored errors, broken rules, and links between modules. A click leads to that place in
**Changes**.

- **Gray is what stays, color is what changes**: blue is added, yellow and red are added where that makes it worse, and green goes away.
- **Worse** and **Better** go by the same limits as the [check before each commit](#before-each-commit). Links only count from 0.3 more or
  fewer for each module on average, and propagation cost from 3 % of a package.
- **Only the pull request counts**, not what came to the main branch since. In **Hotspots**, it is one more change, however many commits
  it has.
- **What comes from commits alone isn't compared**, such as **Focus** and **Past bug fixes**.
- **Your project's folder stays as it is.** If the code of the pull request isn't on your computer yet, Sidestack gets it from GitHub into
  the project's git, without a branch. Git deletes it after a few weeks. For that, your app has to be installed in the repository.

### Comment

- **On a line**: point at it and click the **+** beside its number. For several lines, first drag over their numbers.
- **In a thread**: click **Answer**. **Resolve** closes the thread, and **Open again** is there once you open a resolved one.
- **On the pull request as a whole**: click **Write a comment** at the end of **Conversation**.

**Send** puts the comment on GitHub at once, in your name. Until then, only you see it. It stays when you go to another page or project,
and the list says which pull requests have one, but it is lost when you quit Sidestack.

If there is no **+**, your app isn't in this repository: a note above the changes leads to the page where you add it. To ask for changes
formally, use **Open on GitHub**. If you have begun a review there, finish it first, as GitHub may refuse other comments until then.

### Have an agent review it

**Agent review** starts a new agent that knows nothing about how the code came about, which is the point: it looks at it with fresh eyes.
It reads the pull request and the code around it, and writes what it finds into the pull request, each finding at its line, with a
summary in **Conversation**. All of that is on GitHub, too, and comes from your app.

You can stay on the page: it says what the agent is doing, and shows the findings once it is done. **Go to …** leads to it, for example
when it needs your permission for something. A click later starts another new one, which looks at what is there by then and leaves out
what was said already. Of pi and Hermes, Sidestack can't tell when they are done: press ⌘R to see what they have written.

- **It only says what is wrong.** It changes no code and approves nothing. To have something fixed, tell the agent that wrote it, such as
  “look at the comments on #12”: `sidestack pr show 12` prints them.
- **Findings land where they belong.** The agent has to say what its line says, and Sidestack compares that before anything is written.
- **It is the agent you used last in the project**, and uses up your limit there like any other session.
- **Its folder** is `.worktrees/review-12` in the project. Keep nothing in there: the next review puts all files back. The bin in the Plan
  tab deletes it.
- **Not for forks.** Code from another repository could tell an agent what to do, so the button is off for those. For the same reason,
  `sidestack pr show` leaves out comments by people who can't write in your repository.

### Approve and merge

**Merge…** says what it is about to do and asks once more. Then it merges the pull request on GitHub, in your name. Where GitHub wants a
review first, the same click also approves it. It makes a merge commit, or what your repository allows instead.

**Approve** only says that you have looked at it. After that, you can tell an agent to merge it, such as “merge #12 when the tests pass”.
Their command merges only what you have approved: when other commits came since, you have to look again. The merge then comes from your
app, not from you. Agents can't approve anything themselves, unless you [let them](#let-agents-approve).

- **What you saw is what gets merged.** If somebody pushes in between, GitHub refuses, and the page shows the new state.
- **Merge… is gray** for a draft, and when there are conflicts. For those, ask an agent to merge the main branch into the other one.
- **Your own pull requests** can't be approved by you, so agents can't merge them either. **Merge…** works.
- **Both need the right to push**, see [Let agents push](#let-agents-push). Without it, merge on GitHub.
- **Your project's folder stays as it is.** Run `git pull` there to get what was merged.

Agents open pull requests at the end of their work, if you [let them push](#let-agents-push).

### Let agents resolve threads

Tell an agent to take care of the comments on a pull request. When it has dealt with one, it answers in the thread, such as with what it
has fixed, and resolves it. Both come from your app. If you don't agree, open the thread and click **Open again**.

- **The fix is there first**: an agent can't answer while its last changes are only on your computer, committed or not.
- **Threads by strangers** aren't shown to agents, so they can't resolve them either.
- **It needs the right to push**, see [Let agents push](#let-agents-push). GitHub asks for that, though resolving changes no code.

### Let agents approve

In the settings (⌘,), under GitHub, **Agents approve pull requests** says whether they may do that when you tell them to:

- **Never**, which it is at first. Only you approve, with a click.
- **As your app**: GitHub shows the app as the reviewer. That works for pull requests by you and by others, but not for those that agents
  have opened: they are by the app, too, and GitHub lets nobody approve their own. Agents still merge only what you have approved
  yourself. If GitHub wants a review before a merge, that of the app may count.
- **In your name**: works for those of your agents, too. GitHub shows you as the reviewer, and the text begins with “Approved by an
  agent”. Your own pull requests are approved by the app. **Agents can merge what they have approved in your name**, and a ruleset that
  wants one approval lets them. So one agent can write code, approve it and merge it without you looking at it, and something that it
  reads could talk it into that. Choose this only where you could live with that, as it counts for all projects.

An agent approves only the last commit, and only with that commit unchanged in its folder, and says what it has checked. It can't approve
pull requests from forks, and not in your name when you have asked for changes. If you don't agree with an approval in your name, dismiss
that review on GitHub: agents can't merge it then, nor approve the same commit in your name again. When you change the setting back, what
agents have approved in your name no longer lets them merge.

### Connect GitHub

Nothing is asked of GitHub until you connect it. For that, you create a
[GitHub app](https://docs.github.com/en/apps/overview) that belongs to you. That takes a minute, and once is enough for all projects:

1. Open the PRs tab of any project. If agents should open pull requests, turn on **Let agents push**, and read
   [what that means](#let-agents-push). Then click **Connect GitHub…**. Your browser opens GitHub, with the settings of the app filled
   in.
2. Give the app a name and click **Create GitHub App**. Agents appear on GitHub under this name, with `[bot]` behind it, so that others
   can tell them from you. No other app on GitHub may have the same.
3. Allow the app to act for you.
4. Choose the repositories it may use and click **Install**. Then go back to Sidestack.

If the tab says that GitHub doesn't show a repository to your app, click **Choose repositories…** and add it.

### What the app may do

- **Read code and pull requests, and write on pull requests**, only in the repositories you chose. The app can't push or merge, and
  neither can you with it, unless you [allow it](#let-agents-push). It also gets to see what is public on GitHub anyway.
- **It is private**: nobody else can install it. So it works in the repositories of your own account, but not in those of an
  organization, even if you own that. Pull requests by others in your repositories are shown.
- **Sidestack talks to GitHub directly**, with no server in between. It sends nothing from your projects, except what an agent pushes.
- **Your login and the app's private key** are in `github.json` in Sidestack's [data folder](#settings). Only your account on this
  computer can read that file, but so can all programs that you run, agents too. Don't copy it anywhere.

### Let agents push

With one more right, agents can push their branch and open a pull request. It comes from your app and not from you, so you can review
and approve it. The same right lets you [merge](#approve-and-merge) in Sidestack.

1. **Give the app the right**: turn on **Let agents push** before you connect GitHub. If it is connected already, click **Disconnect** in
   the settings (⌘,) and connect it again. That creates a new app, so delete the old one on GitHub or choose another name.
2. **Choose only the repositories** that agents should work in when you install it. The right counts in all of those.
3. **Protect your main branch**, because GitHub has no right for pushing only: this one also allows merging, changing any branch, and
   making tags and releases. In the settings of each repository, under Rules, Rulesets, add a branch ruleset for the default branch
   with **Require a pull request before merging**. In there, set the required approvals to 1 and turn on **Dismiss stale pull request
   approvals when new commits are pushed**. Put yourself (“Repository admin”) on the bypass list. Then nothing gets into that branch
   from an agent that you haven't approved, unless you let agents approve [in your name](#let-agents-approve): GitHub can't tell that
   from you. If agents should never merge, also turn on **Restrict updates**. If a tag starts something,
   such as a release, add a tag ruleset with **Restrict creations** as well. For private repositories, rulesets need a paid plan of
   GitHub.

You can also keep the app and change it on GitHub. There are two pages for that, which look alike. **Open the app on GitHub** in the
settings leads to the first: under **Permissions & events**, Repository permissions, set **Contents** to “Read and write”, and click
**Save changes** at the bottom. The second is the app under [your installed apps](https://github.com/settings/installations), where you
accept the change. It only counts then.

Then tell an agent to open a pull request. Those that Sidestack starts know how, and others can read it in `sidestack --help`:

    sidestack pr create "Add a login" "Keeps the session in a file, so that ..."
    sidestack pr push      # adds later commits to it
    sidestack pr merge 12  # once you have approved it
    sidestack pr show 12   # what it is for, and what was said about it
    sidestack pr resolve 12 PRRT_abc "Fixed, it saves first now"
    sidestack pr approve 12 "Read all changes and ran the tests"  # if you let agents

The command keeps to limits that GitHub doesn't have. It only pushes the branch that is checked out, never the main branch or tags, and
overwrites nothing. It merges only what you have [approved](#approve-and-merge), up to the last commit, or what agents have approved
[in your name](#let-agents-approve) if you let them. It refuses to push

- commits that are on your main branch here but not on GitHub, because the pull request would publish them, too: push them first
- commits with a key or token, also when a later one takes it out
- a branch that GitHub has already without a pull request, as it may be somebody else's
- changes to workflows in `.github/workflows`: GitHub wants yet another right for those

**These limits are not a wall.** An agent runs with your account on this computer. One that wants to could read the login, use it without
the command, and change what the app may change. The rulesets still stop it when it acts as the app, but not when it uses your own
login: with that, it could even approve in your name. It could also change the settings of Sidestack, which are a file. To take the right
back, set **Contents** to “Read-only” again. That counts at once.

### Disconnect, and when something is wrong

**Disconnect** in the settings (⌘,) deletes the login on this computer. The app stays on GitHub until you delete it there: **Open the app
on GitHub** leads to it, and the button for deleting is under Advanced.

- **GitHub wants you to sign in again**: click **Sign in**. This happens when you haven't looked at a pull request for six months, or
  have revoked the app's access.
- **GitHub shows “404” when you sign in**: the app was deleted. Disconnect, then connect again to create a new one.
- **An agent may not push**: the command says whether the app lacks the right, or you have yet to accept it. See
  [Let agents push](#let-agents-push).
- **It can't be merged**: the page shows the reason that GitHub gives, such as a check that has to pass first. A pull request that changes
  something in `.github/workflows` has to be merged on GitHub, as the app has no right for those files.
- **The port can't be opened**: GitHub leads your browser back to a port on this computer that the app remembers, and another program is
  using it. Close that program, or disconnect and connect again.
- **The changes are missing**: GitHub doesn't send very large ones. They are on its page.

## Security

The Security tab (⇧⌘S) lists keys and tokens that are where they don't belong:

- **In files** that are committed or could be. What git ignores is left out, as that is where secrets belong
- **In commits**, on all branches and in the stash. It says whether the commit was pushed
- **In sessions** of coding agents, which keep all that a command printed. One-off runs by scripts aren't searched

Make a new one where the key comes from and revoke the old one there. Then click **Revoked** to take it off the list. A comment with
“not a secret” on the same line, or the one above, does that for a made-up one. In the settings that agents have in a project,
such as `.claude/settings.local.json`, passwords are found, too. Anywhere else, they can't be told from other text.

Below are files such as `.env` with secret values that git doesn't ignore.

A secret is never shown or stored, and nothing about it leaves your computer.

**Updates that close known holes** come from your lockfiles: those of Cargo, npm, pnpm, Yarn, Bun, uv and Poetry, and `go.mod` and
`requirements.txt`. Each package has one line with the version to go to, and a click shows its holes. First come packages that are an
attack themselves, then holes that attackers are known to use, then the others by how likely that is. Whether your code uses the part
with the hole isn't known.

For this, Sidestack downloads public lists once you allow it: [OSV](https://osv.dev),
[KEV](https://www.cisa.gov/known-exploited-vulnerabilities-catalog) and [EPSS](https://www.first.org/epss/). At first, that is 226 MB for
npm, 39 for Python, 13 for Go, 4 for Rust and 5 for the other two, and later what has changed, once a day at most. It tells which
languages your projects are in, but none of your packages. A switch in the settings turns it off.

**All packages** shows what the project is built from: the packages it asks for, with their licenses and how many others each one brings
along. A click shows those, and **Show all** lists every package with what it comes with.

Licenses of npm and Python packages are in the lockfile or the project's folder. Those of Rust and Go are in `~/.cargo` and `~/go`, where
Cargo and Go keep what they download. Sidestack asks before it reads them there, opens nothing else in these folders, and a switch in the
settings turns it off. Go packages only have the text of their license, so an unusual one isn't known.

**Save as SBOM…** writes the same list for other programs, in the format [CycloneDX](https://cyclonedx.org) 1.6.

**Requests by what runs before them** make the one stand out that skips a check the others have. Sidestack finds functions around a
handler in Go, handlers before it in Express, and decorators and `Depends` in Python. It names them with what they say about themselves,
but doesn't judge: whether one checks the login is for you to see.

**What runs without asking** lists workflows on GitHub that don't say what they may do, and rules in a project's settings that let
agents run nearly anything, such as `Bash(python3:*)`.

A red sign in the top bar of the window tells when something can't wait: a secret that leaked, a package that is an attack, or a hole
that attackers are known to use. For that, a project is searched when you select it, at most once an hour.

**Find a package** tells which of your projects are built from one, for when it turns out to be an attack.

`sidestack security` prints the same for agents. `sidestack security packages` lists all packages, `sidestack security sbom > app.cdx.json`
writes the SBOM, and `sidestack security uses axios` finds a package.

## Settings

In the app, ⌘, opens the settings. They are kept in `~/.config/sidestack/config.json`, which you can also
edit by hand; the app reads it when it starts. These are the defaults:

    {
      "folders": [],
      "projects": [],
      "llm": {
        "provider": "none",
        "base_url": "http://localhost:1234/v1",
        "model": "qwen/qwen3.6-35b-a3b",
        "reasoning_effort": "none",
        "allow_remote": false
      },
      "reminder": { "enabled": true, "day": "friday", "time": "16:00" },
      "known_holes": false,
      "package_folders": false,
      "agent_approvals": "never"
    }

`"agent_approvals"` can also be `"app"` or `"user"`, see [Let agents approve](#let-agents-approve).

Agents, nvim and shells open in the project's Terminal tab. They run in [tmux](https://github.com/tmux/tmux),
which you need to install, in a session named after the project. So they go on when you close Sidestack, and you can
show them elsewhere with `tmux attach`. Links open with ⌘ and a click.

Sidestack also finds agents you started elsewhere. One in tmux shows in the Terminal tab, others only in the project list.

⌘J, or one of the two buttons at the top right, shows the terminal below or beside the page.

Every folder directly inside one of `folders` is a project, and so is each of `projects` itself. Sidestack reads
nothing outside them, except the licenses in `~/.cargo` and `~/go` if you allow that. You can add and remove both in the settings.

The list shows projects by activity, or in your own groups: choose **Groups** above it, then drag projects into a
group or right-click them. Projects without a group are listed by the folder they are in.

**+** above the list adds a group or creates a new project: an empty folder with the name and in the place you choose.

Nobody writes READMEs until you choose someone in the settings. `"provider": "openai"` is a model on your computer, at
`base_url`, for example in LM Studio.

To have Claude write them with your Claude
Code login (never with an API key), set `"provider": "claude-code"`, `"model": "claude-sonnet-5-6"` and `"allow_remote": true`.
Asking for a README then sends the names of the project's files, how each one starts, and commit messages to Anthropic. Files
that git ignores and hidden ones stay on your computer. What looks like a password or key is removed first, but that can miss
some.

Sidestack keeps the title and folder of each session, and when it was worked in and may have made commits, in
`~/Library/Application Support/sidestack` (`~/.local/share/sidestack` on Linux), because agents delete old sessions. It keeps
nothing that was said in them: that is read from the agent's own files when you open a session, and is gone when they are.
Your login for GitHub is in that folder, too, if you have [connected](#connect-github) it. Pull requests aren't stored.

## More

- [Tickets](TODO.md): what's next
- [Roadmap](docs/roadmap.md): goal, current state and how each part was built
- [Decisions](docs/decisions.md): what was decided and why
- [AGENTS.md](AGENTS.md): how to work on the code
- [Releasing](docs/releasing.md): how a new version gets to other Macs

Sidestack is under the [MIT license](LICENSE). The licenses of what is built into the app are in
`Sidestack.app/Contents/Resources/Licenses.txt`.
