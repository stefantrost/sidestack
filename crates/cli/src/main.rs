mod insights;
mod pulls;
mod render;
mod security;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use serde_json::json;
use sidestack_core::{Sidestack, project};

const USAGE: &str = "\
Sidestack: where your side projects stand.

Usage:
  sidestack list [--json]
  sidestack show <project> [--json]
  sidestack insights [<list> | <path>]
  sidestack gate [--staged]
  sidestack security [packages | sbom | uses <package>]
  sidestack branch <name>
  sidestack pr create <title> <description>
  sidestack pr push
  sidestack pr merge <number>
  sidestack pr show <number>
  sidestack pr review <number> < findings.json
  sidestack pr resolve <number> <thread> <answer>
  sidestack pr approve <number> <what you checked>

  <project> is a name, or group/name when two projects share one.
  --json  print JSON

  insights tells where the code of the project in this folder is hard to work on: the
  worst of each list, one list in full, or what there is to know about one file. The path
  can also be the folder of another project. It only counts, and changes nothing.
  <list> is one of these:
    of the code      size, length, complexity, cognitive, duplicates or errors
    of its modules   loops, rules, links, reach or pairs
    of the commits   hotspots, churn, fixes, coupling or focus

  gate fails when a function of the project in this folder has more than 30 lines, a
  complexity above 10 or a cognitive complexity above 15, when a rule such as \"`core` must
  not use `ui`\" in its AGENTS.md is broken, when more modules need each other than at the
  last commit, or when a key or token is in a file. It names all of those, and is made for
  checks before a commit.
  --staged  measure what is staged, and fail only for what the next commit makes worse. Git
            asks this way when commits are checked, which is a switch in the app's settings

  security names keys and tokens of the project in this folder that are where they don't
  belong: in its files, in any commit and in the sessions of its agents. It says what kind
  each one is and where, and never prints it. It also lists the packages with known holes,
  with the version to go to, the most urgent first.
  packages  list all packages that the project is built from, with what brings them
  sbom      print the same as an SBOM, in the format CycloneDX 1.6
  uses      list the projects that are built from a package, with each version of it

  branch makes a folder for a branch of the project in this folder, and prints where it is. So
  several agents can work on a project at once, each on a branch of its own. The branch is
  made from the main one, unless it is there already. The folder is a worktree of git, below
  .worktrees in the project, which git ignores. Files that git ignores aren't in it, such as
  dependencies and builds. The app deletes it after its pull request was merged, and
  `git worktree remove` does at any time.

  pr is for agents, to get their work to GitHub when the user wants a pull request. It pushes
  the branch that is checked out in this folder, in the name of the app that the user has
  created in the PRs tab. The main branch and tags stay as they are, and nothing is
  overwritten. It refuses to publish commits of the main branch that the user hasn't pushed,
  and keys or tokens.
  create  open a pull request. The description is Markdown
  push    add the new commits of the branch to its open pull request
  merge   merge a pull request, when the user wants it. It refuses unless the user has approved
          the last commit, with Approve in the PRs tab or on GitHub. An approval by an agent in
          the user's name counts, too, as long as the settings of the app allow those
  show    print what a pull request is for and what was said about it. Comments by people who
          can't write in the repository are left out, as they could tell an agent what to do
  review  write a review, each finding at its line. It is about the commit that is checked out
          in this folder, and refuses all of it when a line isn't among the changes or says
          something else. The input is JSON:
          {\"summary\": \"...\", \"findings\": [{\"path\": \"src/a.rs\", \"line\": 42,
          \"code\": \"what line 42 says\", \"body\": \"Markdown\"}]}. For several lines, \"from\" is
          the first, and \"code\" what that one says. For one that was taken out, add
          \"removed\": true
  resolve write an answer in a thread, such as what was fixed, and mark it as resolved. show
          prints the name of each open thread. It refuses while the branch of the pull request
          has changes or commits here that aren't pushed
  approve approve a pull request, when the user wants it. The settings of the app say whether
          agents may, and in whose name: that of the user's app, which doesn't count for merge,
          or that of the user. It is about the commit that is checked out in this folder, which
          has to be the last one, without changes to its files
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let output = match run(&args) {
        Ok(output) => output,
        Err(e) => {
            eprintln!("sidestack: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    match io::stdout().write_all(output.as_bytes()) {
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            eprintln!("sidestack: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}

enum Request<'a> {
    List {
        json: bool,
    },
    Show {
        name: &'a str,
        json: bool,
    },
    /// About a list or a path.
    Insights(Option<&'a str>),
    Gate {
        /// Whether it is about the next commit.
        staged: bool,
    },
    Security(Security<'a>),
    /// By name.
    Branch(&'a str),
    Pull(pulls::Request<'a>),
}

enum Security<'a> {
    All,
    Packages,
    Sbom,
    /// The projects with a package.
    Uses(&'a str),
}

impl<'a> Security<'a> {
    fn parse(words: &[&'a str]) -> Option<Security<'a>> {
        match *words {
            [] => Some(Security::All),
            ["packages"] => Some(Security::Packages),
            ["sbom"] => Some(Security::Sbom),
            ["uses", package] => Some(Security::Uses(package)),
            _ => None,
        }
    }

    fn run(self, sidestack: &Sidestack, style: &render::Style) -> Result<String> {
        match self {
            Security::All => security::run(sidestack, &insights::here()?, style),
            Security::Packages => security::packages(sidestack, &insights::here()?),
            Security::Sbom => security::sbom(sidestack, &insights::here()?),
            Security::Uses(package) => security::uses(sidestack, package),
        }
    }
}

/// `None` when it is how to use the command.
fn parse(args: &[String]) -> Result<Option<Request<'_>>> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pr", "-h" | "--help", ..] | ["pr", _, "-h" | "--help"] => Ok(None),
        ["pr", ref words @ ..] => {
            let pull = pulls::parse(words).with_context(|| format!("unknown command\n\n{USAGE}"))?;
            Ok(Some(Request::Pull(pull)))
        }
        _ => parse_with_flags(args),
    }
}

/// All but `pr`, whose words can begin with a dash.
fn parse_with_flags(args: &[String]) -> Result<Option<Request<'_>>> {
    let (flags, words): (Vec<&str>, Vec<&str>) =
        args.iter().map(String::as_str).partition(|a| a.starts_with('-'));
    if flags.iter().any(|f| matches!(*f, "-h" | "--help")) {
        return Ok(None);
    }
    let json = flags.contains(&"--json");
    let (request, allowed): (_, &[&str]) = match words[..] {
        ["list"] => (Request::List { json }, &["--json"]),
        ["show", name] => (Request::Show { name, json }, &["--json"]),
        ["insights", ref what @ ..] if what.len() < 2 => (Request::Insights(what.first().copied()), &[]),
        ["gate"] => (Request::Gate { staged: flags.contains(&"--staged") }, &["--staged"]),
        ["security", ref what @ ..] => {
            let what = Security::parse(what).with_context(|| format!("unknown command\n\n{USAGE}"))?;
            (Request::Security(what), &[])
        }
        ["branch", name] => (Request::Branch(name), &[]),
        [] => return Ok(None),
        _ => bail!("unknown command\n\n{USAGE}"),
    };
    if let Some(flag) = flags.iter().find(|f| !allowed.contains(f)) {
        bail!("unknown option {flag}\n\n{USAGE}");
    }
    Ok(Some(request))
}

fn run(args: &[String]) -> Result<String> {
    let Some(request) = parse(args)? else { return Ok(USAGE.into()) };
    if let Request::Gate { staged: true } = request {
        return insights::gate_commit();
    }
    let sidestack = load()?;
    let style = render::Style {
        color: io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        now: Timestamp::now(),
    };
    match request {
        Request::Insights(what) => insights::run(&sidestack, what, &style),
        Request::Gate { .. } => insights::gate(&sidestack),
        Request::Security(what) => what.run(&sidestack, &style),
        Request::Branch(name) => {
            let made = sidestack.branch_at(&insights::here()?, name)?;
            Ok(format!("{}\n", made.path.display()))
        }
        Request::Pull(pull) => pulls::run(&sidestack, &insights::here()?, pull),
        Request::List { json } => list(&sidestack, json, &style),
        Request::Show { name, json } => show(&sidestack, name, json, &style),
    }
}

fn list(sidestack: &Sidestack, json: bool, style: &render::Style) -> Result<String> {
    let all = sidestack.scan()?;
    if json { pretty(&json!(all)) } else { Ok(render::list(&all, style)) }
}

fn show(sidestack: &Sidestack, name: &str, json: bool, style: &render::Style) -> Result<String> {
    let all = sidestack.scan()?;
    let facts = project::find(&all, name, |f| &f.project)?;
    if json { pretty(&json!(facts)) } else { Ok(render::show(facts, style)) }
}

/// Fails as long as nobody has said where the projects are.
fn load() -> Result<Sidestack> {
    let sidestack = Sidestack::load()?;
    if sidestack.config.has_no_places() {
        bail!(
            "there is no folder to look for projects in yet. Choose one in the app, or list some as \
             \"folders\" in {}",
            sidestack.config_file().display()
        );
    }
    Ok(sidestack)
}

fn pretty(value: &serde_json::Value) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}
