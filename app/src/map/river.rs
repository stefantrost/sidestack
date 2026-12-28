//! A trace from end to end, as tools for websites draw where visitors go: where it begins on the left, the function in
//! the middle, and what it does in the end on the right. Each band is a call, or several to the same box. The whole project
//! looks the same, with all requests, commands and programs.

use std::collections::HashMap;

use rune::{Color, Cursor, Drag, El, MagnifyEvent, Phase, Shape, Tx, WheelEvent, canvas, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::river::{Kind, Passing, River, Stop};

use super::{start, trace};
use crate::insights::entries;
use crate::state::{App, InsightsPage, RiverPage, Room, TracePage, Zoom};
use crate::view::{paragraph, section, small};

/// From one column to the next: the least if both ends fit into the window that way, or else what is better to read.
const COLUMN: [f32; 2] = [136.0, 184.0];
/// How much of that is for the bands.
const BANDS: f32 = 0.32;
/// The least height of a box: with a second line if there is enough room, or else only with its name.
const LEAST: [f32; 2] = [36.0, 20.0];
/// The most that a band is wide for each place that it leads to.
const MOST: f32 = 24.0;
/// How much higher than its smallest boxes a column can be at least, so that others can be larger.
const ROOM: f32 = 1.25;
/// Between two boxes, and next to a band that only goes past.
const GAP: f32 = 8.0;
const PAST: f32 = 3.0;
/// Below that, there is no room for a name in a box, and above the other one for a second line.
const NAME: f32 = 13.0;
const TWO: f32 = 30.0;
/// How high the window on the picture can be, and how much of the page it takes at most.
const WINDOW: std::ops::Range<f32> = 220.0..380.0;
const SHARE: f32 = 0.62;
/// How much a click on a button zooms.
const STEP: f32 = 1.5;
/// When it is smaller than this, the smallest boxes have no room for their names.
const READABLE: f32 = NAME / LEAST[1];

/// The picture, and below it what is behind the box that is chosen.
pub fn page(code: &InsightsPage, trace: &TracePage, map: &Map, k: &Kit) -> Vec<El> {
    let about = words::river(&map.calls, &trace.river.river);
    let about = paragraph(&about, k.c.text_base, k).key("map-through-about");
    vec![about, super::in_room(|room| drawing(&trace.river, room, k)), behind(code, trace, map, k)]
}

/// The code of a single function, or a list of all that share the box.
fn behind(code: &InsightsPage, trace: &TracePage, map: &Map, k: &Kit) -> El {
    let page = &trace.river;
    let Some(at) = page.chosen_at().filter(|at| *at > 0 && page.river.stops[*at].function().is_none()) else {
        return col().w_full().key("map-code").children(trace::cards(trace, map, k));
    };
    let stop = &page.river.stops[at];
    let ways = words::ways_of(&stop.kind).into_iter().map(|way| start::way(map, way, k));
    let functions = stop.functions.iter().map(|function| start::called(map, *function, k));
    let list = entries("map-behind", ways.chain(functions).collect(), code, k);
    section(&page.names[at][0], vec![list], k).key("map-behind-box")
}

/// The whole project, and below it what goes through the box that is chosen, if there is one.
pub fn whole(code: &InsightsPage, map: &Map, k: &Kit) -> (El, Option<El>) {
    let page = &code.map.whole;
    let picture = super::in_room(|room| drawing(page, room, k));
    (picture, page.chosen_at().map(|at| through(code, at, map, k)))
}

fn through(code: &InsightsPage, at: usize, map: &Map, k: &Kit) -> El {
    let page = &code.map.whole;
    let (stop, [name, second]) = (&page.river.stops[at], &page.names[at]);
    let title = match stop.kind {
        Kind::Way(_) => second.clone(),
        Kind::Ways(..) => name.clone(),
        _ => format!("{name}: {}", words::share(&page.river, stop)),
    };
    let ways = stop.ways.iter().map(|way| start::way(map, way, k)).collect();
    let ways = section(&title, vec![entries("map-behind", ways, code, k)], k).key("map-behind-box");
    let functions = start::most_called(map, stop.functions.clone(), usize::MAX, k);
    let title = if let Kind::End(_) = stop.kind { "Functions that do it" } else { "Functions on the way" };
    let functions = (!functions.is_empty())
        .then(|| section(title, vec![entries("map-inside", functions, code, k)], k).key("map-inside-box"));
    col().w_full().gap(24.0).child(ways).children(functions)
}

fn drawing(page: &RiverPage, room: f32, k: &Kit) -> El {
    let most = rune::memo::layout_size("tab").map_or(0.0, |[_, height]| height * SHARE).max(WINDOW.end);
    let layout = Layout::new(&page.river, room, WINDOW.start..most);
    let height = layout.size[1].min(most);
    let space = Room { picture: layout.size, window: [room, height] };
    let zoom = page.zoom.unwrap_or_else(|| at_first(&page.river, &layout, space)).within(space);
    let view = View {
        page,
        chosen: page.chosen_at().or(page.river.middle),
        marked: page.marked(),
        layout: &layout,
        zoom,
        window: space.window,
        k,
    };
    let window = el().key("map-river").w_full().h(height).radius(k.radius.md).clip_rounded(k.radius.md);
    let window = window.fill(k.c.text_base.alpha(0.02)).border(1.0, k.c.border_base);
    let window = moving(window, zoom, space);
    let window = window.child(view.bands()).children(view.boxes());
    let has_middle = page.river.middle.is_some();
    let note = small(if has_middle { words::RIVER } else { words::WHOLE }, k);
    let note = col().grow(1.0).min_w(0.0).child(note);
    let below =
        row().w_full().items_center().gap(12.0).child(note).child(buttons(zoom, space, has_middle, k));
    col().w_full().gap(6.0).child(window).child(below)
}

/// A function is in the middle. Of the whole project, everything is in view, or where it begins if that is too small.
fn at_first(river: &River, layout: &Layout, room: Room) -> Zoom {
    let whole = Zoom::whole(room);
    match river.middle.map(|at| layout.boxes[at]) {
        Some([x, y, wide, high]) => Zoom::around([x + wide / 2.0, y + high / 2.0], room),
        None if whole.scale >= READABLE => whole,
        None => Zoom::around([0.0, layout.size[1] / 2.0], room),
    }
}

/// Changes the picture that is shown.
fn change(s: &mut App, change: impl FnOnce(&mut RiverPage)) {
    s.change_map(|page| change(page.river()));
}

/// Two fingers move and zoom the picture, and so do dragging it and the wheel with ⌘.
fn moving(window: El, zoom: Zoom, room: Room) -> El {
    let turn = move |s: &mut App, zoom: Zoom| change(s, |page| page.zoom = Some(zoom));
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
        Phase::Up if drag.dx.abs() + drag.dy.abs() < 4.0 => s.change_map(|page| page.choose(None)),
        Phase::Up => {}
    })
}

