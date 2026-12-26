//! The Map tab: which part of the code it shows, and what of it stands out.

use anyhow::Result;
use sidestack_core::map::{Change, Map, Picture, Scope};

use super::page::Answer;
use super::{App, News};

/// What the colors of the boxes are about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lens {
    #[default]
    Parts,
    /// Where work piles up.
    Hotspots,
    /// What a change goes to.
    Changes,
}

#[derive(Default)]
pub struct MapPage {
    /// Number of the request whose answer is awaited or shown.
    request: u32,
    /// `None` until the code was read, or why it can't be.
    pub read: Option<Result<Map, String>>,
    pub scope: Scope,
    /// What there is to see of it.
    pub picture: Picture,
    pub lens: Lens,
    /// The change shown, by its place in [`Map::changes`].
    change: usize,
    /// The box that the pointer is on.
    pub pointed: Option<Scope>,
}

impl MapPage {
    pub fn show(&mut self, scope: Scope) {
        if let Some(Ok(map)) = &self.read {
            // It may be gone since the code was read last.
            self.scope = if map.has(&scope) { scope } else { Scope::All };
            self.picture = map.picture(&self.scope);
            self.pointed = None;
        }
    }

    /// The change to show, and whether there are newer and older ones.
    pub fn change<'a>(&self, map: &'a Map) -> Option<(&'a Change, [bool; 2])> {
        let change = map.changes.get(self.change)?;
        Some((change, [self.change > 0, self.change + 1 < map.changes.len()]))
    }

    pub fn show_older(&mut self) {
        self.change += 1;
    }

    pub fn show_newer(&mut self) {
        self.change = self.change.saturating_sub(1);
    }

    pub fn point(&mut self, scope: &Scope, is_on: bool) {
        // Another box may have come first.
        if is_on || self.pointed.as_ref() == Some(scope) {
            self.pointed = is_on.then(|| scope.clone());
        }
    }

    fn take(&mut self, read: Result<Map, String>) {
        let hash =
            |map: &Map, at: usize| map.changes.get(at).and_then(|c| Some(c.commit.as_ref()?.hash.clone()));
        let shown = self.read.as_ref().and_then(|read| hash(read.as_ref().ok()?, self.change));
        // Stays at an older commit when there are new ones, and otherwise follows the newest.
        let same = read
            .as_ref()
            .ok()
            .filter(|_| self.change > 0)
            .and_then(|map| (0..map.changes.len()).find(|at| shown.is_some() && hash(map, *at) == shown));
        self.change = same.unwrap_or(0);
        self.read = Some(read);
        let pointed = self.pointed.take();
        self.show(self.scope.clone());
        self.pointed = pointed;
    }
}

impl App {
    /// Reads how the code of the project shown is divided. Until that is done, the page stays as it is.
    pub(super) fn read_map(&mut self) {
        let (Some(sidestack), Some(facts)) = (self.sidestack.clone(), self.project().cloned()) else {
            return;
        };
        self.requests += 1;
        let request = self.requests;
        self.insights.get_or_insert_default().map.request = request;
        self.background("read the code", move || {
            Some(News::Answered(Answer::Map { request, read: sidestack.map(&facts).map(Box::new) }))
        });
    }

    pub(super) fn take_map(&mut self, request: u32, read: Result<Box<Map>>) {
        if let Some(page) = self.insights.as_mut().filter(|page| page.map.request == request) {
            page.map.take(read.map(|read| *read).map_err(|e| format!("{e:#}")));
        }
    }

    /// Changes what the Map tab shows.
    pub fn change_map(&mut self, change: impl FnOnce(&mut MapPage)) {
        if let Some(page) = &mut self.insights {
            change(&mut page.map);
        }
    }
}
