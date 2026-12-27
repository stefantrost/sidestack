//! All requests, commands and programs in one picture, as tools for websites draw where visitors go. Each column is a
//! step further into the code. A box is as high and a band as wide as there are ways that go there.

use std::collections::HashMap;

use rune::{Color, Cursor, Drag, El, MagnifyEvent, Phase, Shape, Tx, WheelEvent, canvas, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::river::{Kind, River, Stop, Stream, Ways};

use super::start;
use crate::insights::entries;
use crate::state::{App, InsightsPage, RiverPage, Room, Zoom};
use crate::view::{section, small};

/// The least from one column to the next, and how much of that is for the bands.
const COLUMN: f32 = 176.0;
const BANDS: f32 = 0.36;
/// The least height of a box, the most for each way through it, and the room between two.
const LEAST: f32 = 20.0;
/// Where it all begins, the names are longer and need two lines.
const START: f32 = 32.0;
const MOST: f32 = 28.0;
const GAP: f32 = 8.0;
/// Below that, there is no room for a name in a box, and above the other one for a second line.
const NAME: f32 = 13.0;
const TWO: f32 = 28.0;
/// How high the window on the picture is at least, and what else is on the page.
const WINDOW: f32 = 420.0;
const AROUND: f32 = 268.0;
/// How much a click on a button zooms.
const STEP: f32 = 1.5;

/// The picture, and below it what passes the box that is chosen.
pub fn page(code: &InsightsPage, map: &Map, k: &Kit) -> Vec<El> {
    let page = &code.map.river;
    let drawn = super::in_room(|room| drawing(page, room, k));
    let through = page.chosen().map(|stop| {
        let ways = stop.ways.iter().map(|at| start::way(map, *at, k)).collect();
        let list = entries("map-through", ways, code, k);
        section(&words::stop(stop), vec![small(&words::passes(&page.river, stop), k), list], k)
            .key("map-passing")
    });
    [Some(drawn), through].into_iter().flatten().collect()
}

fn drawing(page: &RiverPage, room: f32, k: &Kit) -> El {
    // The page is as high as the window lets it be.
    let height = rune::memo::layout_size("tab").map_or(WINDOW, |[_, height]| (height - AROUND).max(WINDOW));
    let layout = Layout::new(&page.river, [room, height]);
    let space = Room { picture: layout.size, window: [room, height] };
    let zoom = page.zoom.within(space);
    let view = View { page, layout: &layout, zoom, window: space.window, k };
    let window = el().key("map-river").w_full().h(height).radius(k.radius.md).clip_rounded(k.radius.md);
    let window = window.fill(k.c.text_base.alpha(0.02)).border(1.0, k.c.border_base);
    let window = moving(window, zoom, space);
    let window = window.child(view.bands()).children(view.boxes());
    let note = "Zoom with a pinch, or with ⌘ and the wheel. Move with two fingers or by dragging.";
    let note = row().grow(1.0).min_w(0.0).child(small(note, k));
    let below = row().w_full().items_center().gap(12.0).child(note).child(buttons(space, k));
    col().w_full().gap(6.0).child(window).child(below)
}

/// Two fingers move and zoom the picture, and so do dragging it and the wheel with ⌘.
fn moving(window: El, zoom: Zoom, room: Room) -> El {
    let turn = move |s: &mut App, zoom: Zoom| s.change_map(|page| page.river.zoom = zoom);
    let window = window.on_magnify(move |s: &mut App, e: MagnifyEvent, _: &mut Tx| {
        turn(s, zoom.by(1.0 + e.delta, [e.x, e.y], room));
        true
    });
    let window = window.on_wheel(move |s: &mut App, e: WheelEvent, _: &mut Tx| {
        let now = match e.mods.cmd {
            true => zoom.by((e.dy / 200.0).exp(), [e.x, e.y], room),
            false => zoom.moved([e.dx, e.dy], room),
        };
        turn(s, now);
        // At its edge, the page scrolls on.
        now != zoom
    });
    window.on_drag(move |s: &mut App, drag: &mut Drag, _: &mut Tx| match drag.phase {
        Phase::Down => drag.data_xy = zoom.at,
        Phase::Move => turn(s, Zoom { at: drag.data_xy, ..zoom }.moved([drag.dx, drag.dy], room)),
        // A click next to all boxes.
        Phase::Up if drag.dx.abs() + drag.dy.abs() < 4.0 => s.change_map(|page| page.river.chosen = None),
        Phase::Up => {}
    })
}

fn buttons(room: Room, k: &Kit) -> El {
    let middle = room.window.map(|side| side / 2.0);
    let button = |label: &str, key: &str, change: Box<dyn Fn(Zoom) -> Zoom>| {
        let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
        let button = button.on_press(move |s: &mut App| {
            s.change_map(|page| page.river.zoom = change(page.river.zoom.within(room)));
        });
        button.build(k).key(key.to_owned())
    };
    let larger = button("+", "map-zoom-in", Box::new(move |zoom| zoom.by(STEP, middle, room)));
    let smaller = button("−", "map-zoom-out", Box::new(move |zoom| zoom.by(1.0 / STEP, middle, room)));
    let whole = button("Show all", "map-zoom-all", Box::new(move |_| Zoom::whole(room)));
    let buttons = row().key("map-zoom").shrink_by(0.0).gap(4.0);
    buttons.child(smaller.help("Zoom out")).child(larger.help("Zoom in")).child(whole)
}

/// Where everything is before it is zoomed.
struct Layout {
    size: [f32; 2],
    /// By stop, its corner and its size.
    boxes: Vec<[f32; 4]>,
    /// By stream, where it leaves a box and where it comes in: how far down, and how wide it is there.
    bands: Vec<[[f32; 2]; 2]>,
}

impl Layout {
    fn new(river: &River, [width, height]: [f32; 2]) -> Layout {
        let column = (width / (river.columns as f32 - BANDS).max(1.0)).max(COLUMN);
        let wide = column * (1.0 - BANDS);
        let columns: Vec<Vec<usize>> = (0..river.columns)
            .map(|column| (0..river.stops.len()).filter(|at| river.stops[*at].column == column).collect())
            .collect();
        let most = columns.iter().map(Vec::len).max().unwrap_or(0) as f32;
        let height = height.max(most * (LEAST + GAP) + GAP);
        let each = each(river, &columns, height);
        let box_of = |stop: &Stop| [stop.column as f32 * column, 0.0, wide, height_of(stop, each)];
        let boxes = river.stops.iter().map(box_of).collect();
        let size = [column * river.columns as f32 - column * BANDS, height];
        let mut layout = Layout { size, boxes, bands: vec![[[0.0; 2]; 2]; river.streams.len()] };
        layout.place(river, columns);
        layout.connect(river, each);
        layout
    }

    /// Orders the boxes of each column so that few bands cross, and puts them next to where these come from.
    fn place(&mut self, river: &River, mut columns: Vec<Vec<usize>>) {
        const PASSES: usize = 6;
        columns.iter().for_each(|column| self.settle(column, |_| 0.0));
        for pass in 0..PASSES {
            let goes_back = pass % 2 == 1;
            let count = columns.len();
            for at in 0..count {
                let column = &mut columns[if goes_back { count - 1 - at } else { at }];
                let wants: HashMap<usize, f32> =
                    column.iter().map(|stop| (*stop, self.want(river, *stop, goes_back))).collect();
                column.sort_by(|a, b| wants[a].total_cmp(&wants[b]));
                self.settle(column, |stop| wants[&stop]);
            }
        }
    }

    /// The middle of what a box is connected with on one side, by how many go there. Its own when that is nothing.
    fn want(&self, river: &River, stop: usize, is_behind: bool) -> f32 {
        let near = river.streams.iter().filter_map(|stream| match is_behind {
            true => (stream.from == stop).then_some((stream.to, stream.ways.len())),
            false => (stream.to == stop).then_some((stream.from, stream.ways.len())),
        });
        let middle = |at: usize| self.boxes[at][1] + self.boxes[at][3] / 2.0;
        let (sum, all) =
            near.fold((0.0, 0), |(sum, all), (at, ways)| (sum + middle(at) * ways as f32, all + ways));
        if all == 0 { middle(stop) } else { sum / all as f32 }
    }

    /// Puts the boxes of a column below each other, each with its middle as near to where it wants to be as it can.
    fn settle(&mut self, column: &[usize], want: impl Fn(usize) -> f32) {
        let mut top = GAP / 2.0;
        for at in column {
            let height = self.boxes[*at][3];
            self.boxes[*at][1] = (want(*at) - height / 2.0).max(top);
            top = self.boxes[*at][1] + height + GAP;
        }
        // Those that are too far down move up again.
        let mut bottom = self.size[1] - GAP / 2.0;
        for at in column.iter().rev() {
            let [_, y, _, height] = &mut self.boxes[*at];
            *y = y.min(bottom - *height);
            bottom = *y - GAP;
        }
    }

    /// All bands are as wide for the same number of ways, also where a box is higher than that to have room for its name.
    /// They are in the order of what they lead to. One way can lead to several boxes: then they share the height.
    fn connect(&mut self, river: &River, each: f32) {
        for (side, end) in [(0, 1), (1, 0)] {
            for at in 0..river.stops.len() {
                let ends = |stream: &Stream| [stream.from, stream.to];
                let own = river.streams.iter().enumerate().filter(|(_, stream)| ends(stream)[side] == at);
                let mut own: Vec<usize> = own.map(|(i, _)| i).collect();
                let other = |i: &usize| self.boxes[ends(&river.streams[*i])[end]][1];
                own.sort_by(|a, b| other(a).total_cmp(&other(b)));
                let ways = |i: &usize| river.streams[*i].ways.len() as f32;
                let [_, top, _, height] = self.boxes[at];
                let all = own.iter().map(ways).sum::<f32>().max(1.0);
                let each = each.min(height / all);
                let mut y = top + (height - all * each) / 2.0;
                for i in own {
                    self.bands[i][side] = [y, ways(&i) * each];
                    y += ways(&i) * each;
                }
            }
        }
    }
}

fn height_of(stop: &Stop, each: f32) -> f32 {
    let least = if matches!(stop.kind, Kind::Start(_)) { START } else { LEAST };
    (stop.ways.len() as f32 * each).max(least)
}

/// How high a box is for each way through it, so that the fullest column just fits.
fn each(river: &River, columns: &[Vec<usize>], height: f32) -> f32 {
    let fits = |each: f32| {
        columns.iter().all(|column| {
            let boxes = column.iter().map(|at| height_of(&river.stops[*at], each) + GAP);
            boxes.sum::<f32>() <= height
        })
    };
    let (mut least, mut most) = (0.0, MOST);
    for _ in 0..20 {
        let middle = (least + most) / 2.0;
        *(if fits(middle) { &mut least } else { &mut most }) = middle;
    }
    least
}

struct View<'a> {
    page: &'a RiverPage,
    layout: &'a Layout,
    zoom: Zoom,
    window: [f32; 2],
    k: &'a Kit,
}