fn buttons(zoom: Zoom, room: Room, has_middle: bool, k: &Kit) -> El {
    let middle = room.window.map(|side| side / 2.0);
    let button = |label: &str, key: &str, help: &str, zoom: Option<Zoom>| {
        let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
        let button = button.on_press(move |s: &mut App| change(s, |page| page.zoom = zoom));
        button.build(k).key(key.to_owned()).help(help.to_owned())
    };
    let smaller = button("−", "map-zoom-out", "Zoom out", Some(zoom.by(1.0 / STEP, middle, room)));
    let larger = button("+", "map-zoom-in", "Zoom in", Some(zoom.by(STEP, middle, room)));
    let whole = button("Show all", "map-zoom-all", "All of the picture", Some(Zoom::whole(room)));
    let back = || button("Center", "map-zoom-back", "The function in the middle, as at first", None);
    let buttons = row().key("map-zoom").shrink_by(0.0).gap(4.0).child(smaller).child(larger).child(whole);
    buttons.children(has_middle.then(back))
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
    /// As high as it needs to be, within `heights` if that is possible.
    fn new(river: &River, width: f32, heights: std::ops::Range<f32>) -> Layout {
        let columns: Vec<Vec<usize>> = (0..river.columns)
            .map(|column| (0..river.stops.len()).filter(|at| river.stops[*at].column == column).collect())
            .collect();
        let [each, least, needed] = scale(river, &columns, heights.end);
        let height = needed.max(heights.start);
        // The whole project is made smaller until its height fits, and still is as wide as the window then.
        let larger = if river.middle.is_none() { (height / heights.end).max(1.0) } else { 1.0 };
        let column = column(river.columns, width) * larger;
        let wide = column * (1.0 - BANDS);
        let box_of = |stop: &Stop| [stop.column as f32 * column, 0.0, wide, high(stop, each, least)];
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
        columns.iter().for_each(|column| self.settle(river, column, |_| 0.0));
        for pass in 0..PASSES {
            let goes_back = pass % 2 == 1;
            let count = columns.len();
            for at in 0..count {
                let column = &mut columns[if goes_back { count - 1 - at } else { at }];
                let wants: HashMap<usize, f32> =
                    column.iter().map(|stop| (*stop, self.want(river, *stop, goes_back))).collect();
                column.sort_by(|a, b| wants[a].total_cmp(&wants[b]));
                self.settle(river, column, |stop| wants[&stop]);
            }
        }
    }

    /// The middle of what a box is connected with on one side, by how wide the bands are. Its own when that is nothing.
    fn want(&self, river: &River, stop: usize, is_behind: bool) -> f32 {
        let near = river.beside(stop)[usize::from(is_behind)].iter().map(|at| &river.streams[*at]);
        let near = near.map(|stream| (if is_behind { stream.to } else { stream.from }, stream.count));
        let middle = |at: usize| self.boxes[at][1] + self.boxes[at][3] / 2.0;
        let (sum, all) =
            near.fold((0.0, 0), |(sum, all), (at, count)| (sum + middle(at) * count as f32, all + count));
        if all == 0 { middle(stop) } else { sum / all as f32 }
    }

    /// Puts the boxes of a column below each other, each with its middle as near to where it wants to be as it can.
    fn settle(&mut self, river: &River, column: &[usize], want: impl Fn(usize) -> f32) {
        let mut top = GAP / 2.0;
        for at in column {
            let height = self.boxes[*at][3];
            self.boxes[*at][1] = (want(*at) - height / 2.0).max(top);
            top = self.boxes[*at][1] + height + gap(&river.stops[*at]);
        }
        // Those that are too far down move up again.
        let mut bottom = self.size[1] - GAP / 2.0;
        for (i, at) in column.iter().enumerate().rev() {
            let [_, y, _, height] = &mut self.boxes[*at];
            *y = y.min(bottom - *height);
            bottom = *y - i.checked_sub(1).map_or(0.0, |above| gap(&river.stops[column[above]]));
        }
    }

    /// Bands to as many places are as wide, also where a box is higher than that to have room for its name. They are in
    /// the order of what they lead to. When they would be wider together than the box, they share its height.
    fn connect(&mut self, river: &River, each: f32) {
        for at in 0..river.stops.len() {
            let [before, behind] = river.beside(at);
            for (side, own) in [behind, before].into_iter().enumerate() {
                let mut own = own.to_vec();
                let other = |i: &usize| self.boxes[[river.streams[*i].to, river.streams[*i].from][side]][1];
                own.sort_by(|a, b| other(a).total_cmp(&other(b)));
                let count = |i: &usize| river.streams[*i].count as f32;
                let [_, top, _, height] = self.boxes[at];
                let all = own.iter().map(count).sum::<f32>().max(1.0);
                let each = each.min(height / all);
                let mut y = top + (height - all * each) / 2.0;
                for i in own {
                    self.bands[i][side] = [y, count(&i) * each];
                    y += count(&i) * each;
                }
            }
        }
    }
}

