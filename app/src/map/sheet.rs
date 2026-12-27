//! A trace as a drawing, from left to right: each function is a card with its code, and lines lead from its calls to
//! what is behind them. What isn't open yet is a small box.

use std::ops::Range;
use std::rc::Rc;

use rune::{Cursor, El, LineCap, Path, Shape, StrokeStyle, Tx, canvas, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use sidestack_core::trace::{self, Call, Code, LinkKind, Node, Row, Site};

use super::listing::{LINE, Listing, Place};
use crate::state::{App, TracePage};

/// Size of a function that isn't open.
const BOX: [f32; 2] = [200.0, 46.0];
/// How wide one with its code can be, and how high the lines above the code are.
const CODE: Range<f32> = 340.0..560.0;
const HEAD: f32 = 48.0;
/// One that only shows what leads on is less wide, so that more of the way fits.
const ON_WAY: f32 = 400.0;
/// Above and below the code.
const PADDING: f32 = 6.0;
/// What a line of code needs besides its letters.
const MARGIN: f32 = 64.0;
/// Between two columns, for the lines, and between two cards.
const GAP: [f32; 2] = [56.0, 14.0];
/// With so much room, those that call the function have boxes, too.
pub const WIDE: f32 = 960.0;

type Press = Rc<dyn Fn(&mut App, &mut Tx)>;

/// Draws all that is open. `callers` have boxes to the left.
pub fn drawing(trace: &TracePage, callers: &[usize], code: &Code, room: f32, k: &Kit) -> El {
    let most = CODE.end.min(room - BOX[0] - GAP[0]).max(CODE.start);
    let mut sheet =
        Sheet { code, k, most: k.text_size(most), cards: Vec::new(), leads: Vec::new(), ends: Vec::new() };
    let column = usize::from(!callers.is_empty());
    for (root, node) in trace.found.roots.iter().enumerate() {
        // Each one that was found begins below all of the last one.
        let top = sheet.ends.iter().copied().fold(0.0, f32::max);
        sheet.ends.iter_mut().for_each(|end| *end = top);
        let at = sheet.open(node, Place::root(root, trace.start, true), false, column, top);
        callers.iter().enumerate().for_each(|(i, caller)| sheet.caller(i, *caller, at));
    }
    sheet.draw()
}

/// A function in the drawing. The place of a card is its column, and how far down it is.
struct Card<'a> {
    symbol: usize,
    column: usize,
    top: f32,
    size: [f32; 2],
    key: String,
    face: Face<'a>,
}

enum Face<'a> {
    Closed(Press),
    Open(Box<Open<'a>>),
}

/// A function with its code.
struct Open<'a> {
    node: &'a Node,
    place: Place,
    rows: Vec<Row>,
    sites: Vec<Site>,
    listing: Listing<'a>,
    /// Not on the way to something, where nothing else would be left of it.
    can_close: bool,
}

/// What a function leads to: the first call, what is open behind it, and each line that leads there. A line is as far
/// down as in the card, and may not be sure to lead there.
struct Behind<'a> {
    call: Call,
    node: Option<&'a Node>,
    from: Vec<(f32, bool)>,
}

/// A line of the drawing, between two cards. It begins so far below the top of the first one.
struct Lead {
    from: usize,
    down: f32,
    to: usize,
    is_sure: bool,
}

struct Sheet<'a> {
    code: &'a Code,
    k: &'a Kit,
    /// How wide a card can be.
    most: f32,
    cards: Vec<Card<'a>>,
    leads: Vec<Lead>,
    /// Where the last card of each column ends.
    ends: Vec<f32>,
}

impl<'a> Open<'a> {
    fn new(node: &'a Node, place: Place, can_close: bool, code: &'a Code, k: &Kit) -> Open<'a> {
        let (rows, sites) = (node.rows(code), trace::sites(code, node.symbol));
        Open { rows, sites, listing: Listing::new(code, node.symbol, k), node, place, can_close }
    }

    fn size(&self, most: f32, k: &Kit) -> [f32; 2] {
        let letters = self.rows.iter().map(|row| match row {
            Row::Line(line) => self.listing.letters(*line),
            Row::More(_) => 0,
        });
        let letter = rune::text::measure("0", &[], k.ty.mono, None).0;
        let width = letters.max().unwrap_or(0) as f32 * letter + k.text_size(MARGIN);
        let most = if self.node.is_on_way() { most.min(k.text_size(ON_WAY)) } else { most };
        let height = HEAD + 2.0 * PADDING + self.rows.len() as f32 * LINE;
        [width.clamp(k.text_size(CODE.start), most), k.text_size(height)]
    }

    /// In the order of the code. On the way to something, only what is open leads on.
    fn behind(&self, k: &Kit) -> Vec<Behind<'a>> {
        let mut all: Vec<Behind> = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            let down = k.text_size(HEAD + PADDING + (at as f32 + 0.5) * LINE);
            for site in self.sites.iter().filter(|site| *row == Row::Line(site.line)) {
                for to in &site.to {
                    let from = (down, site.kind == LinkKind::Direct);
                    match all.iter_mut().find(|behind| behind.call.1 == *to) {
                        Some(behind) => behind.from.push(from),
                        None => {
                            let open = self.node.open.iter().find(|((_, open), _)| open == to);
                            let call = open.map_or((site.line, *to), |(call, _)| *call);
                            all.push(Behind { call, node: open.map(|(_, node)| node), from: vec![from] });
                        }
                    }
                }
            }
        }
        all.retain(|behind| behind.node.is_some() || !self.node.is_on_way());
        all
    }
}

