//! The Map tab: the code as boxes, each above those it uses. A click on one shows what is inside. Colors show where
//! work piles up, or which boxes a request or command passes. See decisions 58 and 61.

mod flow;
mod lanes;
mod layout;
mod listing;
mod river;
mod sheet;
mod start;
mod trace;

use rune::{Color, Cursor, El, LineCap, Path, Shape, StrokeStyle, Tx, canvas, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, SegmentedControl, SegmentedMetrics,
};
use sidestack_core::describe::insights::lines;
use sidestack_core::describe::map as words;
use sidestack_core::map::{Map, Part, Picture, Scope};

use crate::insights;
use crate::state::{App, FlowPage, InsightsPage, Lens, MapPage};
use crate::view::{paragraph, reading, small};

use layout::{Frame, Layout, layout};

/// Size of a box.
const BOX: [f32; 2] = [200.0, 72.0];
/// Key of what tells how much room there is.
const ROOM: &str = "map-room";
/// How wide the edge of a drawing fades when it goes on behind it.
const FADE: f32 = 28.0;
/// How far in front of its end a line stops, to make room for its tip.
const TIP: f32 = 5.0;

pub fn page(s: &App, k: &Kit) -> El {
    let Some(code) = &s.insights else { return col() };
    reading(&code.map.read, "the code", k, |map| all(code, map, k))
}

fn all(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let page = &code.map;
    if map.modules.is_empty() {
        return paragraph(words::NOTHING, k.c.text_muted, k);
    }
    let body = col().w_full().gap(20.0).child(top(page, k));
    match (page.lens, &page.flow, &page.trace) {
        (Lens::Trace, _, Some(trace)) => body.child(trace::page(code, trace, map, k)),
        (Lens::Trace, ..) | (Lens::Flows, None, _) => body.child(start::page(code, map, k)),
        (Lens::Flows, Some(flow), _) if page.is_list => {
            let steps = col().w_full().pt(8.0).child(flow::steps(page, flow, map, k));
            body.children(picture(page, map, Some(flow), k)).child(steps)
        }
        (Lens::Flows, Some(flow), _) => body.children(flow::drawing(page, flow, map, k)),
        (Lens::Parts | Lens::Hotspots, ..) => {
            body.children(picture(page, map, None, k)).children(inside(code, map, k))
        }
    }
}

/// How wide the page is. Known only once it was laid out.
fn room() -> Option<f32> {
    rune::memo::layout_size(ROOM).map(|[width, _]| width)
}

/// Something that depends on how wide the page is.
fn in_room(draw: impl FnOnce(f32) -> El) -> El {
    el().key(ROOM).w_full().children(room().map(draw))
}

/// What there is to see, and the boxes with what is around them.
fn picture(page: &MapPage, map: &Map, flow: Option<&FlowPage>, k: &Kit) -> Vec<El> {
    let one = BOX.map(|points| k.text_size(points));
    let shown = flow.map_or(&page.picture, |flow| &flow.picture);
    let layout = room().map(|width| layout(shown, one, width));

    let about = match flow {
        Some(flow) => flow::about(page, flow, map, layout.as_ref(), k),
        None => about(page, map, layout.as_ref(), k),
    };
    let about = col().w_full().gap(6.0).children(about);
    let drawn = layout.map(|layout| drawing(page, map, &layout, one, flow, k));
    let drawn = el().key(ROOM).w_full().children(drawn);
    let Picture { used_by, uses, .. } = shown;
    let (users, used) = (around("Used by", "map-users", used_by, k), around("Uses", "map-used", uses, k));
    [Some(about), users, Some(drawn), used].into_iter().flatten().collect()
}

/// What is in the module shown.
fn inside(code: &InsightsPage, map: &Map, k: &Kit) -> Option<El> {
    let lists = insights::inside(code, map.module(&code.map.scope)?, k);
    Some(col().w_full().max_w(crate::view::WIDTH).gap(28.0).pt(8.0).children(lists))
}

/// The way back, and what else there is to see.
fn top(page: &MapPage, k: &Kit) -> El {
    let trail = &page.picture.trail;
    let steps = trail.iter().enumerate().flat_map(|(at, (scope, name))| {
        if at + 1 == trail.len() {
            let name = text(name.clone()).font(k.ty.body_medium).color(k.c.text_base).truncate();
            return vec![name.role("heading").key("map-title")];
        }
        let scope = scope.clone();
        let step = Link::new(name).variant(LinkVariant::Muted).font(k.ty.body);
        let step = step.on_press(move |s: &mut App| s.change_map(|page| page.show(scope.clone())));
        vec![step.build(k).key(format!("map-step-{at}")), text("›").font(k.ty.body).color(k.c.text_faint)]
    });
    // In a small window, the choice goes into a line of its own.
    let steps = row().grow(1.0).min_w(k.text_size(180.0)).items_center().gap(8.0).children(steps);
    row().w_full().flex_wrap().items_center().gap(16.0).child(steps).child(lenses(page, k).shrink_by(0.0))
}

