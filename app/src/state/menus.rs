//! The menu bar and the menu of the icon in the top bar, as the system has them. What is in them is made in
//! [`crate::menu`] and [`crate::tray`].

use rune::{MenuItem, Tray, TrayItem};
use sidestack_core::Status;
use sidestack_core::tools::Tool;

use super::{App, has_pulls};

/// What the items in the menu bar depend on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offers {
    /// Whether there is a project to open something in.
    pub opens: bool,
    /// Whether that may have code.
    pub has_code: bool,
    /// See [`App::can_branch`].
    pub can_branch: bool,
    /// See [`App::way_back`].
    pub way_back: Option<String>,
    pub tools: Vec<Tool>,
    /// Whether its repository has a page.
    pub has_page: bool,
    /// Whether it can have pull requests.
    pub has_pulls: bool,
}

impl App {
    pub fn offers(&self) -> Offers {
        let Some(facts) = self.project().filter(|facts| facts.status != Status::Gone) else {
            return Offers::default();
        };
        Offers {
            opens: true,
            has_code: facts.status != Status::Empty,
            can_branch: self.can_branch(),
            way_back: self.way_back(),
            tools: self.tools.clone(),
            has_page: facts.git.as_ref().is_some_and(|git| git.page.is_some()),
            has_pulls: has_pulls(facts),
        }
    }

    /// What the menu bar has to be made for. `None` while it is up to date, or can't be changed.
    pub fn new_offers(&self) -> Option<Offers> {
        self.handle.as_ref()?;
        Some(self.offers()).filter(|offers| *offers != self.offers)
    }

    /// Changes the menu bar to `items`, which were made for `offers`.
    pub fn set_menu(&mut self, offers: Offers, items: Vec<MenuItem<App>>) {
        if let Some(Err(e)) = self.handle.as_ref().map(|handle| handle.set_menu(items)) {
            eprintln!("sidestack: can't change the menu bar: {e}");
        }
        self.offers = offers;
    }

    /// Takes the icon in the top bar, and begins to keep an eye on things for its menu.
    pub fn attach(&mut self, tray: Tray) {
        self.tray = Some((tray, Vec::new()));
        if let Some(handle) = self.handle.clone() {
            self.watch(handle);
        }
    }

    /// Changes the menu of the icon in the top bar, unless it has these items.
    pub fn set_tray_menu(&mut self, items: Vec<TrayItem>) {
        if let Some((tray, shown)) = &mut self.tray
            && *shown != items
        {
            tray.set_menu(items.clone());
            *shown = items;
        }
    }
}