impl<'a> Sheet<'a> {
    /// Adds a card as near to `want` as those above it allow.
    fn add(&mut self, column: usize, want: f32, card: impl FnOnce(f32) -> Card<'a>) -> usize {
        self.ends.resize(self.ends.len().max(column + 1), 0.0);
        let card = card(want.max(self.ends[column]));
        self.ends[column] = card.top + card.size[1] + self.k.text_size(GAP[1]);
        self.cards.push(card);
        self.cards.len() - 1
    }

    fn open(&mut self, node: &'a Node, place: Place, can_close: bool, column: usize, want: f32) -> usize {
        let open = Open::new(node, place.clone(), can_close, self.code, self.k);
        let (size, behind) = (open.size(self.most, self.k), open.behind(self.k));
        let (key, symbol) = (place.key("card"), node.symbol);
        let at = self.add(column, want, |top| Card {
            symbol,
            column,
            top,
            size,
            key,
            face: Face::Open(Box::new(open)),
        });
        for Behind { call, node: behind, from } in behind {
            let below = place.below(call);
            // Its first line leads there as straight as can be.
            let want = self.cards[at].top + from[0].0 - self.k.text_size(BOX[1] / 2.0);
            let to = match behind {
                Some(inner) => self.open(inner, below, !node.is_on_way(), column + 1, want),
                None => {
                    let place = place.clone();
                    let press = move |s: &mut App, tx: &mut Tx| place.switch(call, s, tx);
                    self.closed(call.1, below.key("box"), column + 1, want, Rc::new(press))
                }
            };
            let lead = |(down, is_sure)| Lead { from: at, down, to, is_sure };
            self.leads.extend(from.into_iter().map(lead));
        }
        at
    }

    fn closed(&mut self, symbol: usize, key: String, column: usize, want: f32, press: Press) -> usize {
        let size = BOX.map(|points| self.k.text_size(points));
        self.add(column, want, |top| Card { symbol, column, top, size, key, face: Face::Closed(press) })
    }

    /// Something that calls the function with the card `to`.
    fn caller(&mut self, at: usize, symbol: usize, to: usize) {
        let press = move |s: &mut App, _: &mut Tx| s.change_map(|page| page.trace_caller(symbol));
        let from = self.closed(symbol, format!("map-caller-{at}"), 0, 0.0, Rc::new(press));
        let down = self.k.text_size(BOX[1] / 2.0);
        self.leads.push(Lead { from, down, to, is_sure: true });
    }

    /// Where each column begins, and behind the last one where the drawing ends.
    fn columns(&self) -> Vec<f32> {
        let mut widths = vec![0.0_f32; self.ends.len()];
        self.cards.iter().for_each(|card| widths[card.column] = widths[card.column].max(card.size[0]));
        let mut begins = vec![0.0];
        begins.extend(widths.iter().scan(0.0, |end, width| {
            *end += width + self.k.text_size(GAP[0]);
            Some(*end)
        }));
        begins
    }

    fn draw(self) -> El {
        let (columns, gap) = (self.columns(), self.k.text_size(GAP[0]));
        let width = columns.last().map_or(0.0, |end| end - gap);
        let height = self.ends.iter().copied().fold(0.0, f32::max) - self.k.text_size(GAP[1]);
        let lines = self.leads.iter().fold(Shape::new(), |shape, lead| self.line(shape, lead, &columns));
        let lines = canvas(lines).absolute(0.0, 0.0).size(width, height);
        let cards = self.cards.iter().map(|card| {
            let face = match &card.face {
                Face::Closed(press) => self.small(card, press.clone()),
                Face::Open(open) => self.code(card, open),
            };
            let [wide, high] = card.size;
            face.key(card.key.clone()).size(wide, high).absolute(columns[card.column], card.top)
        });
        let sheet = el().w(width).h(height).children(self.reaches(&columns)).child(lines).children(cards);
        row().key("map-sheet").w_full().scroll_x().scroll_edge_fade(super::FADE).child(sheet)
    }

    /// Nothing to see: as large as a function and what it calls, to scroll to both when it is opened.
    fn reaches(&self, columns: &[f32]) -> Vec<El> {
        let behind = self.k.text_size(GAP[0] + BOX[0]);
        let reach = |(at, card): (usize, &Card)| {
            let Face::Open(open) = &card.face else { return None };
            let leads_on = self.leads.iter().any(|lead| lead.from == at);
            let width = card.size[0] + if leads_on { behind } else { 0.0 };
            let place = el().key(open.place.key("reach")).absolute(columns[card.column], card.top);
            Some(place.size(width, card.size[1]))
        };
        self.cards.iter().enumerate().filter_map(reach).collect()
    }