impl View<'_> {
    fn point(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let Zoom { scale, at } = self.zoom;
        [x * scale + at[0], y * scale + at[1]]
    }

    fn marked(&self) -> Option<&Ways> {
        self.page.marked().map(|stop| &stop.ways)
    }

    /// Those that pass the box that is marked are in another color, and as wide as there are of them.
    fn bands(&self) -> El {
        let marked = self.marked();
        let plain = self.k.c.icon_muted.alpha(if marked.is_some() { 0.1 } else { 0.22 });
        let streams = self.page.river.streams.iter().zip(&self.layout.bands);
        let shape = streams.fold(Shape::new(), |shape, (stream, band)| {
            let shape = self.band(shape, stream, *band, 1.0, plain);
            match marked.map_or(0.0, |ways| share(&stream.ways, ways)) {
                0.0 => shape,
                share => self.band(shape, stream, *band, share, self.k.c.icon_accent.alpha(0.45)),
            }
        });
        canvas(shape).key("map-bands").absolute(0.0, 0.0).size(self.window[0], self.window[1])
    }

    /// Adds a band, or the upper part of it.
    fn band(&self, shape: Shape, stream: &Stream, ends: [[f32; 2]; 2], share: f32, color: Color) -> Shape {
        let [from, to] = [stream.from, stream.to].map(|at| self.layout.boxes[at]);
        let begin = self.point([from[0] + from[2], ends[0][0]]);
        let end = self.point([to[0], ends[1][0]]);
        // One of many can still be seen.
        let wide = ends.map(|[_, wide]| (wide * share * self.zoom.scale).max(1.0));
        shape.fill(ribbon([begin, end], wide), color)
    }

    /// Only those that are in view.
    fn boxes(&self) -> Vec<El> {
        let stops = self.page.river.stops.iter().zip(&self.layout.boxes);
        let boxes = stops.filter_map(|(stop, [x, y, wide, high])| {
            let place = self.point([*x, *y]);
            let size = [wide * self.zoom.scale, high * self.zoom.scale];
            let is_seen = [0, 1]
                .iter()
                .all(|axis| place[*axis] < self.window[*axis] && place[*axis] + size[*axis] > 0.0);
            is_seen.then(|| self.stop(stop, place, size))
        });
        boxes.collect()
    }

    fn stop(&self, stop: &Stop, [x, y]: [f32; 2], [wide, high]: [f32; 2]) -> El {
        let k = self.k;
        let key = stop.key();
        let color = color(stop, k);
        let share = self.marked().map(|ways| share(&stop.ways, ways));
        let is_chosen = self.page.chosen.as_deref() == Some(&*key);
        let border = if is_chosen { k.c.icon_accent } else { color.alpha(0.35) };
        let face = el().key(format!("map-stop-{key}")).absolute(x, y).size(wide, high);
        let round = k.radius.sm.min(high / 3.0);
        let face = face.radius(round).clip_rounded(round).fill(k.c.bg_base).border(1.0, border);
        let face = face.hover_border(k.c.border_strong).cursor(Cursor::Pointer).role("button");
        let face = face.label(words::stop(stop)).help(words::stop_help(&self.page.river, stop));
        let (choose, point) = (key.clone(), key);
        let face = face.on_press(move |s: &mut App| s.change_map(|page| page.river.choose(&choose)));
        let face = face.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
            s.change_map(|page| page.river.point(&point, is_on));
        });
        let filled = el().absolute(0.0, 0.0).size(wide, high).fill(color.alpha(0.12));
        let passing = share
            .map(|share| el().absolute(0.0, 0.0).size(wide, high * share).fill(k.c.icon_accent.alpha(0.3)));
        let face = face.child(filled).children(passing).children(self.name(stop, [wide, high]));
        if share == Some(0.0) { face.dim(0.4) } else { face }
    }

    /// As much as there is room for. The words are as large as elsewhere, so a small box has its name once it is larger.
    fn name(&self, stop: &Stop, [wide, high]: [f32; 2]) -> Option<El> {
        let k = self.k;
        let name = text(words::stop(stop)).font(k.ty.small).color(k.c.text_base);
        let name = if stop.name.contains('/') { name.truncate_head() } else { name.truncate() };
        let ways = text(stop.ways.len().to_string()).font(k.ty.small).color(k.c.text_muted).single_line();
        let (name, ways) = (name.min_w(0.0), ways.shrink_by(0.0));
        let place = if high >= TWO {
            col().py(2.0).child(name.max_w_full()).child(ways)
        } else {
            row().items_center().justify_between().gap(6.0).child(name).child(ways)
        };
        let place = place.absolute(0.0, 0.0).size(wide, high.min(TWO * 2.0)).px(6.0);
        (high >= NAME && wide >= 40.0).then_some(place)
    }
}

