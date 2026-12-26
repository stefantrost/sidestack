//! The Map tab: the code as boxes, each above those it uses. A click on one shows what is inside. Colors show where
//! work piles up, or how far a change goes. See decision 58.

mod layout;

use rune::{Color, Cursor, El, LineCap, Path, Shape, StrokeStyle, Tx, canvas, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Kit, Link, LinkVariant, SegmentedControl, SegmentedMetrics,
};
use sidestack_core::describe::insights::lines;
use sidestack_core::describe::map as words;
use sidestack_core::map::{Map, Part, Picture, Scope, Touch};

use crate::insights;
use crate::state::{App, InsightsPage, Lens, MapPage};
use crate::view::{paragraph, reading, small};

use layout::{Frame, Layout, layout};

/// Size of a box.
const BOX: [f32; 2] = [200.0, 72.0];
/// Key of what tells how much room there is.
const ROOM: &str = "map-room";

pub fn page(s: &App, k: &Kit) -> El {
    let Some(code) = &s.insights else { return col() };
    reading(&code.map.read, k, |map| all(code, map, k))
}

fn all(code: &InsightsPage, map: &Map, k: &Kit) -> El {
    let page = &code.map;
    if map.modules.is_empty() {
        return paragraph(words::NOTHING, k.c.text_muted, k);
    }
    let colors = Colors::new(page, map, k);
    let one = BOX.map(|points| k.text_size(points));
    // Known only once it was laid out.
    let width = rune::memo::layout_size(ROOM).map(|[width, _]| width);
    let layout = width.map(|width| layout(&page.picture, one, width));

    let about = col().w_full().gap(6.0).children(about(page, map, layout.as_ref(), &colors, k));
    let picture = layout.map(|layout| drawing(page, map, &layout, one, &colors, k));
    let picture = el().key(ROOM).w_full().children(picture);
    let Picture { used_by, uses, .. } = &page.picture;
    let body = col().w_full().gap(20.0).child(top(page, k)).child(about);
    let body = body.children(around("Used by", "map-users", used_by, k)).child(picture);
    let body = body.children(around("Uses", "map-used", uses, k));
    let inside = map.module(&page.scope).map(|module| insights::inside(code, module, k));
    body.children(
        inside.map(|lists| col().w_full().max_w(crate::view::WIDTH).gap(28.0).pt(8.0).children(lists)),
    )
}

/// The way back, and what the colors are about.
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
    let lenses = [Lens::Parts, Lens::Hotspots, Lens::Changes];
    let selected = lenses.iter().position(|lens| *lens == page.lens);
    let labels = ["Parts", "Hotspots", "Changes"];
    let padding = 2.0 * SegmentedMetrics::kit(k).padding_x;
    let widths = labels.map(|label| rune::text::measure(label, &[], k.ty.ui, None).0 + padding);
    // They are all as wide as the longest.
    let width = labels.len() as f32 * widths.into_iter().fold(0.0, f32::max);
    let choice = SegmentedControl::new(&labels, selected)
        .width(Some(width))
        .label("Color the boxes by")
        .key("map-lens")
        .segment_key(0, "map-parts")
        .segment_key(1, "map-hotspots")
        .segment_key(2, "map-changes")
        .on_pick(move |s: &mut App, picked, _: &mut Tx| s.change_map(|page| page.lens = lenses[picked]))
        .build(k);
    row().w_full().flex_wrap().items_center().gap(16.0).child(steps).child(choice.shrink_by(0.0))
}

