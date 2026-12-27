//! A flow as a drawing: the steps from top to bottom, in boxes for the files they are in. Each part of the code has a
//! lane. By file, there would be too many for that: there, a step is in the lane to the right of the one it is called
//! from. What a step does outside of the code is in the last lane, or at the end of its card when there is no room.

use std::ops::Range;

use rune::{Cursor, El, Path, Shape, Tx, canvas, col, el, row, text};
use rune_kit::Kit;
use sidestack_core::calls::Step;
use sidestack_core::describe::flows as words;
use sidestack_core::map::Map;
use sidestack_core::trace::LinkKind;

use super::sheet::stroke;
use crate::state::{App, FlowPage, MapPage};
use crate::view::small;

/// How wide a lane can be.
const LANE: Range<f32> = 160.0..300.0;
/// Between two lanes, and between two steps.
const GAP: [f32; 2] = [18.0, 12.0];
/// The names of the lanes.
const HEAD: f32 = 34.0;
/// The name of the file in a box, and the room around its steps.
const FILE: f32 = 22.0;
const INSET: f32 = 6.0;
/// Inside of a card.
const PADDING: [f32; 2] = [10.0, 7.0];
/// The number of a step.
const NUMBER: f32 = 22.0;
/// How round a line turns.
const TURN: f32 = 8.0;
/// So many lines tell what a function does, and what happens outside of the code.
const LINES: [usize; 2] = [2, 7];

/// Draws the steps that are shown.
pub fn drawing(page: &MapPage, flow: &FlowPage, map: &Map, room: f32, k: &Kit) -> El {
    let steps = &flow.flow.steps[..flow.shown.min(flow.flow.steps.len())];
    let outside: Vec<String> =
        steps.iter().map(|step| words::effects(&words::done(map, step)).join("\n")).collect();
    let (places, heads) = if page.is_by_file { (depths(steps), Vec::new()) } else { by_part(steps) };
    let own = places.iter().max().map_or(0, |last| last + 1);
    let gap = k.text_size(GAP[0]);
    let wide = |lanes: usize| room / lanes as f32 - gap;
    let is_apart = outside.iter().any(|words| !words.is_empty()) && wide(own + 1) >= k.text_size(LANE.start);
    let lanes = own + usize::from(is_apart);
    let wide = wide(lanes).clamp(k.text_size(LANE.start), k.text_size(LANE.end));
    let (height, cards, files) = (k.text_size(GAP[1]), Vec::new(), Vec::new());
    let mut lanes = Lanes { page, flow, map, k, places, heads, own, lanes, wide, cards, files, height };
    steps.iter().zip(outside).enumerate().for_each(|(at, (step, outside))| lanes.add(at, step, outside));
    lanes.draw()
}

/// By step, how many others lead there.
fn depths(steps: &[Step]) -> Vec<usize> {
    let mut depths = Vec::with_capacity(steps.len());
    steps.iter().for_each(|step| depths.push(step.from.map_or(0, |from| depths[from] + 1)));
    depths
}

/// By step, the lane of its part, and by lane, its part. In the order in which the steps get there.
fn by_part(steps: &[Step]) -> (Vec<usize>, Vec<usize>) {
    let mut heads: Vec<usize> = Vec::new();
    let place = |step: &Step| {
        heads.iter().position(|part| *part == step.part).unwrap_or_else(|| {
            heads.push(step.part);
            heads.len() - 1
        })
    };
    (steps.iter().map(place).collect(), heads)
}

/// A step in the drawing, with the same middle as what it does outside of the code.
struct Card {
    lane: usize,
    middle: f32,
    height: f32,
    /// Of the function: the type it belongs to when that has no room before its name, the name, what it says about
    /// itself, and how much it stands for.
    words: [String; 4],
    outside: String,
    /// How high the box for that is.
    outside_height: f32,
}

/// Around steps of a lane that are in the same file, with no other one in between.
struct File {
    lane: usize,
    top: f32,
    bottom: f32,
    /// The first step in it.
    step: usize,
}

struct Lanes<'a> {
    page: &'a MapPage,
    flow: &'a FlowPage,
    map: &'a Map,
    k: &'a Kit,
    /// By step, its lane.
    places: Vec<usize>,
    /// The part that each lane is for, by its place in the picture. None when they aren't for parts.
    heads: Vec<usize>,
    /// How many lanes the steps have, and with the one for what happens outside of the code.
    own: usize,
    lanes: usize,
    wide: f32,
    cards: Vec<Card>,
    files: Vec<File>,
    height: f32,
}

