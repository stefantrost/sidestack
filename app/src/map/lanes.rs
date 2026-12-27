//! A flow as a drawing: the steps from top to bottom, in boxes for the files they are in. Each part of the code has a
//! lane. By file, there would be too many for that: there, a step is in the lane to the right of the one it is called
//! from. What a step does outside of the code is in the last lane, or at the end of its card when there is no room. A
//! file is only its name until a click opens it. Until then, the lines lead to the file.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use rune::{Cursor, El, Mods, Path, Shape, Tx, canvas, col, el, icon, row, text};
use rune_kit::{Kit, glyphs};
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
/// The name of a file, and the room around its steps.
const FILE: f32 = 30.0;
const INSET: f32 = 6.0;
/// Inside of a card.
const PADDING: [f32; 2] = [10.0, 7.0];
/// The number of a step.
const NUMBER: f32 = 22.0;
/// How round a line turns.
const TURN: f32 = 8.0;
/// The mark that tells whether a file is open.
const MARK: f32 = 12.0;
/// So many lines tell what a function does, and what happens outside of the code.
const LINES: [usize; 2] = [2, 7];

/// Draws the steps that are shown.
pub fn drawing(page: &MapPage, flow: &FlowPage, map: &Map, room: f32, k: &Kit) -> El {
    let steps = &flow.flow.steps[..flow.shown.min(flow.flow.steps.len())];
    let (places, heads) = if page.is_by_file { (depths(steps), Vec::new()) } else { by_part(steps) };
    let own = places.iter().max().map_or(0, |last| last + 1);
    let gap = k.text_size(GAP[0]);
    let wide = |lanes: usize| room / lanes as f32 - gap;
    let has_outside = !words::effects(&words::done(map, steps.iter())).is_empty();
    let is_apart = has_outside && wide(own + 1) >= k.text_size(LANE.start);
    let lanes = own + usize::from(is_apart);
    let wide = wide(lanes).clamp(k.text_size(LANE.start), k.text_size(LANE.end));
    let (files, file_of) = files(flow, map, steps, &places, page.is_by_file);
    let (height, cards, card_of) = (k.text_size(GAP[1]), Vec::new(), Vec::new());
    let mut lanes =
        Lanes { page, flow, map, k, heads, own, lanes, wide, files, file_of, cards, card_of, height };
    (0..steps.len()).for_each(|at| lanes.add(at));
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

/// Steps of a lane that are in the same file, with no other one in between.
struct File {
    lane: usize,
    steps: Vec<usize>,
    /// Its name in [`FlowPage::is_open`].
    key: String,
    is_open: bool,
    top: f32,
    bottom: f32,
}

/// Puts steps together that are in the same file. By step, it also has its file. What calls a step is above the file of
/// that step, or in there, so that no line leads up.
fn files(
    flow: &FlowPage,
    map: &Map,
    steps: &[Step],
    places: &[usize],
    is_by_file: bool,
) -> (Vec<File>, Vec<usize>) {
    let mut files: Vec<File> = Vec::new();
    let mut file_of: Vec<usize> = Vec::new();
    let mut known: HashMap<String, usize> = HashMap::new();
    for (at, step) in steps.iter().enumerate() {
        let last = files.iter().rposition(|file| file.lane == places[at]).filter(|last| {
            let first = files[*last].steps[0];
            // By file, a box for calls from different steps would reach over all that is in between.
            let fits = |from: usize| if is_by_file { steps[first].from == Some(from) } else { from < first };
            flow.files[first] == flow.files[at]
                && step.from.is_some_and(|from| fits(from) || !is_by_file && file_of[from] == *last)
        });
        let file = last.unwrap_or_else(|| {
            let name = map.calls.code.key(step.function);
            let before = known.entry(name.clone()).and_modify(|before| *before += 1).or_default();
            let key = format!("{name}#{before}");
            let is_open = flow.is_open(&key);
            files.push(File { lane: places[at], steps: Vec::new(), key, is_open, top: 0.0, bottom: 0.0 });
            files.len() - 1
        });
        files[file].steps.push(at);
        file_of.push(file);
    }
    (files, file_of)
}

/// A step in the drawing or a closed file, with the same middle as what it does outside of the code.
struct Card {
    lane: usize,
    /// Several in a file that is closed.
    steps: Vec<usize>,
    middle: f32,
    height: f32,
    /// Where lines begin and end.
    sides: [f32; 2],
    /// Of the function: the type it belongs to when that has no room before its name, the name, what it says about
    /// itself, and how much it stands for. `None` for a file.
    words: Option<[String; 4]>,
    outside: String,
    /// Whether that changes something.
    is_change: bool,
    /// How high the box for that is.
    outside_height: f32,
}

struct Lanes<'a> {
    page: &'a MapPage,
    flow: &'a FlowPage,
    map: &'a Map,
    k: &'a Kit,
    /// The part that each lane is for, by its place in the picture. None when they aren't for parts.
    heads: Vec<usize>,
    /// How many lanes the steps have, and with the one for what happens outside of the code.
    own: usize,
    lanes: usize,
    wide: f32,
    files: Vec<File>,
    /// By step, its file, and what stands for it.
    file_of: Vec<usize>,
    cards: Vec<Card>,
    card_of: Vec<usize>,
    height: f32,
}

