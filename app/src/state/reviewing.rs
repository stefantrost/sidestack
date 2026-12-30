//! Having a fresh agent review the pull request that is shown. It works in a folder of its own, and the page stays.

use anyhow::Result;
use jiff::{SignedDuration, Timestamp};
use sidestack_core::Agent;
use sidestack_core::turns::State;

use super::page::Answer;
use super::pulls::Pulled;
use super::writing::Whose;
use super::{App, News};

/// How long it can take until an agent that was started is seen.
const SOON: SignedDuration = SignedDuration::from_secs(60);

/// A review that the user has asked for. There is one for each pull request.
pub struct Asked {
    whose: Whose,
    /// When its agent was started. `None` while its folder is being made, which takes a while with much code.
    since: Option<Timestamp>,
}

/// How far the review of a pull request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review<'a> {
    /// There is none, or it is over.
    None,
    /// Its agent isn't there yet.
    Starting,
    Running(&'a Agent),
}

impl App {
    fn shown_number(&self) -> Option<Whose> {
        Some((self.selected.clone()?, self.shown_pull()?.about.number))
    }

    /// The agents in the folder for reviews of the pull request that is shown, those that need the user first.
    fn reviewers(&self) -> impl Iterator<Item = &Agent> {
        let number = self.shown_number().map(|(_, number)| number);
        let tree = self.worktrees().iter().find(|tree| number.is_some() && tree.reviews() == number);
        self.agents_here().filter(move |agent| tree.is_some_and(|tree| agent.cwd.starts_with(&tree.path)))
    }

    pub fn review(&self) -> Review<'_> {
        // One that ends with a question has written its review by then. What some agents do can't be known: while they are
        // open, others can be started.
        let is_at_it = |agent: &&Agent| matches!(agent.state, State::Working | State::Waiting);
        if let Some(agent) = self.reviewers().find(is_at_it) {
            return Review::Running(agent);
        }
        let shown = self.shown_number();
        let asked = self.starting.reviews.iter().find(|asked| Some(&asked.whose) == shown.as_ref());
        let is_over = |since: Timestamp| {
            // One that was open before has nothing to do with it.
            let has_ended = |agent: &Agent| agent.state != State::Idle && agent.since >= Some(since);
            Timestamp::now().duration_since(since) > SOON || self.reviewers().any(has_ended)
        };
        match asked {
            Some(asked) if !asked.since.is_some_and(is_over) => Review::Starting,
            _ => Review::None,
        }
    }

    /// The agent that has reviewed it, or is at it.
    pub fn reviewer(&self) -> Option<&Agent> {
        self.reviewers().next()
    }

    /// Starts a new agent on the pull request that is shown. What it finds, it writes there.
    pub fn start_review(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        let (Some(whose), Some(tool)) = (self.shown_number(), self.usual_tool()) else { return };
        if self.review() != Review::None {
            return;
        }
        self.error = None;
        self.forget_review(&whose);
        self.starting.reviews.push(Asked { whose: whose.clone(), since: None });
        let (open, asked) = (self.outside.open, whose.clone());
        let starts = self.background("start the review", move || {
            let (project, number) = &asked;
            let start = || {
                let ready = sidestack.prepare_review(&facts, *number)?;
                let command = tool.command_with(&ready.message, &sidestack.review_rules()?);
                open(project, &ready.path, Some(&command)).map(drop)
            };
            let result = start();
            Some(News::Answered(Answer::Pulls(Pulled::Started(asked, result))))
        });
        if !starts {
            self.forget_review(&whose);
        }
    }

    pub(super) fn take_started(&mut self, whose: &Whose, result: Result<()>) {
        match result {
            Ok(()) => {
                if let Some(asked) = self.starting.reviews.iter_mut().find(|asked| asked.whose == *whose) {
                    asked.since = Some(Timestamp::now());
                }
                // Its folder is there now, and soon the agent is, too.
                self.scan();
            }
            Err(e) => {
                self.forget_review(whose);
                self.error = Some(format!("Can't start the review of #{}: {e:#}", whose.1));
            }
        }
    }

    fn forget_review(&mut self, whose: &Whose) {
        self.starting.reviews.retain(|asked| asked.whose != *whose);
    }

    /// Goes to the agent that reviews the pull request that is shown.
    pub fn go_to_reviewer(&mut self) {
        let Some(agent) = self.reviewer().cloned() else { return };
        let go_to = self.outside.go_to;
        self.show_in_terminal("Can't go to the agent", move |_| go_to(&agent));
    }
}
