//! A flow as a drawing: a lane for each part of the code, and the steps from top to bottom, each in the lane of the
//! part it visits. What a step does outside of the code is in the last lane, or at the end of its card when there is no
//! room for that lane.

use std::ops::Range;

use rune::{Cursor, El, Path, Shape, Tx, canvas, col, el, row, text};
use rune_kit::Kit;
use sidestack_core::calls::Step;
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::trace::LinkKind;

use super::sheet::stroke;
use crate::state::{App, FlowPage};

/// How wide a lane can be.
const LANE: Range<f32> = 150.0..300.0;
/// Between two lanes, and between two steps.
const GAP: [f32; 2] = [18.0, 14.0];
/// The names of the lanes.
const HEAD: f32 = 34.0;
/// Inside of a card.
const PADDING: [f32; 2] = [10.0, 7.0];
/// How round a line turns.
const TURN: f32 = 8.0;
/// So many lines tell what a function does, and what happens outside of the code.
const LINES: [usize; 2] = [2, 7];

/// Draws the first steps, as many as are `shown`.
pub fn drawing(flow: &FlowPage, map: &Map, shown: usize, room: f32, k: &Kit) -> El {
    let steps = &flow.flow.steps[..shown.min(flow.flow.steps.len())];
    let outside: Vec<String> =
        steps.iter().map(|step| words::effects(&words::done(map, step)).join("\n")).collect();
    let (parts, gap) = (flow.picture.parts.len(), k.text_size(GAP[0]));
    let wide = |lanes: usize| room / lanes as f32 - gap;
    let is_apart =
        outside.iter().any(|words| !words.is_empty()) && wide(parts + 1) >= k.text_size(LANE.start);
    let lanes = parts + usize::from(is_apart);
    let lane = wide(lanes).clamp(k.text_size(LANE.start), k.text_size(LANE.end));
    let mut lanes =
        Lanes { flow, map, k, lane, lanes, parts, cards: Vec::new(), height: k.text_size(GAP[1]) };
    steps.iter().zip(outside).enumerate().for_each(|(at, (step, outside))| lanes.add(at, step, outside));
    lanes.draw()
}

/// A step in the drawing, with the same middle as what it does outside of the code.
struct Card {
    lane: usize,
    middle: f32,
    height: f32,
    /// Of the function: the type it belongs to, its name, what it says about itself, and how much it stands for.
    words: [String; 4],
    outside: String,
    /// How high the box for that is.
    outside_height: f32,
}

struct Lanes<'a> {
    flow: &'a FlowPage,
    map: &'a Map,
    k: &'a Kit,
    /// How wide one is, and how many there are.
    lane: f32,
    lanes: usize,
    /// How many of them are parts of the code.
    parts: usize,
    cards: Vec<Card>,
    height: f32,
}

