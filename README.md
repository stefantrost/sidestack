# Sidestack

Shows where your side projects stand, so you can pick one up again within a minute. For each project:
current state, what happened last and what's next, each with its sources.

It uses git, READMEs and plans, and sessions from Claude Code, omp, pi, opencode and Hermes. It only reads them, except for
`TODO.md`, where you can keep tickets.

## Use

    cargo run --release -- list                  # all projects, most recently active first
    cargo run --release -- show my-app           # one project, with a summary
    cargo run --release -- show my-app --facts   # the same without the LLM
    cargo run --release -p sidestack-app         # the window; run scripts/zig.sh once before

`scripts/bundle.sh --install` builds the window as a Mac app, copies it to Applications and opens it. It needs Xcode, and
downloads Zig into `.zig` the first time, to build the terminal.
The app keeps an icon in the top bar when its window is closed. Quit it from there or with ⌘Q.

In the window, ⌘R reads your projects again. It also does that when you switch back to it.

A click on a link in a document, plan or summary opens it: a page in the browser, a file of the project in nvim or in its tab.

## Tickets

The Plan tab lists the tickets in a project's `TODO.md`. Adding the first one creates the file:

    ## Next

    - [ ] Done first
          Indented lines belong to the ticket.
    - [ ] Done after that

    ## New

    - [ ] Found by an agent

Drag tickets to change their order, or from New to Next. The place in the file is the order. The bin deletes a ticket, and
Undo puts it back until you leave the tab. "Start next ticket" opens an agent and gives it the first one.

Agents started or continued from Sidestack do each ticket on a branch of its own, merge it when it is done, and don't wait
when a question comes up. If the answer is easy to change later, they assume one and note it below the ticket. If it is only
about a part, that part becomes a ticket under New. Otherwise they park the ticket:

    - [ ] Export summaries as PDF
          Question: one file per project, or one for all?
          Started on branch `pdf-export`.

"Start next ticket" skips it until you add a line `Answer: ...` below the question. What exactly agents are told is in
`crates/core/src/ticket-rules.md`. opencode and Hermes get it only with "Start next ticket", and Claude Code not in sessions
that were started elsewhere. For those, and for agents you start yourself, add rules to their global instructions.

## Settings

In the app, ⌘, opens the settings. They are kept in `~/.config/sidestack/config.json`, which you can also
edit by hand; the app reads it when it starts. These are the defaults:

    {
      "folders": ["~/Projects/personal", "~/Projects/playground", "~/Projects/techscene"],
      "projects": [],
      "llm": {
        "provider": "openai",
        "base_url": "http://localhost:1234/v1",
        "model": "qwen/qwen3.6-35b-a3b",
        "reasoning_effort": "none",
        "allow_remote": false
      },
      "reminder": { "enabled": true, "day": "friday", "time": "16:00" }
    }

Projects open in Tern, Ghostty or Sidestack itself, whichever you chose last in the app (`"terminal": "tern"`,
`"ghostty"` or `"sidestack"`).

In Sidestack, agents, nvim and shells open in the project's Terminal tab. They run in [tmux](https://github.com/tmux/tmux),
which you need to install, in a session named after the project. So they go on when you close Sidestack, and you can
show them elsewhere with `tmux attach`. Links open with ⌘ and a click.

⌘J, or one of the two buttons at the top right, shows the terminal below or beside the page.

Every folder directly inside one of `folders` is a project, and so is each of `projects` itself. Sidestack reads
nothing outside them. You can add and remove both in the settings.

The list shows projects by activity, or in your own groups: choose **Groups** above it, then drag projects into a
group or right-click them. Projects without a group are listed by the folder they are in.

**+** above the list adds a group or creates a new project: an empty folder with the name and in the place you choose.

To have Claude write the summaries with your Claude
Code login (never with an API key), set `"provider": "claude-code"`, `"model": "claude-sonnet-5-6"` and `"allow_remote": true`.
Summaries then send session excerpts, commit messages, names of uncommitted files, plans and docs to
Anthropic. What looks like a password or key is removed first, but that can miss some.

Sidestack keeps summaries and short session excerpts in `~/Library/Application Support/sidestack`
(`~/.local/share/sidestack` on Linux), because agents delete old sessions.

## More

- [Tickets](TODO.md): what's next
- [Roadmap](docs/roadmap.md): goal, current state and how each part was built
- [Decisions](docs/decisions.md): what was decided and why
- [AGENTS.md](AGENTS.md): how to work on the code