/// Where everything goes.
impl Lanes<'_> {
    fn add(&mut self, at: usize, step: &Step, outside: String) {
        let k = self.k;
        let (lane, inset) = (self.places[at], k.text_size(INSET));
        self.begin(at, lane);
        let words = self.words_of(at, step);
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
        self.height += all + inset + k.text_size(GAP[1]);
        if let Some(file) = self.files.iter_mut().rfind(|file| file.lane == lane) {
            file.bottom = middle + height / 2.0 + inset;
        }
        self.cards.push(Card { lane, middle, height, words, outside, outside_height });
    }

    /// Begins a box, unless the last one of the lane is for the same file. Without lanes for parts, only calls from the
    /// same step share one, or a box would reach over all that is in between.
    fn begin(&mut self, step: usize, lane: usize) {
        let last = self.files.iter().rfind(|file| file.lane == lane);
        let from = |step: usize| self.flow.flow.steps[step].from.filter(|_| self.heads.is_empty());
        let place = |step: usize| (&self.flow.files[step], from(step));
        if last.is_none_or(|last| place(last.step) != place(step)) {
            self.files.push(File { lane, top: self.height, bottom: self.height, step });
            self.height += self.k.text_size(FILE);
        }
    }

    fn words_of(&self, at: usize, step: &Step) -> [String; 4] {
        let (k, symbol) = (self.k, &self.map.calls.code.symbols[step.function]);
        let (whole, room) = (symbol.label(), self.room() - k.text_size(NUMBER));
        let is_wide = rune::text::measure(&whole, &[], k.ty.ui_medium, None).0 > room;
        let [owner, name] = match &symbol.owner {
            Some(owner) if is_wide => [owner.clone(), symbol.name.clone()],
            _ => [String::new(), whole],
        };
        [owner, name, self.flow.about[at].clone(), words::inside(step)]
    }

    /// How wide the words in a card can be.
    fn room(&self) -> f32 {
        self.card_width() - 2.0 * self.k.text_size(PADDING[0])
    }

    /// How high some words in a card are, with so many lines at most.
    fn high(&self, words: &str, lines: usize) -> f32 {
        let (_, high) = rune::text::measure(words, &[], self.k.ty.small, Some(self.room()));
        if words.is_empty() { 0.0 } else { high.min(self.k.ty.small.line_px() * lines as f32) }
    }

    /// Whether what happens outside of the code has a lane.
    fn is_apart(&self) -> bool {
        self.lanes > self.own
    }

    /// Where a lane begins.
    fn left(&self, lane: usize) -> f32 {
        let gap = self.k.text_size(GAP[0]);
        gap / 2.0 + lane as f32 * (self.wide + gap)
    }

    fn card_width(&self) -> f32 {
        self.wide - 2.0 * self.k.text_size(INSET)
    }

    /// Where the cards of a lane begin and end.
    fn sides(&self, lane: usize) -> [f32; 2] {
        let left = self.left(lane) + self.k.text_size(INSET);
        [left, left + self.card_width()]
    }

    /// From the bottom of a step down to the one it leads to. When another step is in between, the line goes around it,
    /// or it would look as if it came from there.
    fn way(&self, from: usize, to: usize) -> (Path, [f32; 2], [f32; 2]) {
        let [a, b] = [&self.cards[from], &self.cards[to]];
        let ([left, right], bottom, y) = (self.sides(a.lane), a.middle + a.height / 2.0, b.middle);
        let is_free = self.cards[from + 1..to].iter().all(|card| card.lane != a.lane);
        let center = (left + right) / 2.0;
        if is_free && a.lane == b.lane {
            let top = b.middle - b.height / 2.0;
            let path = Path::new().move_to([center, bottom]).line_to([center, top - super::TIP]);
            return (path, [center, top], [0.0, 1.0]);
        }
        let (path, x) = if is_free {
            (Path::new().move_to([center, bottom]), center)
        } else {
            let (x, begin) = (self.left(a.lane) - self.k.text_size(GAP[0]) / 2.0, bottom - 2.0 * TURN);
            let path = Path::new().move_to([left, begin]).line_to([x + TURN, begin]);
            (path.quad_to([x, begin], [x, begin + TURN]), x)
        };
        let (side, end) =
            if b.lane < a.lane { (-1.0, self.sides(b.lane)[1]) } else { (1.0, self.sides(b.lane)[0]) };
        let path = path.line_to([x, y - TURN]).quad_to([x, y], [x + side * TURN, y]);
        (path.line_to([end - side * super::TIP, y]), [end, y], [side, 0.0])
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
            let (begin, end) = (self.sides(card.lane)[1], self.left(self.own));
            let color = k.c.icon_muted.alpha(if self.flow.is_near(at) { 1.0 } else { 0.2 });
            let path = Path::new().move_to([begin, card.middle]).line_to([end - super::TIP, card.middle]);
            super::tip(stroke(shape, &path, 1.5, true, color), [end, card.middle], [1.0, 0.0], color)
        })
    }
}