/// Around a curve from one box to the next, whose upper ends these are. It is as thick where it is steep: with the same
/// curve once above and once below, it would be thinner there than a point.
fn ribbon([[x1, y1], [x2, y2]]: [[f32; 2]; 2], [wide1, wide2]: [f32; 2]) -> Vec<[f32; 2]> {
    const POINTS: usize = 24;
    let [y1, y2] = [y1 + wide1 / 2.0, y2 + wide2 / 2.0];
    let [across, down] = [x2 - x1, y2 - y1];
    let point = |at: usize| {
        let t = at as f32 / POINTS as f32;
        let back = 1.0 - t;
        // It begins and ends level.
        let risen = t * t * (3.0 - 2.0 * t);
        let [x, y] = [x1 + across * (1.5 * t * back + t * t * t), y1 + down * risen];
        let way = [1.5 * across * (back * back + t * t), 6.0 * t * back * down];
        let half = (wide1 + (wide2 - wide1) * risen) / 2.0 / way[0].hypot(way[1]).max(0.001);
        let aside = [way[1] * half, way[0] * half];
        [[x + aside[0], y - aside[1]], [x - aside[0], y + aside[1]]]
    };
    let sides: Vec<[[f32; 2]; 2]> = (0..=POINTS).map(point).collect();
    sides.iter().map(|side| side[0]).chain(sides.iter().rev().map(|side| side[1])).collect()
}