/// How far it is from one column to the next.
fn column(columns: usize, width: f32) -> f32 {
    let [least, good] = COLUMN;
    let whole = width / (columns as f32 - BANDS).max(1.0);
    if whole >= least { whole } else { good }
}

/// How high a box is for each place that it leads to, and at least, so that the fullest column just fits into `most`. Also
/// how high that column is then.
fn scale(river: &River, columns: &[Vec<usize>], most: f32) -> [f32; 3] {
    let needs = |each: f32, least: f32| {
        let of = |column: &Vec<usize>| -> f32 {
            column.iter().map(|at| high(&river.stops[*at], each, least) + gap(&river.stops[*at])).sum()
        };
        columns.iter().map(of).fold(0.0, f32::max) + GAP
    };
    let [two, one] = LEAST;
    let least = if needs(0.0, two) * ROOM <= most { two } else { one };
    let limit = most.max(needs(0.0, least) * ROOM);
    let (mut each, mut above) = (0.0, MOST);
    for _ in 0..20 {
        let middle = (each + above) / 2.0;
        *(if needs(middle, least) <= limit { &mut each } else { &mut above }) = middle;
    }
    [each, least, needs(each, least)]
}

fn high(stop: &Stop, each: f32, least: f32) -> f32 {
    let own = stop.count as f32 * each;
    if stop.kind == Kind::Past { own } else { own.max(least) }
}