/// Segments with room for the longest of them, as they are all as wide.
fn choice(labels: &[&str], selected: Option<usize>, k: &Kit) -> SegmentedControl {
    let padding = 2.0 * SegmentedMetrics::kit(k).padding_x;
    let widths = labels.iter().map(|label| rune::text::measure(label, &[], k.ty.ui, None).0 + padding);
    let width = labels.len() as f32 * widths.fold(0.0, f32::max);
    SegmentedControl::new(labels, selected).width(Some(width))
}

/// Whether a flow goes from part to part, or from file to file.
fn ways_to_divide(page: &MapPage, k: &Kit) -> El {
    choice(&["By part", "By file"], Some(usize::from(page.is_by_file)), k)
        .label("Where one step ends and the next begins")
        .key("map-ways-to-divide")
        .segment_key(0, "map-by-part")
        .segment_key(1, "map-by-file")
        .on_pick(|s: &mut App, picked, _: &mut Tx| s.change_map(|page| page.go_by_file(picked == 1)))
        .build(k)
        .shrink_by(0.0)
}

/// Whether each file on the way through a function has a box, or each function.
fn boxes(page: &MapPage, k: &Kit) -> El {
    choice(&["By file", "By function"], Some(usize::from(page.is_by_function)), k)
        .label("What has a box")
        .key("map-boxes")
        .segment_key(0, "map-boxes-by-file")
        .segment_key(1, "map-boxes-by-function")
        .on_pick(|s: &mut App, picked, _: &mut Tx| s.change_map(|page| page.trace_by_function(picked == 1)))
        .build(k)
        .shrink_by(0.0)
}

/// Whether a flow or a trace is drawn, or written from top to bottom.
fn ways_to_show(page: &MapPage, k: &Kit) -> El {
    choice(&["Drawing", "List"], Some(usize::from(page.is_list)), k)
        .label("How to show it")
        .key("map-ways-to-show")
        .segment_key(0, "map-drawing")
        .segment_key(1, "map-list")
        .on_pick(|s: &mut App, picked, _: &mut Tx| s.change_map(|page| page.is_list = picked == 1))
        .build(k)
        .shrink_by(0.0)
}

fn lenses(page: &MapPage, k: &Kit) -> El {
    let lenses = [Lens::Parts, Lens::Hotspots, Lens::Flows, Lens::Trace];
    let selected = lenses.iter().position(|lens| *lens == page.lens);
    choice(&["Parts", "Hotspots", "Flows", "Trace"], selected, k)
        .label("What to see of the code")
        .key("map-lens")
        .segment_key(0, "map-parts")
        .segment_key(1, "map-hotspots")
        .segment_key(2, "map-flows")
        .segment_key(3, "map-trace")
        .on_pick(move |s: &mut App, picked, _: &mut Tx| s.change_map(|page| page.lens = lenses[picked]))
        .build(k)
}

/// What there is to see, and what isn't there.
fn about(page: &MapPage, map: &Map, layout: Option<&Layout>, k: &Kit) -> Vec<El> {
    let picture = &page.picture;
    let mut lines = Vec::new();
    if page.lens == Lens::Hotspots {
        lines.push(paragraph(&words::heat(map, picture), k.c.text_base, k));
    } else {
        let module = map.module(&page.scope).map(|module| &module.about).filter(|about| !about.is_empty());
        lines.extend(module.map(|about| paragraph(about, k.c.text_base, k)));
        lines.push(paragraph(&words::picture(map, &page.scope, picture), k.c.text_base, k));
    }
    let how = "Each box is above those it uses, and thicker lines stand for more. Point at a box to see all its links: \
               blue ones lead to what it uses, yellow ones come from what uses it.";
    let hidden = layout.and_then(|layout| words::hidden(layout.implied, layout.too_many));
    let small = |line: String| small(&line, k);
    if !picture.arrows.is_empty() {
        lines.push(small([Some(how.to_owned()), hidden].into_iter().flatten().collect::<Vec<_>>().join(" ")));
    }
    lines.extend(words::unknown(map).filter(|_| page.scope == Scope::All).map(small));
    lines
}

/// Parts that aren't in the picture. A click leads there.
fn around(title: &str, key: &str, parts: &[(Part, usize)], k: &Kit) -> Option<El> {
    let buttons = parts.iter().enumerate().map(|(i, (part, things))| {
        let scope = part.scope.clone();
        let button = Button::new(format!("{} {things}", part.name)).variant(ButtonVariant::Outline);
        let show = move |s: &mut App| s.change_map(|page| page.show(scope.clone()));
        let button = button.control_size(ControlSize::Small).on_press(show).build(k);
        button.key(format!("{key}-{i}")).help(words::things(*things))
    });
    let line = row().w_full().flex_wrap().items_center().gap(8.0).child(small(title, k)).children(buttons);
    (!parts.is_empty()).then(|| line.key(key.to_owned()))
}

