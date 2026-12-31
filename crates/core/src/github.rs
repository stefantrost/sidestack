//! Pull requests on GitHub, through an app that the user creates there for themselves. See decisions 74, 75, 79, 81, 83
//! and 84.

mod bot;
mod connect;
mod graphql;
mod http;
mod login;
pub mod merging;
pub(crate) mod past;
pub mod pulls;
pub mod writing;

use std::path::Path;

pub(crate) use bot::{Bot, Need, Opened, Remark};
pub use connect::Visit;
pub use login::Connection;

use crate::facts::Facts;

/// Where GitHub is.
#[derive(Debug, Clone)]
pub struct Site {
    /// Its pages.
    pub web: String,
    pub api: String,
}

impl Default for Site {
    fn default() -> Site {
        Site { web: "https://github.com".into(), api: "https://api.github.com".into() }
    }
}

impl Site {
    /// A stand-in for GitHub, with everything at one address.
    pub fn at(address: &str) -> Site {
        Site { web: address.into(), api: format!("{address}/api") }
    }
}

/// A repository on GitHub, whose name is `owner/name` there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub owner: String,
    pub name: String,
}

impl Repository {
    /// The one that a project is pushed to. `None` when that isn't on GitHub.
    pub fn of(facts: &Facts) -> Option<Repository> {
        let page = facts.git.as_ref()?.page.as_ref()?;
        let (owner, name) = page.strip_prefix("https://github.com/")?.split_once('/')?;
        (!name.contains('/')).then(|| Repository { owner: owner.into(), name: name.into() })
    }
}

/// GitHub, with the login that is kept in the data folder.
pub(crate) struct GitHub<'a> {
    pub site: &'a Site,
    pub data: &'a Path,
}