fn gap(stop: &Stop) -> f32 {
    if stop.kind == Kind::Past { PAST } else { GAP }
}

struct View<'a> {
    page: &'a RiverPage,
    chosen: Option<usize>,
    marked: Option<Passing>,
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

    /// What to fill, as shares of the whole width: of those on the way through the box that is marked, `marked` are here.
    /// They are in another color, and paler what isn't certain.
    fn layers(&self, marked: Option<f32>, is_sure: bool) -> impl Iterator<Item = (f32, Color)> {
        let c = &self.k.c;
        let layers = match marked {
            None => [None, Some((1.0, c.icon_muted.alpha(0.26)))],
            Some(share) => [
                (share < 1.0).then_some((1.0, c.icon_muted.alpha(0.1))),
                (share > 0.0).then_some((share, c.icon_accent.alpha(0.5))),
            ],
        };
        let pale = if is_sure { 1.0 } else { 0.5 };
        layers.into_iter().flatten().map(move |(share, color)| (share, color.alpha(color.a * pale)))
    }

    fn bands(&self) -> El {
        let streams = self.page.river.streams.iter().zip(&self.layout.bands).enumerate();
        let shape = streams.fold(Shape::new(), |shape, (at, (stream, ends))| {
            let [from, to] = [stream.from, stream.to].map(|at| self.layout.boxes[at]);
            let begin = self.point([from[0] + from[2], ends[0][0]]);
            let end = self.point([to[0], ends[1][0]]);
            // One of many can still be seen.
            let wide = |share: f32| ends.map(|[_, wide]| (wide * share * self.zoom.scale).max(1.0));
            let [top, bottom] = [begin[1].min(end[1]), (begin[1] + wide(1.0)[0]).max(end[1] + wide(1.0)[1])];
            if !self.sees([begin[0], top], [end[0], bottom]) {
                return shape;
            }
            let layers = self.layers(self.marked.as_ref().map(|marked| marked.streams[at]), stream.is_sure);
            layers.fold(shape, |shape, (share, color)| shape.fill(ribbon([begin, end], wide(share)), color))
        });
        let shape = self.past().into_iter().fold(shape, |shape, (points, color)| shape.fill(points, color));
        canvas(shape).key("map-bands").absolute(0.0, 0.0).size(self.window[0], self.window[1])
    }

    /// Where bands go past a column.
    fn past(&self) -> Vec<(Vec<[f32; 2]>, Color)> {
        let river = &self.page.river;
        let past = river.stops.iter().enumerate().filter(|(_, stop)| stop.kind == Kind::Past);
        let band = |(at, _): (usize, &Stop)| {
            let [x, y, wide, high] = self.layout.boxes[at];
            let ([x1, y1], [x2, _]) = (self.point([x, y]), self.point([x + wide, y]));
            let is_sure = river.beside(at)[1].iter().any(|i| river.streams[*i].is_sure);
            let layers = self.layers(self.marked.as_ref().map(|marked| marked.stops[at]), is_sure);
            let layers = layers.map(move |(share, color)| {
                let y2 = y1 + (high * share * self.zoom.scale).max(1.0);
                ([x1, y1], [x2, y2], color)
            });
            let seen = layers.filter(|(from, to, _)| self.sees(*from, *to));
            seen.map(|([x1, y1], [x2, y2], color)| (vec![[x1, y1], [x2, y1], [x2, y2], [x1, y2]], color))
        };
        past.flat_map(band).collect()
    }

    /// Whether something between these corners is in view.
    fn sees(&self, from: [f32; 2], to: [f32; 2]) -> bool {
        [0, 1].iter().all(|axis| from[*axis] < self.window[*axis] && to[*axis] > 0.0)
    }

    /// Only those that are in view.
    fn boxes(&self) -> Vec<El> {
        let stops = self.page.river.stops.iter().zip(&self.layout.boxes).enumerate();
        let boxes = stops.filter(|(_, (stop, _))| stop.kind != Kind::Past);
        let boxes = boxes.filter_map(|(at, (stop, [x, y, wide, high]))| {
            let place = self.point([*x, *y]);
            let size = [wide * self.zoom.scale, high * self.zoom.scale];
            let end = [place[0] + size[0], place[1] + size[1]];
            self.sees(place, end).then(|| self.stop(at, stop, place, size))
        });
        boxes.collect()
    }

    fn stop(&self, at: usize, stop: &Stop, [x, y]: [f32; 2], [wide, high]: [f32; 2]) -> El {
        let k = self.k;
        let (key, names) = (self.page.key(at).to_owned(), &self.page.names[at]);
        let is_middle = self.page.river.middle == Some(at);
        let color = if is_middle { k.c.icon_accent } else { color(&stop.kind, k) };
        let border = if self.chosen == Some(at) { k.c.icon_accent } else { color.alpha(0.35) };
        let face = el().key(format!("map-stop-{key}")).absolute(x, y).size(wide, high);
        let round = k.radius.sm.min(high / 3.0);
        let face = face.radius(round).clip_rounded(round).fill(k.c.bg_base).border(1.0, border);
        let face = face.hover_border(k.c.border_strong).cursor(Cursor::Pointer).role("button");
        let help = names.iter().filter(|line| !line.is_empty()).cloned().collect::<Vec<_>>().join("\n");
        let face = face.label(names[0].clone()).help(help);
        let (choose, point) = (key.clone(), key);
        let face = face.on_press(move |s: &mut App| s.change_map(|page| page.choose(Some(&choose))));
        let face = face.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
            change(s, |page| page.point(&point, is_on));
        });
        let filled = el().absolute(0.0, 0.0).size(wide, high).fill(color.alpha(0.12));
        let face = face.child(filled).children(self.name(stop, names, [wide, high]));
        let is_beside = self.marked.as_ref().is_some_and(|marked| marked.stops[at] == 0.0);
        if is_beside { face.dim(0.4) } else { face }
    }

    /// As much as there is room for. The words are as large as elsewhere, so a small box has its name once it is larger.
    fn name(&self, stop: &Stop, [name, second]: &[String; 2], [wide, high]: [f32; 2]) -> Option<El> {
        let k = self.k;
        let line = |words: &str, color: Color| {
            let line = text(words.to_owned()).font(k.ty.small).color(color);
            // Of a path, the end tells more.
            if words.contains('/') && !words.contains(' ') { line.truncate_head() } else { line.truncate() }
        };
        let second = (high >= TWO && !second.is_empty()).then(|| line(second, k.c.text_muted).max_w_full());
        // With a single line, how many pass there is behind the name.
        let is_counted = self.page.river.middle.is_none() && !matches!(stop.kind, Kind::Way(_));
        let count = (is_counted && second.is_none() && wide >= 80.0)
            .then(|| line(&stop.count.to_string(), k.c.text_muted).shrink_by(0.0));
        let name = col().grow(1.0).min_w(0.0).child(line(name, k.c.text_base).max_w_full());
        let first = row().w_full().gap(6.0).child(name).children(count);
        let names = col().absolute(0.0, 0.0).size(wide, high).px(6.0).justify_center().child(first);
        (high >= NAME && wide >= 40.0).then(|| names.children(second))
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
    // A thick one would fold over itself where it bends. So neither side goes back, or past a box.
    let forward = |side: usize| {
        sides.iter().map(move |both| both[side]).scan(x1, move |last, [x, y]| {
            *last = x.clamp(*last, x2);
            Some([*last, y])
        })
    };
    let below: Vec<[f32; 2]> = forward(1).collect();
    forward(0).chain(below.into_iter().rev()).collect()
}