impl Lanes<'_> {
    fn add(&mut self, at: usize, step: &Step, outside: String) {
        let k = self.k;
        let symbol = &self.map.calls.code.symbols[step.function];
        let owner = symbol.owner.clone().unwrap_or_default();
        let name = if owner.is_empty() { symbol.label() } else { symbol.name.clone() };
        let words = [owner, name, self.flow.about[at].clone(), words::inside(step)];
        let line = k.ty.small.line_px();
        let one = |words: &str| if words.is_empty() { 0.0 } else { line };
        let height =
            k.ty.ui_medium.line_px() + one(&words[0]) + self.high(&words[2], LINES[0]) + one(&words[3]);
        let around = 2.0 * k.text_size(PADDING[1]);
        let outside_height = if outside.is_empty() { 0.0 } else { self.high(&outside, LINES[1]) + around };
        // Without a lane of its own, it is in the card.
        let height = height + around + if self.is_apart() { 0.0 } else { outside_height };
        let all = height.max(outside_height);
        let middle = self.height + all / 2.0;
        self.height += all + k.text_size(GAP[1]);
        self.cards.push(Card { lane: step.part, middle, height, words, outside, outside_height });
    }

    /// How high some words in a card are, with so many lines at most.
    fn high(&self, words: &str, lines: usize) -> f32 {
        let room = self.lane - 2.0 * self.k.text_size(PADDING[0]);
        let (_, high) = rune::text::measure(words, &[], self.k.ty.small, Some(room));
        if words.is_empty() { 0.0 } else { high.min(self.k.ty.small.line_px() * lines as f32) }
    }

    /// Whether what happens outside of the code has a lane.
    fn is_apart(&self) -> bool {
        self.lanes > self.parts
    }

    /// Where a lane begins.
    fn left(&self, lane: usize) -> f32 {
        let gap = self.k.text_size(GAP[0]);
        gap / 2.0 + lane as f32 * (self.lane + gap)
    }

    fn draw(&self) -> El {
        let width = self.left(self.lanes - 1) + self.lane + self.k.text_size(GAP[0]) / 2.0;
        let bands = (0..self.lanes).map(|lane| {
            let band = el().absolute(self.left(lane) - 4.0, 0.0).size(self.lane + 8.0, self.height);
            band.fill(self.k.c.text_base.alpha(0.03)).radius(self.k.radius.md)
        });
        let lines = canvas(self.lines()).absolute(0.0, 0.0).size(width, self.height);
        let cards = self
            .cards
            .iter()
            .enumerate()
            .flat_map(|(at, card)| [Some(self.step(at, card)), self.outside_box(at, card)]);
        let body = el().w(width).h(self.height).children(bands).child(lines).children(cards.flatten());
        // The names stay in view while the steps scroll below them.
        let sheet = col().w(width).child(self.names(width).sticky_top(0.0)).child(body);
        row().key("map-lanes").w_full().scroll_x().scroll_edge_fade(super::FADE).child(sheet)
    }

    fn names(&self, width: f32) -> El {
        let k = self.k;
        let name = |lane: usize| {
            let part = self.flow.picture.parts.get(lane);
            let name = part.map_or("Outside the code", |part| &part.name);
            let color = if part.is_some() { k.c.text_base } else { k.c.text_muted };
            let shown = text(name.to_owned()).font(k.ty.ui_medium).color(color).truncate().min_w(0.0);
            let name = row().absolute(self.left(lane), 0.0).size(self.lane, k.text_size(HEAD - 4.0));
            let name = name.items_center().justify_center().child(shown);
            match part.map(|part| part.scope.clone()) {
                Some(scope) => name
                    .key(format!("map-lane-{lane}"))
                    .role("link")
                    .cursor(Cursor::Pointer)
                    .hover_fill(k.c.hover)
                    .radius(k.radius.sm)
                    .help("Show what is inside")
                    .on_press(move |s: &mut App| s.change_map(|page| page.show(scope.clone()))),
                None => name,
            }
        };
        el().w(width).h(k.text_size(HEAD)).fill(k.c.bg_base).children((0..self.lanes).map(name))
    }

    /// The lines between the steps, those near the pointer above all others.
    fn lines(&self) -> Shape {
        let k = self.k;
        let steps = self.flow.flow.steps.iter().take(self.cards.len()).enumerate();
        let is_near = |at: usize, from: usize| self.flow.is_near(at) && self.flow.is_near(from);
        let mut lines: Vec<(usize, usize, bool)> =
            steps.filter_map(|(at, step)| Some((step.from?, at, step.kind == LinkKind::Direct))).collect();
        lines.sort_by_key(|(from, at, _)| is_near(*at, *from));
        let shape = lines.into_iter().fold(Shape::new(), |shape, (from, at, is_sure)| {
            let color = k.c.icon_accent.alpha(if is_near(at, from) { 1.0 } else { 0.15 });
            let (path, end, way) = self.way(from, at);
            super::tip(stroke(shape, &path, 1.5, is_sure, color), end, way, color)
        });
        let outside = self.cards.iter().enumerate();
        let outside = outside.filter(|(_, card)| self.is_apart() && !card.outside.is_empty());
        outside.fold(shape, |shape, (at, card)| {
            let (begin, end) = (self.left(card.lane) + self.lane, self.left(self.parts));
            let color = k.c.icon_muted.alpha(if self.flow.is_near(at) { 1.0 } else { 0.2 });
            let path = Path::new().move_to([begin, card.middle]).line_to([end - super::TIP, card.middle]);
            super::tip(stroke(shape, &path, 1.5, true, color), [end, card.middle], [1.0, 0.0], color)
        })
    }

    /// From the bottom of a step down to the one it leads to. When another step is in between, the line goes around it,
    /// or it would look as if it came from there.
    fn way(&self, from: usize, to: usize) -> (Path, [f32; 2], [f32; 2]) {
        let [a, b] = [&self.cards[from], &self.cards[to]];
        let (left, bottom, y) = (self.left(a.lane), a.middle + a.height / 2.0, b.middle);
        let is_free = self.cards[from + 1..to].iter().all(|card| card.lane != a.lane);
        let center = left + self.lane / 2.0;
        if is_free && a.lane == b.lane {
            let top = b.middle - b.height / 2.0;
            let path = Path::new().move_to([center, bottom]).line_to([center, top - super::TIP]);
            return (path, [center, top], [0.0, 1.0]);
        }
        let (path, x) = if is_free {
            (Path::new().move_to([center, bottom]), center)
        } else {
            let (x, begin) = (left - self.k.text_size(GAP[0]) / 2.0, bottom - 2.0 * TURN);
            (Path::new().move_to([left, begin]).quad_to([x, begin], [x, begin + TURN]), x)
        };
        let (side, end) =
            if b.lane < a.lane { (-1.0, self.left(b.lane) + self.lane) } else { (1.0, self.left(b.lane)) };
        let path = path.line_to([x, y - TURN]).quad_to([x, y], [x + side * TURN, y]);
        (path.line_to([end - side * super::TIP, y]), [end, y], [side, 0.0])
    }

    /// A click shows the code of the function.
    fn step(&self, at: usize, card: &Card) -> El {
        let (k, function) = (self.k, self.flow.flow.steps[at].function);
        let place = [self.left(card.lane), card.middle - card.height / 2.0];
        let face =
            col().key(format!("map-card-{at}")).absolute(place[0], place[1]).size(self.lane, card.height);
        let face = face.radius(k.radius.md).clip_rounded(k.radius.md).fill(k.c.bg_base);
        let face = face.border(1.0, k.c.border_base).hover_border(k.c.border_strong).cursor(Cursor::Pointer);
        let face = face.role("link").label(self.map.calls.code.symbols[function].label());
        let face = face.help(super::flow::help(at, &self.flow.flow.steps[at], self.flow, self.map));
        let face = face.on_press(move |s: &mut App| s.change_map(|page| page.trace(function)));
        let face = face.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
            s.change_map(|page| page.flow.iter_mut().for_each(|flow| flow.point(at, is_on)));
        });
        let outside = if self.is_apart() { None } else { self.outside(at, card) };
        let face = face.child(self.words(at, card).grow(1.0)).children(outside);
        if self.flow.is_near(at) { face } else { face.dim(0.5) }
    }

    fn words(&self, at: usize, card: &Card) -> El {
        let k = self.k;
        let [across, down] = PADDING.map(|points| k.text_size(points));
        let small = |words: &str| text(words.to_owned()).font(k.ty.small).color(k.c.text_faint);
        let [owner, name, about, inside] = &card.words;
        let number = text((at + 1).to_string()).font(k.ty.small).color(k.c.text_accent).single_line();
        let name = text(name.clone()).font(k.ty.ui_medium).color(k.c.text_base).truncate().min_w(0.0);
        let first = row().w_full().items_center().gap(6.0).child(number.shrink_by(0.0)).child(name);
        let lines = [
            (!owner.is_empty()).then(|| small(owner).truncate()),
            Some(first),
            (!about.is_empty()).then(|| small(about).color(k.c.text_muted).max_lines(LINES[0])),
            (!inside.is_empty()).then(|| small(inside).truncate()),
        ];
        col().w_full().px(across).py(down).children(lines.into_iter().flatten())
    }

    /// What a step does outside of the code, in another color when that changes something.
    fn outside(&self, at: usize, card: &Card) -> Option<El> {
        let k = self.k;
        let [across, down] = PADDING.map(|points| k.text_size(points));
        let is_change = !words::changes(&words::done(self.map, &self.flow.flow.steps[at])).is_empty();
        let color = if is_change { k.c.warning.icon } else { k.c.text_base };
        let words = text(card.outside.clone()).font(k.ty.small).color(k.c.text_muted).max_lines(LINES[1]);
        let face = col().key(format!("map-outside-{at}")).size(self.lane, card.outside_height).shrink_by(0.0);
        let face = face.px(across).py(down).child(words);
        let face = face.fill(color.alpha(if is_change { 0.14 } else { 0.05 }));
        (!card.outside.is_empty()).then_some(face)
    }

    /// The same as a box in the last lane.
    fn outside_box(&self, at: usize, card: &Card) -> Option<El> {
        let place = [self.left(self.parts), card.middle - card.outside_height / 2.0];
        let face = self.outside(at, card).filter(|_| self.is_apart())?;
        let face = face.absolute(place[0], place[1]).radius(self.k.radius.sm).help(card.outside.clone());
        Some(if self.flow.is_near(at) { face } else { face.dim(0.5) })
    }
}