/// Where everything goes.
impl Lanes<'_> {
    fn add(&mut self, at: usize) {
        let file = self.file_of[at];
        let (is_first, is_open) = (self.files[file].steps[0] == at, self.files[file].is_open);
        if is_first {
            self.files[file].top = self.height;
        }
        if !is_open && !is_first {
            // It is drawn already.
            return self.card_of.push(self.card_of[self.files[file].steps[0]]);
        }
        self.card_of.push(self.cards.len());
        if !is_open {
            return self.add_closed(file);
        }
        if is_first {
            self.height += self.k.text_size(FILE);
        }
        self.add_step(at, file);
    }

    fn add_closed(&mut self, file: usize) {
        let height = self.k.text_size(FILE);
        let (lane, steps) = (self.files[file].lane, self.files[file].steps.clone());
        let sides = [self.left(lane), self.left(lane) + self.wide];
        let (outside, is_change) = self.done(&steps);
        // Without a lane for it, it is seen once the file is open.
        let outside_height = if self.is_apart() { self.outside_height(&outside) } else { 0.0 };
        let card =
            Card { lane, steps, middle: 0.0, height, sides, words: None, outside, is_change, outside_height };
        let middle = self.place(card, 0.0);
        let file = &mut self.files[file];
        (file.top, file.bottom) = (middle - height / 2.0, middle + height / 2.0);
    }

    fn add_step(&mut self, at: usize, file: usize) {
        let (k, inset) = (self.k, self.k.text_size(INSET));
        let words = self.words_of(at, &self.flow.flow.steps[at]);
        let line = k.ty.small.line_px();
        let one = |words: &str| if words.is_empty() { 0.0 } else { line };
        let height =
            k.ty.ui_medium.line_px() + one(&words[0]) + self.high(&words[2], LINES[0]) + one(&words[3]);
        let lane = self.files[file].lane;
        let (outside, is_change) = self.done(&[at]);
        let outside_height = self.outside_height(&outside);
        // Without a lane of its own, it is in the card.
        let height =
            height + 2.0 * k.text_size(PADDING[1]) + if self.is_apart() { 0.0 } else { outside_height };
        let sides = [self.left(lane) + inset, self.left(lane) + self.wide - inset];
        let (steps, words) = (vec![at], Some(words));
        let card =
            Card { lane, steps, middle: 0.0, height, sides, words, outside, is_change, outside_height };
        self.files[file].bottom = self.place(card, inset) + height / 2.0 + inset;
    }

    /// Puts a card below all others, with some room below it, and returns where its middle is.
    fn place(&mut self, card: Card, below: f32) -> f32 {
        let all = card.height.max(card.outside_height);
        let middle = self.height + all / 2.0;
        self.height += all + below + self.k.text_size(GAP[1]);
        self.cards.push(Card { middle, ..card });
        middle
    }

    /// What some steps do outside of the code, and whether that changes something.
    fn done(&self, steps: &[usize]) -> (String, bool) {
        let done = words::done(self.map, steps.iter().map(|step| &self.flow.flow.steps[*step]));
        (words::effects(&done).join("\n"), !words::changes(&done).is_empty())
    }

    fn outside_height(&self, words: &str) -> f32 {
        if words.is_empty() {
            return 0.0;
        }
        self.high(words, LINES[1]) + 2.0 * self.k.text_size(PADDING[1])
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

    /// From the bottom of a card down to the one it leads to. When another card is in between, the line goes around it, or
    /// it would look as if it came from there.
    fn way(&self, from: usize, to: usize) -> (Path, [f32; 2], [f32; 2]) {
        let [a, b] = [&self.cards[from], &self.cards[to]];
        let ([left, right], bottom, y) = (a.sides, a.middle + a.height / 2.0, b.middle);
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
            let (x, begin) = (self.left(a.lane) - self.k.text_size(GAP[0]) / 2.0, bottom - 1.5 * TURN);
            let path = Path::new().move_to([left, begin]).line_to([x + TURN, begin]);
            (path.quad_to([x, begin], [x, begin + TURN]), x)
        };
        let (side, end) = if b.lane < a.lane { (-1.0, b.sides[1]) } else { (1.0, b.sides[0]) };
        let path = path.line_to([x, y - TURN]).quad_to([x, y], [x + side * TURN, y]);
        (path.line_to([end - side * super::TIP, y]), [end, y], [side, 0.0])
    }

    /// Which card leads to which, whether that is certain, and whether it is near the pointer. Those that are come last.
    fn links(&self) -> Vec<((usize, usize), (bool, bool))> {
        let mut links: BTreeMap<(usize, usize), (bool, bool)> = BTreeMap::new();
        for (at, step) in self.flow.flow.steps.iter().take(self.card_of.len()).enumerate() {
            let Some(from) = step.from else { continue };
            let ends = (self.card_of[from], self.card_of[at]);
            if ends.0 != ends.1 {
                let (is_sure, is_near) = links.entry(ends).or_default();
                *is_sure |= step.kind == LinkKind::Direct;
                *is_near |= self.flow.is_near(at) && self.flow.is_near(from);
            }
        }
        let mut links: Vec<_> = links.into_iter().collect();
        links.sort_by_key(|(_, (_, is_near))| *is_near);
        links
    }

    fn is_near(&self, card: &Card) -> bool {
        card.steps.iter().any(|step| self.flow.is_near(*step))
    }

    fn lines(&self) -> Shape {
        let k = self.k;
        let shape = self.links().into_iter().fold(Shape::new(), |shape, ((from, to), (is_sure, is_near))| {
            let color = k.c.icon_accent.alpha(if is_near { 1.0 } else { 0.15 });
            let (path, end, way) = self.way(from, to);
            super::tip(stroke(shape, &path, 1.5, is_sure, color), end, way, color)
        });
        let outside = self.cards.iter().filter(|card| self.is_apart() && !card.outside.is_empty());
        outside.fold(shape, |shape, card| {
            let (begin, end) = (card.sides[1], self.left(self.own));
            let color = k.c.icon_muted.alpha(if self.is_near(card) { 1.0 } else { 0.2 });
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
        let cards = self.cards.iter().flat_map(|card| [self.step(card), self.outside_box(card)]);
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

    /// A file, which a click opens or closes. When it is open, its steps are drawn in there.
    fn file(&self, file: &File) -> El {
        let (k, steps, key) = (self.k, file.steps.clone(), file.key.clone());
        let path = self.path(file).to_owned();
        let line = self.file_name(file).key(format!("map-file-{}", steps[0])).role("button");
        let line = line.label(self.flow.files[steps[0]].clone()).help(self.file_help(file));
        let line = line.cursor(Cursor::Pointer).hover_fill(k.c.hover);
        let line = line.on_press_with(Mods::CMD, move |s: &mut App| s.edit_file(&path));
        let line = line.on_press(move |s: &mut App| {
            s.change_map(|page| page.flow.iter_mut().for_each(|flow| flow.turn(&key)));
        });
        let line = line.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
            s.change_map(|page| page.flow.iter_mut().for_each(|flow| flow.point(&steps, is_on)));
        });
        let place = [self.left(file.lane), file.top];
        let face = col().key(format!("map-frame-{}", file.steps[0])).absolute(place[0], place[1]);
        let face = face.size(self.wide, file.bottom - file.top).radius(k.radius.md).clip_rounded(k.radius.md);
        let fill = if file.is_open { k.c.text_base.alpha(0.02) } else { k.c.bg_base };
        let face = face.fill(fill).border(1.0, k.c.border_base).child(line);
        if file.steps.iter().any(|step| self.flow.is_near(*step)) { face } else { face.dim(0.5) }
    }

    fn path(&self, file: &File) -> &str {
        self.map.calls.code.path_of(self.flow.flow.steps[file.steps[0]].function)
    }

    /// The name with a mark that tells whether it is open. Without lanes for parts, its part is behind it, if that fits.
    fn file_name(&self, file: &File) -> El {
        let (k, name) = (self.k, &self.flow.files[file.steps[0]]);
        let mark = if file.is_open { &glyphs::CHEVRON_DOWN } else { &glyphs::CHEVRON_RIGHT };
        let mark = icon(mark, k.text_size(MARK)).color(k.c.icon_muted).shrink_by(0.0);
        let part = &self.flow.picture.parts[self.flow.flow.steps[file.steps[0]].part];
        let part = self.page.is_by_file.then(|| self.map.home_of(part, &self.page.picture));
        let width = |words: &str, font| rune::text::measure(words, &[], font, None).0;
        let room = self.wide - k.text_size(MARK + 2.0 * PADDING[0]) - 20.0;
        let part = part.filter(|part| width(name, k.ty.ui_medium) + width(part, k.ty.small) <= room);
        let part = part.map(|part| small(&part, k).single_line().shrink_by(0.0));
        let name = text(name.clone()).font(k.ty.ui_medium).color(k.c.text_base).truncate_head().min_w(0.0);
        let name = row().grow(1.0).min_w(0.0).items_center().gap(6.0).child(mark).child(name);
        let line = row().w_full().h(k.text_size(FILE)).px(k.text_size(PADDING[0])).gap(8.0).items_center();
        line.child(name).children(part)
    }

    /// What is in a file that is closed.
    fn file_help(&self, file: &File) -> String {
        let label = |step: &usize| self.map.calls.code.symbols[self.flow.flow.steps[*step].function].label();
        let mut names: Vec<String> = file.steps.iter().map(label).collect();
        names.dedup();
        let runs = format!("Runs: {}", names.join(", "));
        let outside = self.done(&file.steps).0;
        let lines = [self.path(file), &runs, &outside, "⌘-click to open it in nvim"];
        lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// A click shows the code of the function. A file has none.
    fn step(&self, card: &Card) -> Option<El> {
        let (k, at) = (self.k, card.steps[0]);
        let words = self.words(at, card.words.as_ref()?);
        let function = self.flow.flow.steps[at].function;
        let face =
            col().key(format!("map-card-{at}")).absolute(card.sides[0], card.middle - card.height / 2.0);
        let face = face.size(card.sides[1] - card.sides[0], card.height);
        let face = face.radius(k.radius.md).clip_rounded(k.radius.md).fill(k.c.bg_base);
        let face = face.border(1.0, k.c.border_base).hover_border(k.c.border_strong).cursor(Cursor::Pointer);
        let face = face.role("link").label(self.map.calls.code.symbols[function].label());
        let face = face.help(super::flow::help(at, &self.flow.flow.steps[at], self.flow, self.map));
        let face = face.on_press(move |s: &mut App| s.change_map(|page| page.trace(function)));
        let face = face.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
            s.change_map(|page| page.flow.iter_mut().for_each(|flow| flow.point(&[at], is_on)));
        });
        let outside = if self.is_apart() { None } else { self.outside(card) };
        let face = face.child(words.grow(1.0)).children(outside);
        Some(if self.is_near(card) { face } else { face.dim(0.5) })
    }

    fn words(&self, at: usize, [owner, name, about, inside]: &[String; 4]) -> El {
        let k = self.k;
        let [across, down] = PADDING.map(|points| k.text_size(points));
        let small = |words: &str| text(words.to_owned()).font(k.ty.small).color(k.c.text_faint);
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
    fn outside(&self, card: &Card) -> Option<El> {
        let k = self.k;
        let [across, down] = PADDING.map(|points| k.text_size(points));
        let color = if card.is_change { k.c.warning.icon } else { k.c.text_base };
        let words = text(card.outside.clone()).font(k.ty.small).color(k.c.text_muted).max_lines(LINES[1]);
        let width = if self.is_apart() { self.wide } else { self.card_width() };
        let face = col().key(format!("map-outside-{}", card.steps[0])).shrink_by(0.0);
        let face = face.size(width, card.outside_height).px(across).py(down).child(words);
        let face = face.fill(color.alpha(if card.is_change { 0.14 } else { 0.05 }));
        (!card.outside.is_empty()).then_some(face)
    }

    /// The same as a box in the last lane.
    fn outside_box(&self, card: &Card) -> Option<El> {
        let face = self.outside(card).filter(|_| self.is_apart())?;
        let face = face.absolute(self.left(self.own), card.middle - card.outside_height / 2.0);
        let face = face.radius(self.k.radius.sm).help(card.outside.clone());
        Some(if self.is_near(card) { face } else { face.dim(0.5) })
    }
}
