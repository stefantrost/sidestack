//! Reopens the window where it was.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rune::WindowPlacement;
use serde::{Deserialize, Serialize};
use sidestack_core::store;

#[derive(Serialize, Deserialize)]
struct Saved {
    position: (i32, i32),
    content_position: (i32, i32),
    content_size: (u32, u32),
    scale: f64,
    maximized: bool,
    full_screen: bool,
}

fn file(data: &Path) -> PathBuf {
    data.join("window.json")
}

/// `None` on the first start, or when the file can't be read: the window then opens as new.
pub fn load(data: &Path) -> Option<WindowPlacement> {
    let saved: Saved = store::read(&file(data)).ok()??;
    Some(WindowPlacement {
        position: saved.position,
        content_position: saved.content_position,
        content_size: saved.content_size,
        scale: saved.scale,
        maximized: saved.maximized,
        full_screen: saved.full_screen,
        ..WindowPlacement::default()
    })
}

pub fn save(data: &Path, placement: &WindowPlacement) -> Result<()> {
    let saved = Saved {
        position: placement.position,
        content_position: placement.content_position,
        content_size: placement.content_size,
        scale: placement.scale,
        maximized: placement.maximized,
        full_screen: placement.full_screen,
    };
    store::write(&file(data), &saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_placement_comes_back_and_a_damaged_one_is_ignored() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(load(data.path()), None);
        let placement = WindowPlacement {
            position: (-800, 120),
            content_size: (1600, 1200),
            scale: 2.0,
            full_screen: true,
            ..WindowPlacement::default()
        };
        save(data.path(), &placement).unwrap();
        assert_eq!(load(data.path()), Some(placement));
        std::fs::write(file(data.path()), "{").unwrap();
        assert_eq!(load(data.path()), None);
    }
}