/// What there is to see, and what isn't there.
fn about(page: &MapPage, map: &Map, layout: Option<&Layout>, colors: &Colors, k: &Kit) -> Vec<El> {
    let picture = &page.picture;
    let mut lines = Vec::new();
    match page.lens {
        Lens::Parts => {
            let module =
                map.module(&page.scope).map(|module| &module.about).filter(|about| !about.is_empty());
            lines.extend(module.map(|about| paragraph(about, k.c.text_base, k)));
            lines.push(paragraph(&words::picture(map, &page.scope, picture), k.c.text_base, k));
        }
        Lens::Hotspots => lines.push(paragraph(&words::heat(map, picture), k.c.text_base, k)),
        Lens::Changes => lines.extend(change(page, map, colors, k)),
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

/// Which change is shown, how far it goes, and the way to others.
fn change(page: &MapPage, map: &Map, colors: &Colors, k: &Kit) -> Vec<El> {
    let Some((change, [has_newer, has_older])) = page.change(map) else {
        return vec![paragraph("No commit has changed code yet.", k.c.text_muted, k)];
    };
    let step = |label: &str, key: &str, is_there: bool, step: fn(&mut MapPage)| {
        let button = Button::new(label).variant(ButtonVariant::Outline).control_size(ControlSize::Small);
        let button = button.disabled(!is_there).on_press(move |s: &mut App| s.change_map(step));
        button.build(k).key(key).shrink_by(0.0)
    };
    let newer = step("Newer", "map-newer", has_newer, MapPage::show_newer);
    let older = step("Older", "map-older", has_older, MapPage::show_older);
    let (title, date) = words::change(change);
    let title = text(title).font(k.ty.body_medium).color(k.c.text_base).truncate().min_w(0.0);
    let date = date.map(|date| small(&date, k).single_line().shrink_by(0.0));
    let title =
        row().w_full().items_center().gap(8.0).child(newer).child(older).child(title.key("map-change"));
    let title = title.children(date);
    vec![title, paragraph(&words::reach(map, &colors.touched), k.c.text_base, k)]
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

/// What each box looks like, for what the colors are about.
struct Colors {
    /// See [`Map::touched`]. Empty when no change is shown.
    touched: Vec<Option<Touch>>,
    k: Kit,
}

struct Look {
    fill: Color,
    border: Color,
    words: String,
    /// Whether it has nothing to do with what is shown.
    is_faint: bool,
}

impl Look {
    fn plain(words: String, is_faint: bool, k: &Kit) -> Look {
        Look { fill: k.c.text_base.alpha(0.05), border: k.c.border_base, words, is_faint }
    }

    fn tinted(color: Color, strength: f32, words: String) -> Look {
        Look {
            fill: color.alpha(strength),
            border: color.alpha((strength * 2.0).min(1.0)),
            words,
            is_faint: false,
        }
    }
}

impl Colors {
    fn new(page: &MapPage, map: &Map, k: &Kit) -> Colors {
        let change = page.change(map).filter(|_| page.lens == Lens::Changes);
        let touched = change.map(|(change, _)| map.touched(change)).unwrap_or_default();
        Colors { touched, k: k.clone() }
    }

    fn look(&self, page: &MapPage, map: &Map, part: &Part) -> Look {
        let k = &self.k;
        match page.lens {
            Lens::Parts => Look::plain(words::part(map, part), false, k),
            Lens::Hotspots => {
                let words = words::hotspots(map, part);
                match map.shade(part) {
                    0 => Look::plain(words, true, k),
                    shade => Look::tinted(k.c.danger.icon, [0.08, 0.18, 0.32][shade - 1], words),
                }
            }
            Lens::Changes => {
                let touch = part.modules.iter().filter_map(|at| *self.touched.get(*at)?).min();
                let said = page.change(map).and_then(|(change, _)| words::touch(change, part, touch));
                let words = said.unwrap_or_else(|| words::part(map, part));
                match touch {
                    None => Look::plain(words, true, k),
                    Some(Touch::Changed) => Look::tinted(k.c.warning.icon, 0.32, words),
                    Some(Touch::Direct) => Look::tinted(k.c.warning.icon, 0.15, words),
                    Some(Touch::Further) => Look::tinted(k.c.warning.icon, 0.06, words),
                }
            }
        }
    }
}

fn drawing(page: &MapPage, map: &Map, layout: &Layout, one: [f32; 2], colors: &Colors, k: &Kit) -> El {
    let picture = &page.picture;
    let [width, height] = layout.size;
    let sheet = |shape: Shape| canvas(shape).absolute(0.0, 0.0).size(width, height);
    let pointed =
        page.pointed.as_ref().and_then(|scope| picture.parts.iter().position(|p| p.scope == *scope));
    let near = pointed.map(|at| Near::new(picture, at));

    // The lines of the box pointed at are drawn anew above all others.
    let color = k.c.icon_accent.alpha(if pointed.is_some() { 0.15 } else { 0.6 });
    let shape = with_frames(arrows(layout, color), layout, k);
    let frames = layout.frames.iter().map(|Frame { place: [x, y], boxes, is_loop, .. }| {
        let words = small(&words::frame(*boxes, *is_loop), k).single_line();
        el().absolute(x + 14.0, y + 10.0).child(words)
    });
    let apart =
        layout.apart.map(|top| el().absolute(0.0, top).child(small("Without a link to the others", k)));

    let boxes = picture.parts.iter().zip(&layout.boxes).enumerate().map(|(at, (part, place))| {
        let look = colors.look(page, map, part);
        let is_faint = look.is_faint;
        let is_near = near.as_ref().is_none_or(|near| near.has(at));
        let card = card(page, map, part, look, one, k);
        dimmed(card, is_near, is_faint).absolute(place[0], place[1])
    });
    let above = near.as_ref().map(|near| sheet(near.shape(layout, one, k)));
    let body = el().w(width).h(height).child(sheet(shape)).children(frames).children(apart);
    body.children(boxes).children(above)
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
    card.child(name_and_size(part, k)).child(words)
}

/// The first line in a box.
fn name_and_size(part: &Part, k: &Kit) -> El {
    let name = text(part.name.clone()).font(k.ty.ui_medium).color(k.c.text_base);
    // The end of a path says more than its beginning.
    let name = if part.name.contains('/') { name.truncate_head() } else { name.truncate() };
    let size = text(lines(part.lines)).font(k.ty.small).color(k.c.text_faint).single_line();
    let line = row().w_full().items_center().justify_between().gap(8.0);
    line.child(name.min_w(0.0)).child(size.shrink_by(0.0))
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
    fn new(picture: &Picture, at: usize) -> Near<'_> {
        Near { picture, at }
    }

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
    /// Room for the tip.
    const TIP: f32 = 5.0;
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