/// What happens outside of the code stands out when it changes something.
fn color(stop: &Stop, k: &Kit) -> Color {
    match stop.kind {
        Kind::Start(_) => k.c.icon_accent,
        Kind::End(end) if end.is_change() => k.c.warning.icon,
        Kind::End(_) => k.c.success.icon,
        Kind::Part(_) | Kind::Others => k.c.text_muted,
    }
}

/// How many of `all` are among `some`, out of 1.
fn share(all: &Ways, some: &Ways) -> f32 {
    all.intersection(some).count() as f32 / all.len().max(1) as f32
}

#[cfg(test)]
mod tests {
    use sidestack_core::river::{End, Kind};

    use super::*;

    /// 40 go to a and 2 to b, and all in a change something.
    fn river() -> River {
        let stop = |column, kind, ways: std::ops::Range<usize>| {
            let (ways, things) = (ways.collect(), Default::default());
            Stop { column, kind, name: "x".into(), ways, things }
        };
        let stream = |from, to, ways: std::ops::Range<usize>| Stream { from, to, ways: ways.collect() };
        River {
            stops: vec![
                stop(0, Kind::Start("all".into()), 0..42),
                stop(1, Kind::Part("b".into()), 0..2),
                stop(1, Kind::Part("a".into()), 2..42),
                stop(2, Kind::End(End::Changes), 2..42),
                stop(2, Kind::Part("c".into()), 2..42),
            ],
            streams: vec![stream(0, 1, 0..2), stream(0, 2, 2..42), stream(2, 3, 2..42), stream(2, 4, 2..42)],
            ways: (0..42).collect(),
            columns: 3,
        }
    }

