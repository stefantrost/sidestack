//! All flows together in the Map tab: which box is chosen, and what of the picture is in view.

use sidestack_core::river::{River, Stop};

#[derive(Default)]
pub struct RiverPage {
    pub river: River,
    pub zoom: Zoom,
    /// The box that was clicked, and the one that the pointer is on, by their keys.
    pub chosen: Option<String>,
    pub pointed: Option<String>,
}

impl RiverPage {
    /// Shows the same in the code as it is by now. What is gone isn't chosen anymore.
    pub(super) fn take(&mut self, river: River) {
        self.river = river;
        self.chosen = self.chosen.take().filter(|key| self.stop(key).is_some());
        self.pointed = None;
    }

    fn stop(&self, key: &str) -> Option<&Stop> {
        self.river.stops.iter().find(|stop| stop.key() == key)
    }

    pub fn chosen(&self) -> Option<&Stop> {
        self.stop(self.chosen.as_ref()?)
    }

    /// The box whose ways stand out: the one pointed at, or else the one chosen.
    pub fn marked(&self) -> Option<&Stop> {
        self.pointed.as_ref().and_then(|key| self.stop(key)).or_else(|| self.chosen())
    }

    /// A second click leaves the box again.
    pub fn choose(&mut self, key: &str) {
        self.chosen = (self.chosen.as_deref() != Some(key)).then(|| key.to_owned());
    }

    pub fn point(&mut self, key: &str, is_on: bool) {
        // Another one may have come first.
        if is_on || self.pointed.as_deref() == Some(key) {
            self.pointed = is_on.then(|| key.to_owned());
        }
    }
}

/// How large a picture is drawn, and where its top left corner is in the window on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    pub scale: f32,
    pub at: [f32; 2],
}

/// The size of a picture at first, and of the window on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub picture: [f32; 2],
    pub window: [f32; 2],
}

impl Default for Zoom {
    fn default() -> Zoom {
        Zoom { scale: 1.0, at: [0.0; 2] }
    }
}

impl Room {
    const MOST: f32 = 12.0;

    /// Small enough to see all of the picture.
    fn least(&self) -> f32 {
        let [x, y] = [0, 1].map(|axis| self.window[axis] / self.picture[axis].max(1.0));
        x.min(y).min(1.0)
    }
}

impl Zoom {
    /// All of the picture.
    pub fn whole(room: Room) -> Zoom {
        Zoom { scale: room.least(), at: [0.0; 2] }.within(room)
    }

    /// So many times as large, while the point below `anchor` stays where it is.
    pub fn by(self, times: f32, anchor: [f32; 2], room: Room) -> Zoom {
        let scale = (self.scale * times).clamp(room.least(), Room::MOST);
        let times = scale / self.scale;
        let at = [0, 1].map(|axis| anchor[axis] - (anchor[axis] - self.at[axis]) * times);
        Zoom { scale, at }.within(room)
    }

    pub fn moved(self, [x, y]: [f32; 2], room: Room) -> Zoom {
        Zoom { at: [self.at[0] + x, self.at[1] + y], ..self }.within(room)
    }

    /// Without empty room on one side while there is more to see on the other. What fits is in the middle.
    pub fn within(self, Room { picture, window }: Room) -> Zoom {
        let at = [0, 1].map(|axis| {
            let left = window[axis] - picture[axis] * self.scale;
            if left >= 0.0 { left / 2.0 } else { self.at[axis].clamp(left, 0.0) }
        });
        Zoom { at, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_grows_around_the_pointer_and_stays_in_its_window() {
        let room = Room { picture: [1000.0, 500.0], window: [500.0, 500.0] };
        let zoom = Zoom::default();
        // The point below the pointer: 100 to the right, 50 down.
        let near = zoom.by(2.0, [100.0, 50.0], room);
        assert_eq!(near, Zoom { scale: 2.0, at: [-100.0, -50.0] });
        assert_eq!(near.moved([500.0, -9000.0], room).at, [0.0, -500.0]);
        // Never smaller than all of it, which is in the middle then.
        let whole = Zoom { scale: 0.5, at: [0.0, 125.0] };
        assert_eq!((near.by(0.01, [0.0; 2], room), Zoom::whole(room)), (whole, whole));
        assert_eq!(zoom.by(100.0, [0.0; 2], room).scale, Room::MOST);
    }
}