/// What a box looks like.
struct Look {
    fill: Color,
    border: Color,
    words: String,
    /// Behind the name, and its color.
    aside: (String, Color),
    /// Whether it has nothing to do with what is shown.
    is_faint: bool,
}

impl Look {
    fn plain(words: String, is_faint: bool, part: &Part, k: &Kit) -> Look {
        let (fill, aside) = (k.c.text_base.alpha(0.05), (lines(part.lines), k.c.text_faint));
        Look { fill, border: k.c.border_base, words, aside, is_faint }
    }

    fn tinted(self, color: Color, strength: f32) -> Look {
        let border = color.alpha((strength * 2.0).min(1.0));
        Look { fill: color.alpha(strength), border, is_faint: false, ..self }
    }

    /// `at` is the place of the part in its picture.
    fn new(page: &MapPage, map: &Map, flow: Option<&FlowPage>, at: usize, part: &Part, k: &Kit) -> Look {
        if let Some(flow) = flow {
            let (numbers, words) = flow::words(map, flow, at);
            return Look { aside: (numbers, k.c.text_accent), ..Look::plain(words, false, part, k) };
        }
        if page.lens != Lens::Hotspots {
            return Look::plain(words::part(map, part), false, part, k);
        }
        let plain = Look::plain(words::hotspots(map, part), true, part, k);
        match map.shade(part) {
            0 => plain,
            shade => plain.tinted(k.c.danger.icon, [0.08, 0.18, 0.32][shade - 1]),
        }
    }
}

fn drawing(
    page: &MapPage,
    map: &Map,
    layout: &Layout,
    one: [f32; 2],
    flow: Option<&FlowPage>,
    k: &Kit,
) -> El {
    let picture = flow.map_or(&page.picture, |flow| &flow.picture);
    let [width, height] = layout.size;
    let sheet = |shape: Shape| canvas(shape).absolute(0.0, 0.0).size(width, height);
    let pointed = page.pointed.as_ref();
    let pointed = pointed.and_then(|scope| picture.parts.iter().position(|part| part.scope == *scope));
    let near = pointed.map(|at| Near { picture, at });

    // The lines of the box pointed at are drawn anew above all others.
    let color = k.c.icon_accent.alpha(if near.is_some() { 0.15 } else { 0.6 });
    let shape = with_frames(arrows(layout, color), layout, k);
    let boxes = picture.parts.iter().zip(&layout.boxes).enumerate().map(|(at, (part, place))| {
        let look = Look::new(page, map, flow, at, part, k);
        let is_faint = look.is_faint;
        let is_near = near.as_ref().is_none_or(|near| near.has(at));
        dimmed(card(page, map, part, look, one, k), is_near, is_faint).absolute(place[0], place[1])
    });
    let above = near.as_ref().map(|near| sheet(near.shape(layout, one, k)));
    let body = el().w(width).h(height).child(sheet(shape)).children(labels(layout, k));
    body.children(boxes).children(above)
}

/// What the frames say, and above the boxes without links.
fn labels(layout: &Layout, k: &Kit) -> Vec<El> {
    let at = |x: f32, y: f32, words: &str| el().absolute(x, y).child(small(words, k).single_line());
    let frames = layout.frames.iter().map(|Frame { place: [x, y], boxes, is_loop, .. }| {
        at(x + 14.0, y + 10.0, &words::frame(*boxes, *is_loop))
    });
    frames.chain(layout.apart.map(|top| at(0.0, top, "Without a link to the others"))).collect()
}

/// All lines of the picture, with their tips.
fn arrows(layout: &Layout, color: Color) -> Shape {
    layout.lines.iter().fold(Shape::new(), |shape, line| {
        let shape = shape.stroke_path(&line.path, line.width, LineCap::Round, color);
        tip(shape, line.tip, [0.0, 1.0], color)
    })
}

/// Adds the dashed borders around boxes that belong together.
fn with_frames(mut shape: Shape, layout: &Layout, k: &Kit) -> Shape {
    let dashes = StrokeStyle::new().with_dash_array([4.0, 4.0]);
    for Frame { place: [x, y], size: [width, height], is_loop, .. } in &layout.frames {
        let corners = [[*x, *y], [x + width, *y], [x + width, y + height], [*x, y + height]];
        let color = if *is_loop { k.c.danger.icon } else { k.c.icon_muted }.alpha(0.6);
        shape = shape.stroke_styled(corners, true, 1.0, dashes.clone(), color);
    }
    shape
}