    #[test]
    fn bands_are_as_wide_as_there_are_ways_and_boxes_never_overlap() {
        for height in [420.0, 60.0, 2000.0] {
            let layout = Layout::new(&river(), [900.0, height]);
            assert!((layout.size[0] - 900.0).abs() < 0.1 && layout.size[1] >= height);
            let [_, y, _, high] = layout.boxes[1];
            let [_, next, _, _] = layout.boxes[2];
            assert!(y >= 0.0 && next >= y + high || next < y, "{:?}", layout.boxes);
            let inside = |[_, y, _, high]: [f32; 4]| y >= 0.0 && y + high <= layout.size[1];
            assert!(layout.boxes.iter().all(|one| inside(*one)), "{:?} in {:?}", layout.boxes, layout.size);
        }
        let layout = Layout::new(&river(), [900.0, 420.0]);
        let wide = |stream: usize, side: usize| layout.bands[stream][side][1];
        // Also into a box that is higher than that, to have room for its name.
        assert!((wide(1, 0) / wide(0, 0) - 20.0).abs() < 0.1 && layout.boxes[1][3] == LEAST);
        assert!((wide(0, 1) - wide(0, 0)).abs() < 0.1);
        // The same 40 lead to two boxes, and share the height of the one before.
        assert!((wide(2, 0) + wide(3, 0) - layout.boxes[2][3]).abs() < 0.1);
        for (stream, sides) in river().streams.iter().zip(&layout.bands) {
            for (at, [y, wide]) in [stream.from, stream.to].into_iter().zip(sides) {
                let [_, top, _, high] = layout.boxes[at];
                assert!(*y >= top - 0.1 && y + wide <= top + high + 0.1);
            }
        }
    }

    #[test]
    fn a_ribbon_is_as_thick_where_it_is_steep() {
        let points = ribbon([[0.0, 0.0], [50.0, 400.0]], [10.0, 10.0]);
        let thick = |at: usize| {
            let ([x1, y1], [x2, y2]) = (points[at], points[points.len() - 1 - at]);
            (x1 - x2).hypot(y1 - y2)
        };
        assert!((0..points.len() / 2).all(|at| (thick(at) - 10.0).abs() < 0.1));
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01;
        assert!(near(points[0], [0.0, 0.0]) && near(points[points.len() - 1], [0.0, 10.0]));
    }
}
