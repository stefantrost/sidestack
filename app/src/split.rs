//! Where the terminal shows: in its tab, or in a split below or beside the page.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rune_kit::shell::SplitAxis;
use serde::{Deserialize, Serialize};
use sidestack_core::store;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Below,
    Beside,
}

impl Side {
    pub fn axis(self) -> SplitAxis {
        match self {
            Side::Below => SplitAxis::Vertical,
            Side::Beside => SplitAxis::Horizontal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Split {
    pub side: Side,
    pub open: bool,
    /// Whether programs open in the split instead of the tab.
    pub preferred: bool,
    /// The page's share of the height when the terminal is below.
    below: f32,
    /// The page's share of the width when the terminal is beside it.
    beside: f32,
}

const HALF: f32 = 0.5;

impl Default for Split {
    fn default() -> Split {
        Split { side: Side::Below, open: false, preferred: false, below: HALF, beside: HALF }
    }
}

impl Split {
    pub fn share(&self) -> f32 {
        match self.side {
            Side::Below => self.below,
            Side::Beside => self.beside,
        }
    }

    pub fn set_share(&mut self, share: f32) {
        match self.side {
            Side::Below => self.below = share,
            Side::Beside => self.beside = share,
        }
    }

    pub fn halve(&mut self) {
        self.set_share(HALF);
    }
}

fn file(data: &Path) -> PathBuf {
    data.join("split.json")
}

/// The default when there is none yet, or when the file can't be read.
pub fn load(data: &Path) -> Split {
    store::read(&file(data)).ok().flatten().unwrap_or_default()
}

pub fn save(data: &Path, split: &Split) -> Result<()> {
    store::write(&file(data), split)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_keeps_its_size_and_a_damaged_file_is_ignored() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(load(data.path()), Split::default());
        let mut split = Split { side: Side::Beside, open: true, ..Split::default() };
        split.set_share(0.3);
        split.side = Side::Below;
        assert_eq!(split.share(), 0.5);
        split.side = Side::Beside;
        save(data.path(), &split).unwrap();
        assert_eq!((load(data.path()), load(data.path()).share()), (split, 0.3));
        std::fs::write(file(data.path()), "{").unwrap();
        assert_eq!(load(data.path()), Split::default());
    }
}