    /// First straight to the end of the column, then over the gap.
    fn line(&self, shape: Shape, lead: &Lead, columns: &[f32]) -> Shape {
        let ([from, to], gap) = ([lead.from, lead.to].map(|at| &self.cards[at]), self.k.text_size(GAP[0]));
        let (begin, end) = (columns[from.column] + from.size[0], columns[to.column]);
        let (y1, y2) = (from.top + lead.down, to.top + self.k.text_size(BOX[1] / 2.0));
        let bend = gap * 0.5;
        let path = Path::new().move_to([begin, y1]).line_to([end - gap, y1]);
        let path = path.cubic_to([end - gap + bend, y1], [end - bend, y2], [end - super::TIP, y2]);
        let color = self.k.c.icon_accent;
        let shape = stroke(shape, &path, 1.5, lead.is_sure, color);
        super::tip(shape, [end, y2], [1.0, 0.0], color)
    }

    /// A function that isn't open. A click opens it.
    fn small(&self, card: &Card, press: Press) -> El {
        let (code, k) = (self.code, self.k);
        let (name, path, about) =
            (code.symbols[card.symbol].label(), code.path_of(card.symbol), code.about(card.symbol));
        let second = if about.is_empty() {
            text(path.to_owned()).truncate_head()
        } else {
            text(about.clone()).truncate()
        };
        let help = [&*name, path, &*about].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>();
        col()
            .px(10.0)
            .justify_center()
            .gap(1.0)
            .radius(k.radius.md)
            .fill(k.c.text_base.alpha(0.05))
            .border(1.0, k.c.border_base)
            .hover_border(k.c.border_strong)
            .cursor(Cursor::Pointer)
            .role("button")
            .label(name.clone())
            .help(help.join("\n"))
            .on_press(move |s: &mut App, tx: &mut Tx| press(s, tx))
            .child(text(name).font(k.ty.ui_medium).color(k.c.text_base).truncate())
            .child(second.font(k.ty.small).color(k.c.text_faint))
    }

    fn code(&self, card: &Card, open: &Open) -> El {
        let (code, k) = (self.code, self.k);
        let rows =
            open.rows.iter().map(|row| open.listing.row(row, &open.sites, open.node, &open.place, code, k));
        let rows = col().w_full().py(k.text_size(PADDING)).children(rows);
        let border = if card.symbol == open.place.start { k.c.icon_accent } else { k.c.border_base };
        let face = col().radius(k.radius.md).clip_rounded(k.radius.md).fill(k.c.bg_base).border(1.0, border);
        face.child(self.head(open)).child(rows)
    }

    /// The name of a function with what one can do with it, and below that where it is, which leads to nvim.
    fn head(&self, open: &Open) -> El {
        let (code, k, symbol, place) = (self.code, self.k, open.node.symbol, &open.place);
        let button = |label: &str, what: &str| {
            let button =
                Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small);
            (button, place.key(what))
        };
        let start = (symbol != place.start).then(|| {
            let (button, key) = button("Start here", "start");
            let button = button.on_press(move |s: &mut App| s.change_map(|page| page.start_at(symbol)));
            button.build(k).key(key).shrink_by(0.0)
        });
        let close = open.place.close().filter(|_| open.can_close).map(|close| {
            let (button, key) = button("Close", "close");
            button.on_press(close).build(k).key(key).shrink_by(0.0)
        });
        let name = text(code.symbols[symbol].label()).font(k.ty.ui_medium).color(k.c.text_base).truncate();
        let first = row().w_full().h(k.text_size(24.0)).items_center().gap(2.0);
        let first = first.child(name.min_w(0.0).grow(1.0)).children(start).children(close);
        let (path, line) = (code.path_of(symbol).to_owned(), code.symbols[symbol].start + 1);
        let at = text(format!("{path}:{line}")).font(k.ty.small).color(k.c.text_faint).truncate_head();
        let at = at.cursor(Cursor::Pointer).role("link").help("Open in nvim");
        let at = at.key(place.key("nvim")).on_press(move |s: &mut App| s.edit_line(&path, line));
        let head = col().w_full().h(k.text_size(HEAD)).pl(12.0).pr(6.0).pt(3.0).fill(k.c.hover);
        head.child(first).child(row().w_full().child(at.min_w(0.0)))
    }
}

/// Dashed when it isn't sure that it leads there.
pub fn stroke(shape: Shape, path: &Path, width: f32, is_sure: bool, color: rune::Color) -> Shape {
    if is_sure {
        shape.stroke_path(path, width, LineCap::Round, color)
    } else {
        shape.stroke_path_styled(path, width, &StrokeStyle::new().with_dash_array([4.0, 4.0]), color)
    }
}
