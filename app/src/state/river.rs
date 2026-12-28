//! A trace from end to end in the Map tab, or the whole project: which box is chosen, and what of the picture is in view.

use sidestack_core::describe::flows as words;
use sidestack_core::map::{Map, Picture};
use sidestack_core::river::{Kind, Passing, River, Stop};

#[derive(Default)]
pub struct RiverPage {
    pub river: River,
    /// By stop, a name that no other one has, and what is written in its box. The name stays when the code changes.
    keys: Vec<String>,
    pub names: Vec<[String; 2]>,
    /// `None` until it was moved or zoomed. Then a function is in the middle, or as much as possible of the whole project
    /// is in view.
    pub zoom: Option<Zoom>,
    /// The box that was clicked, and the one that the pointer is on, by their keys.
    chosen: Option<String>,
    pointed: Option<String>,
}

impl RiverPage {
    /// Shows a function as it is by now. What is gone isn't chosen anymore.
    pub(super) fn take(&mut self, map: &Map, function: usize, is_by_function: bool) {
        self.show(map, map.river(function, &words::short_groups(&map.calls), !is_by_function));
    }

    /// Shows all requests, commands and programs as they are by now, with the parts of `picture` or with files.
    pub(super) fn take_whole(&mut self, map: &Map, picture: Option<&Picture>) {
        self.show(map, map.whole(&words::short_groups(&map.calls), picture));
    }

    fn show(&mut self, map: &Map, river: River) {
        self.names = words::stops(map, &river);
        let has_middle = river.middle.is_some();
        // Without one, a name is only once in the picture.
        let middle = river.middle.map_or(0, |at| river.stops[at].column);
        self.river = river;
        let key = |(stop, name): (&Stop, &[String; 2])| match stop.kind {
            Kind::Others(_) => format!("{}/more", stop.column as isize - middle as isize),
            _ if !has_middle => format!("0/{}", name[0]),
            // The names of functions aren't clear without their file, which is the second line.
            Kind::Function(_) if stop.column == middle => "middle".into(),
            Kind::Function(_) => format!("{}/{}:{}", stop.column.cmp(&middle) as i8, name[1], name[0]),
            _ => format!("{}/{}", stop.column.cmp(&middle) as i8, name[0]),
        };
        let mut keys: Vec<String> = Vec::with_capacity(self.names.len());
        for mut key in self.river.stops.iter().zip(&self.names).map(key) {
            // Such as the same request to two servers.
            while keys.contains(&key) && !key.ends_with('/') {
                key.push('+');
            }
            keys.push(key);
        }
        self.keys = keys;
        self.chosen = self.chosen.take().filter(|key| self.keys.contains(key));
        self.pointed = None;
    }

    pub fn key(&self, stop: usize) -> &str {
        &self.keys[stop]
    }

    fn place(&self, key: &Option<String>) -> Option<usize> {
        let key = key.as_ref()?;
        self.keys.iter().position(|known| known == key)
    }

    pub fn chosen_at(&self) -> Option<usize> {
        self.place(&self.chosen)
    }

    pub fn chosen(&self) -> Option<&Stop> {
        self.chosen_at().map(|at| &self.river.stops[at])
    }

    /// What stands out: all that leads to the box pointed at, or else to the one chosen, and all that it leads to.
    pub fn marked(&self) -> Option<Passing> {
        let at = self.place(&self.pointed).or_else(|| self.chosen_at())?;
        Some(self.river.passing(at))
    }

    /// A second click leaves the box again.
    pub fn choose(&mut self, key: Option<&str>) {
        self.chosen = key.filter(|key| self.chosen.as_deref() != Some(key)).map(str::to_owned);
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

    /// With this point in the middle.
    pub fn around(point: [f32; 2], room: Room) -> Zoom {
        Zoom { scale: 1.0, at: [0, 1].map(|axis| room.window[axis] / 2.0 - point[axis]) }.within(room)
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
        let zoom = Zoom { scale: 1.0, at: [0.0; 2] };
        // The point below the pointer: 100 to the right, 50 down.
        let near = zoom.by(2.0, [100.0, 50.0], room);
        assert_eq!(near, Zoom { scale: 2.0, at: [-100.0, -50.0] });
        assert_eq!(near.moved([500.0, -9000.0], room).at, [0.0, -500.0]);
        // Never smaller than all of it, which is in the middle then.
        let whole = Zoom { scale: 0.5, at: [0.0, 125.0] };
        assert_eq!((near.by(0.01, [0.0; 2], room), Zoom::whole(room)), (whole, whole));
        assert_eq!(zoom.by(100.0, [0.0; 2], room).scale, Room::MOST);
        // One of its points is in the middle, as far as the edge allows.
        assert_eq!(Zoom::around([600.0, 250.0], room).at, [-350.0, 0.0]);
        assert_eq!(Zoom::around([900.0, 250.0], room).at, [-500.0, 0.0]);
    }
}