/// How it looks.
impl Lanes<'_> {
    fn draw(&self) -> El {
        let width = self.left(self.lanes - 1) + self.wide + self.k.text_size(GAP[0]) / 2.0;
        let bands = if self.heads.is_empty() { 0 } else { self.lanes };
        let bands = (0..bands).map(|lane| {
            let band = el().key(format!("map-band-{lane}")).absolute(self.left(lane) - 4.0, 0.0);
            let band = band.size(self.wide + 8.0, self.height);
            band.fill(self.k.c.text_base.alpha(0.03)).radius(self.k.radius.md)
        });
        let lines = canvas(self.lines()).key("map-lines").absolute(0.0, 0.0).size(width, self.height);
        let cards = self
            .cards
            .iter()
            .enumerate()
            .flat_map(|(at, card)| [Some(self.step(at, card)), self.outside_box(at, card)]);
        let body = el().w(width).h(self.height).children(bands);
        let body = body.children(self.files.iter().map(|file| self.file(file)));
        let body = body.child(lines).children(cards.flatten());
        // The names stay in view while the steps scroll below them.
        let head = (!self.heads.is_empty()).then(|| self.head(width).key("map-heads").sticky_top(0.0));
        let sheet = col().w(width).children(head).child(body.key("map-body"));
        row().key("map-lanes").w_full().scroll_x().scroll_edge_fade(super::FADE).child(sheet)
    }

    /// The names of the lanes.
    fn head(&self, width: f32) -> El {
        let k = self.k;
        let names = self.heads.iter().enumerate().map(|(lane, part)| {
            let part = &self.flow.picture.parts[*part];
            let (scope, name) = (part.scope.clone(), self.name(&part.name, k.c.text_base));
            let name = name.key(format!("map-lane-{lane}")).role("link").cursor(Cursor::Pointer);
            let name = name.hover_fill(k.c.hover).radius(k.radius.sm).help("Show what is inside");
            name.on_press(move |s: &mut App| s.change_map(|page| page.show(scope.clone())))
        });
        let outside =
            self.is_apart().then(|| self.name("Outside the code", k.c.text_muted).key("map-lane-outside"));
        let names = names.chain(outside).enumerate();
        let names = names.map(|(lane, name)| name.absolute(self.left(lane), 0.0));
        el().w(width).h(k.text_size(HEAD)).fill(k.c.bg_base).children(names)
    }

    fn name(&self, name: &str, color: rune::Color) -> El {
        let k = self.k;
        let shown = text(name.to_owned()).font(k.ty.ui_medium).color(color);
        // The end of a path says more than its beginning.
        let shown = if name.contains('/') { shown.truncate_head() } else { shown.truncate() };
        let name = row().size(self.wide, k.text_size(HEAD - 4.0)).items_center().justify_center();
        name.child(shown.min_w(0.0))
    }

    /// The box around steps in the same file, whose name leads there. Without a lane for its part, that is named, too.
    fn file(&self, File { lane, top, bottom, step }: &File) -> El {
        let (k, first) = (self.k, &self.flow.flow.steps[*step]);
        let path = self.map.calls.code.path_of(first.function).to_owned();
        let name = text(self.flow.files[*step].clone()).font(k.ty.small).color(k.c.text_muted);
        let part = self.page.is_by_file.then(|| {
            let part = &self.flow.picture.parts[first.part];
            small(&self.map.home_of(part, &self.page.picture), k).single_line().shrink_by(0.0)
        });
        let line = row().w_full().h(k.text_size(FILE)).px(k.text_size(PADDING[0])).gap(8.0);
        let line =
            line.items_center().justify_between().child(name.truncate_head().min_w(0.0)).children(part);
        let line = line.key(format!("map-file-{step}")).role("link").cursor(Cursor::Pointer);
        let line = line.help(format!("{path}\nOpen in nvim")).on_press(move |s: &mut App| s.edit_file(&path));
        let place = [self.left(*lane), *top];
        let file = col().key(format!("map-frame-{step}")).absolute(place[0], place[1]);
        let file = file.size(self.wide, bottom - top).radius(k.radius.md).child(line);
        file.fill(k.c.text_base.alpha(0.02)).border(1.0, k.c.border_base)
    }

    /// A click shows the code of the function.
    fn step(&self, at: usize, card: &Card) -> El {
        let (k, function) = (self.k, self.flow.flow.steps[at].function);
        let place = [self.sides(card.lane)[0], card.middle - card.height / 2.0];
        let face = col().key(format!("map-card-{at}")).absolute(place[0], place[1]);
        let face = face.size(self.card_width(), card.height);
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
        let width = if self.is_apart() { self.wide } else { self.card_width() };
        let face = col().key(format!("map-outside-{at}")).size(width, card.outside_height).shrink_by(0.0);
        let face = face.px(across).py(down).child(words);
        let face = face.fill(color.alpha(if is_change { 0.14 } else { 0.05 }));
        (!card.outside.is_empty()).then_some(face)
    }

    /// The same as a box in the last lane.
    fn outside_box(&self, at: usize, card: &Card) -> Option<El> {
        let place = [self.left(self.own), card.middle - card.outside_height / 2.0];
        let face = self.outside(at, card).filter(|_| self.is_apart())?;
        let face = face.absolute(place[0], place[1]).radius(self.k.radius.sm).help(card.outside.clone());
        Some(if self.flow.is_near(at) { face } else { face.dim(0.5) })
    }
}