/// Where it begins and what happens outside of the code stands out, and the latter more when it changes something.
fn color(kind: &Kind, k: &Kit) -> Color {
    match kind {
        Kind::Way(_) | Kind::Ways(..) => k.c.icon_accent,
        Kind::End(end) if end.is_change() => k.c.warning.icon,
        Kind::End(_) => k.c.success.icon,
        Kind::Function(_) | Kind::File(_) | Kind::Part(_) | Kind::Others(_) | Kind::Past => k.c.text_muted,
    }
}

#[cfg(test)]
mod tests {
    use sidestack_core::river::{End, Set, Stream};

    use super::*;

    /// 20 commands lead to the function, one of them over a file of its own, and it changes two tables.
    fn river() -> River {
        let stop =
            |column, kind, count| Stop { column, kind, functions: Vec::new(), count, ways: Set::default() };
        let stream = |from, to, count| Stream { from, to, count, is_sure: true, ways: Set::default() };
        let table = |name: &str| Kind::End(End::Changes(name.into()));
        River::new(
            Some(0),
            vec![
                stop(2, Kind::Function(0), 20),
                stop(0, Kind::Ways("shop".into(), Vec::new()), 20),
                stop(0, Kind::Way(0), 1),
                stop(1, Kind::File(0), 1),
                stop(1, Kind::Past, 20),
                stop(3, table("a"), 1),
                stop(3, table("b"), 1),
            ],
            vec![
                stream(1, 4, 20),
                stream(4, 0, 20),
                stream(2, 3, 1),
                stream(3, 0, 1),
                stream(0, 5, 1),
                stream(0, 6, 1),
            ],
        )
    }