/// A box, `one` large.
fn card(page: &MapPage, map: &Map, part: &Part, look: Look, one: [f32; 2], k: &Kit) -> El {
    let words = text(look.words).font(k.ty.small).color(k.c.text_muted).max_lines(2);

    let (scope, own) = (part.scope.clone(), page.scope == part.scope);
    let file = map.module(&scope).map(|module| module.file.clone()).filter(|_| own);
    let card = col()
        .key(format!("map-{}", scope.key()))
        .size(one[0], one[1])
        .padding(10.0)
        .gap(3.0)
        .radius(k.radius.md)
        .fill(look.fill)
        .border(1.0, if own { k.c.icon_accent } else { look.border })
        .hover_border(k.c.border_strong)
        .cursor(Cursor::Pointer)
        .role("link")
        .label(part.name.clone())
        .on_press(move |s: &mut App| match &file {
            // One is there already.
            Some(file) => s.edit_file(file),
            None => s.change_map(|page| page.show(scope.clone())),
        });
    let scope = part.scope.clone();
    let card = card.on_hover_change(move |s: &mut App, is_on, _: &mut Tx| {
        s.change_map(|page| page.point(&scope, is_on));
    });
    card.child(first_line(part, look.aside, k)).child(words)
}

/// The name in a box, and what is behind it.
fn first_line(part: &Part, (aside, color): (String, Color), k: &Kit) -> El {
    let name = text(part.name.clone()).font(k.ty.ui_medium).color(k.c.text_base);
    // The end of a path says more than its beginning.
    let name = if part.name.contains('/') { name.truncate_head() } else { name.truncate() };
    let aside = text(aside).font(k.ty.small).color(color).single_line();
    let line = row().w_full().items_center().justify_between().gap(8.0);
    line.child(name.min_w(0.0)).child(aside.shrink_by(0.0))
}

/// Boxes that aren't linked with the one pointed at step back the most.
fn dimmed(card: El, is_near: bool, is_faint: bool) -> El {
    if !is_near {
        card.dim(0.35)
    } else if is_faint {
        card.dim(0.6)
    } else {
        card
    }
}

/// The links of one box, also those that the picture leaves out.
struct Near<'a> {
    picture: &'a Picture,
    at: usize,
}

impl Near<'_> {
    fn has(&self, part: usize) -> bool {
        let mut arrows = self.picture.arrows.iter();
        part == self.at
            || arrows.any(|arrow| {
                [arrow.from, arrow.to] == [self.at, part] || [arrow.from, arrow.to] == [part, self.at]
            })
    }

    fn shape(&self, layout: &Layout, one: [f32; 2], k: &Kit) -> Shape {
        let own = self.picture.arrows.iter().filter(|arrow| arrow.from == self.at || arrow.to == self.at);
        own.fold(Shape::new(), |shape, arrow| {
            let color = if arrow.from == self.at { k.c.icon_accent } else { k.c.warning.icon };
            let [from, to] = [arrow.from, arrow.to].map(|part| layout.boxes[part]);
            let (path, end, way) = between(from, to, one);
            tip(shape.stroke_path(&path, 2.0, LineCap::Round, color), end, way, color)
        })
    }
}

/// The straightest line from one box to another one: where it goes, where it ends, and in which direction.
fn between(from: [f32; 2], to: [f32; 2], [width, height]: [f32; 2]) -> (Path, [f32; 2], [f32; 2]) {
    let middle = |[x, y]: [f32; 2]| [x + width / 2.0, y + height / 2.0];
    let ([x1, y1], [x2, y2]) = (middle(from), middle(to));
    if (y1 - y2).abs() < height {
        // Next to each other.
        let way = (x2 - x1).signum();
        let (start, end) = (x1 + way * width / 2.0, x2 - way * width / 2.0);
        let bend = way * 20.0;
        let path = Path::new().move_to([start, y1]);
        return (
            path.cubic_to([start + bend, y1], [end - bend, y2], [end - way * TIP, y2]),
            [end, y2],
            [way, 0.0],
        );
    }
    let way = (y2 - y1).signum();
    let (start, end) = (y1 + way * height / 2.0, y2 - way * height / 2.0);
    let bend = way * ((end - start).abs() * 0.45).max(20.0);
    let path = Path::new().move_to([x1, start]);
    (path.cubic_to([x1, start + bend], [x2, end - bend], [x2, end - way * TIP]), [x2, end], [0.0, way])
}

/// The tip of an arrow that ends at `end`.
fn tip(shape: Shape, end: [f32; 2], [x, y]: [f32; 2], color: Color) -> Shape {
    let back = [end[0] - 7.0 * x, end[1] - 7.0 * y];
    let sides = [[back[0] - 4.0 * y, back[1] - 4.0 * x], [back[0] + 4.0 * y, back[1] + 4.0 * x]];
    shape.fill(vec![end, sides[0], sides[1]], color)
}