    #[test]
    fn bands_are_as_wide_as_what_they_lead_to_and_boxes_never_overlap() {
        for most in [60.0, 240.0, 2000.0] {
            let (river, layout) = (river(), Layout::new(&river(), 900.0, 40.0..most));
            assert!((layout.size[0] - 900.0).abs() < 0.1 && (most == 60.0 || layout.size[1] <= most));
            for (at, [_, y, _, high]) in layout.boxes.iter().enumerate() {
                assert!(*y >= 0.0 && y + high <= layout.size[1], "{:?} in {:?}", layout.boxes, layout.size);
                let is_apart = |[_, other, _, below]: [f32; 4]| other >= y + high || other + below <= *y;
                let same = (0..at).filter(|other| river.stops[*other].column == river.stops[at].column);
                assert!(same.into_iter().all(|other| is_apart(layout.boxes[other])), "{:?}", layout.boxes);
            }
        }
        let layout = Layout::new(&river(), 900.0, 40.0..400.0);
        let wide = |stream: usize, side: usize| layout.bands[stream][side][1];
        // Also out of a box that is higher than that, to have room for its name.
        assert!((wide(0, 0) / wide(2, 0) - 20.0).abs() < 0.1 && layout.boxes[2][3] == LEAST[0]);
        assert!((wide(4, 1) - wide(2, 1)).abs() < 0.1);
        for (stream, sides) in river().streams.iter().zip(&layout.bands) {
            for (at, [y, wide]) in [stream.from, stream.to].into_iter().zip(sides) {
                let [_, top, _, high] = layout.boxes[at];
                assert!(*y >= top - 0.1 && y + wide <= top + high + 0.1);
            }
        }
    }

    #[test]
    fn the_whole_project_fills_its_window_when_all_of_it_is_in_view() {
        let River { stops, streams, .. } = river();
        let whole = River::new(None, stops, streams);
        // Too high for the window: it is as much wider, and smaller at first.
        let layout = Layout::new(&whole, 900.0, 40.0..60.0);
        let room = Room { picture: layout.size, window: [900.0, 60.0] };
        let zoom = at_first(&whole, &layout, room);
        assert!(layout.size[1] > 60.0 && (READABLE..1.0).contains(&zoom.scale), "{zoom:?}");
        assert!((layout.size[0] * zoom.scale - 900.0).abs() < 0.1);
        // If the names would be gone then, it begins on the left, as large as usual.
        let layout = Layout::new(&whole, 900.0, 30.0..40.0);
        let zoom = at_first(&whole, &layout, Room { picture: layout.size, window: [900.0, 40.0] });
        assert_eq!((zoom.scale, zoom.at[0]), (1.0, 0.0));
    }

    #[test]
    fn a_ribbon_is_as_thick_where_it_is_steep() {
        let points = ribbon([[0.0, 0.0], [50.0, 400.0]], [10.0, 10.0]);
        let thick = |at: usize| {
            let ([x1, y1], [x2, y2]) = (points[at], points[points.len() - 1 - at]);
            (x1 - x2).hypot(y1 - y2)
        };
        assert!((8..points.len() / 2 - 8).all(|at| (thick(at) - 10.0).abs() < 0.1));
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01;
        assert!(near(points[0], [0.0, 0.0]) && near(points[points.len() - 1], [0.0, 10.0]));
        // One that is thicker than there is room doesn't fold over itself.
        let points = ribbon([[0.0, 0.0], [50.0, 400.0]], [90.0, 90.0]);
        let (above, below) = points.split_at(points.len() / 2);
        assert!(above.is_sorted_by(|a, b| a[0] <= b[0]) && below.is_sorted_by(|a, b| a[0] >= b[0]));
        assert!(points.iter().all(|[x, _]| (0.0..=50.0).contains(x)));
    }
}
