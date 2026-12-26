//! Where the boxes and lines of a picture go. The boxes are in rows, each above those it uses. A line that passes a
//! row has a lane of its own there, and the order in each row is one in which few lines cross. This is the way of
//! Sugiyama, Tagawa and Toda (1981). Boxes with the same links share a frame and its lines.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use rune::Path;
use sidestack_core::map::{Arrow, Picture};

/// Between two boxes.
const GAP: f32 = 24.0;
/// Between two rows, and at most where lines go far to the side.
const RISE: Range<f32> = 40.0..84.0;
/// The room a line has where it passes a row.
const LANE: f32 = 12.0;
/// Inside of a frame, and above that for its words.
const PADDING: f32 = 14.0;
pub const WORDS: f32 = 22.0;
/// With more lines than that, one sees only lines.
const MOST: usize = 60;
/// So many boxes with the same links share a frame.
const ALIKE: usize = 4;
/// How far in front of a box a line ends, to make room for its tip.
const TIP: f32 = 5.0;

#[derive(Debug, Default)]
pub struct Layout {
    pub size: [f32; 2],
    /// The top left corner of each box.
    pub boxes: Vec<[f32; 2]>,
    pub frames: Vec<Frame>,
    pub lines: Vec<Line>,
    /// Above the boxes without any link, when there are others.
    pub apart: Option<f32>,
    /// How many links aren't drawn because a longer way leads to the same box.
    pub implied: usize,
    /// Whether nothing is drawn because there are too many.
    pub too_many: bool,
}

/// Around several boxes.
#[derive(Debug)]
pub struct Frame {
    /// Its corner and its size.
    pub place: [f32; 2],
    pub size: [f32; 2],
    pub boxes: usize,
    /// Whether they need each other. If not, they have the same links.
    pub is_loop: bool,
}

#[derive(Debug)]
pub struct Line {
    pub path: Path,
    /// Where it ends.
    pub tip: [f32; 2],
    pub width: f32,
}

/// Places boxes of the size `one`. It is wider than `room` only when that can't be helped.
pub fn layout(picture: &Picture, one: [f32; 2], room: f32) -> Layout {
    let blocks = Blocks::new(picture);
    let mut layout = Layout { boxes: vec![[0.0; 2]; picture.parts.len()], ..Layout::default() };
    layout.size[0] = room.max(one[0]);
    if !blocks.all.is_empty() {
        blocks.draw(one, room, &mut layout);
    }
    let top = layout.size[1];
    if !blocks.apart.is_empty() {
        let has_words = !blocks.all.is_empty();
        layout.apart = has_words.then_some(top + GAP);
        let top = if has_words { top + GAP + WORDS } else { 0.0 };
        let columns = fitting(one[0], layout.size[0]);
        for (at, part) in blocks.apart.iter().enumerate() {
            layout.boxes[*part] = in_grid(at, columns, one, [0.0, top]);
        }
        layout.size[1] = top + height(blocks.apart.len().div_ceil(columns), one[1]);
    }
    layout
}

/// How many boxes fit next to each other.
fn fitting(width: f32, room: f32) -> usize {
    (((room + GAP) / (width + GAP)) as usize).max(1)
}

fn in_grid(at: usize, columns: usize, [width, height]: [f32; 2], [x, y]: [f32; 2]) -> [f32; 2] {
    [x + (at % columns) as f32 * (width + GAP), y + (at / columns) as f32 * (height + GAP)]
}

/// Of so many boxes below or next to each other.
fn height(boxes: usize, one: f32) -> f32 {
    boxes as f32 * (one + GAP) - GAP
}

/// Boxes that stay together: those that need each other, and those with the same links. Any other is a block of its
/// own.
struct Block {
    /// By their places in the picture.
    parts: Vec<usize>,
    is_loop: bool,
}

struct Blocks {
    /// Each one before those it uses.
    all: Vec<Block>,
    /// Boxes without any link.
    apart: Vec<usize>,
    /// The lines between blocks, with how many things each one stands for.
    links: BTreeMap<(usize, usize), usize>,
    /// How many links aren't among them because a longer way says the same.
    implied: usize,
}

impl Blocks {
    fn new(picture: &Picture) -> Blocks {
        let linked: HashSet<usize> = picture.arrows.iter().flat_map(|arrow| [arrow.from, arrow.to]).collect();
        let (all, apart): (Vec<_>, Vec<_>) =
            picture.groups.iter().cloned().partition(|group| linked.contains(&group[0]));
        let links = picture.arrows.iter().map(|Arrow { from, to, things }| ((*from, *to), *things));
        let links = joined(links, &all, picture.parts.len());
        let mut apart = apart.concat();
        apart.sort_unstable();
        let block = |parts: Vec<usize>| Block { is_loop: parts.len() > 1, parts };
        let all = all.into_iter().map(block).collect();
        let mut blocks = Blocks { all, apart, links, implied: 0 };
        blocks.leave_out();
        blocks.put_together();
        blocks
    }

    /// Drops each link that a longer way says as well.
    fn leave_out(&mut self) {
        let mut uses = vec![Vec::new(); self.all.len()];
        self.links.keys().for_each(|(from, to)| uses[*from].push(*to));
        let mut below: Vec<HashSet<usize>> = vec![HashSet::new(); self.all.len()];
        // Everything below is known, going backwards.
        for at in (0..self.all.len()).rev() {
            let reached = uses[at].iter().flat_map(|to| below[*to].iter().copied().chain([*to]));
            below[at] = reached.collect();
        }
        let before = self.links.len();
        self.links.retain(|(from, to), _| !uses[*from].iter().any(|over| below[*over].contains(to)));
        self.implied = before - self.links.len();
    }

    /// Makes one block of those with the same links. None of them can use another one of them, so nothing leads back.
    fn put_together(&mut self) {
        let mut linked: Vec<[Vec<usize>; 2]> = vec![Default::default(); self.all.len()];
        for (from, to) in self.links.keys() {
            linked[*from][0].push(*to);
            linked[*to][1].push(*from);
        }
        let mut alike: BTreeMap<[Vec<usize>; 2], Vec<usize>> = BTreeMap::new();
        for (at, links) in linked.into_iter().enumerate().filter(|(at, _)| !self.all[*at].is_loop) {
            alike.entry(links).or_default().push(at);
        }
        let mut groups: Vec<Vec<usize>> = (0..self.all.len()).map(|at| vec![at]).collect();
        for same in alike.into_values().filter(|same| same.len() >= ALIKE) {
            same.iter().for_each(|at| groups[*at].clear());
            // What uses them is before the first of them, and what they use behind the last one.
            let first = same[0];
            groups[first] = same;
        }
        groups.retain(|group| !group.is_empty());
        self.links = joined(std::mem::take(&mut self.links).into_iter(), &groups, self.all.len());
        let block = |group: &Vec<usize>| Block {
            parts: group.iter().flat_map(|at| self.all[*at].parts.iter().copied()).collect(),
            is_loop: self.all[group[0]].is_loop,
        };
        self.all = groups.iter().map(block).collect();
    }

    fn draw(&self, one: [f32; 2], room: f32, layout: &mut Layout) {
        layout.implied = self.implied;
        layout.too_many = self.links.len() > MOST;
        let none = BTreeMap::new();
        let drawn = if layout.too_many { &none } else { &self.links };
        let columns: Vec<usize> =
            self.all.iter().map(|block| columns(block.parts.len(), one[0], room)).collect();
        let sizes = self.all.iter().zip(&columns);
        let sizes: Vec<[f32; 2]> =
            sizes.map(|(block, columns)| size(block.parts.len(), *columns, one)).collect();

        let levels = levels(&self.links, self.all.len());
        let mut rows = Rows::fitting(&levels, &sizes, drawn, one[0], room);
        let width = rows.width().max(room);
        rows.place(width);
        let heights = rows.heights();
        layout.size = [width, heights.last().map_or(0.0, |row| row.end)];
        layout.lines = rows.lines(&heights);
        self.place_boxes(&rows, &heights, &columns, one, layout);
    }

    /// Puts the boxes and frames where the rows have their blocks. `columns` is how many each block has.
    fn place_boxes(
        &self,
        rows: &Rows,
        heights: &[Range<f32>],
        columns: &[usize],
        one: [f32; 2],
        layout: &mut Layout,
    ) {
        for (row, height) in rows.rows.iter().zip(heights) {
            for slot in row.iter().map(|at| &rows.slots[*at]) {
                let Some(at) = slot.block else { continue };
                let [x, y] = [slot.left(), height.start];
                let Block { parts, is_loop } = &self.all[at];
                if let [part] = parts[..] {
                    layout.boxes[part] = [x, y];
                    continue;
                }
                for (i, part) in parts.iter().enumerate() {
                    layout.boxes[*part] = in_grid(i, columns[at], one, [x + PADDING, y + PADDING + WORDS]);
                }
                let (size, boxes, is_loop) = (slot.size, parts.len(), *is_loop);
                layout.frames.push(Frame { place: [x, y], size, boxes, is_loop });
            }
        }
    }
}

/// The links between groups. `count` is how many there are in all of them.
fn joined(
    links: impl Iterator<Item = ((usize, usize), usize)>,
    groups: &[Vec<usize>],
    count: usize,
) -> BTreeMap<(usize, usize), usize> {
    let mut group_of = vec![0; count];
    for (at, group) in groups.iter().enumerate() {
        group.iter().for_each(|one| group_of[*one] = at);
    }
    let mut joined = BTreeMap::new();
    for ((from, to), things) in links {
        let (from, to) = (group_of[from], group_of[to]);
        if from != to {
            *joined.entry((from, to)).or_default() += things;
        }
    }
    joined
}

/// How far down each block is: right below the last one that uses it. What nothing uses is right above the first
/// thing it uses, not all the way up.
fn levels(links: &BTreeMap<(usize, usize), usize>, blocks: usize) -> Vec<usize> {
    let mut levels = vec![0; blocks];
    let mut is_used = vec![false; blocks];
    // In the order of what uses the others, whose own level is known by then.
    for (from, to) in links.keys() {
        levels[*to] = levels[*to].max(levels[*from] + 1);
        is_used[*to] = true;
    }
    for at in (0..blocks).filter(|at| !is_used[*at]) {
        let first = links.range((at, 0)..(at + 1, 0)).map(|((_, to), _)| levels[*to]).min();
        levels[at] = first.map_or(0, |first| first - 1);
    }
    levels
}

fn columns(boxes: usize, width: f32, room: f32) -> usize {
    // Wider than high, and a few in one row.
    let wanted = ((boxes as f32 * 2.0).sqrt().ceil() as usize).max(4);
    boxes.min(wanted).min(fitting(width, room - 2.0 * PADDING))
}

/// Of a block, with its frame if it has one.
fn size(boxes: usize, columns: usize, one: [f32; 2]) -> [f32; 2] {
    if boxes == 1 {
        return one;
    }
    let rows = boxes.div_ceil(columns);
    [height(columns, one[0]) + 2.0 * PADDING, height(rows, one[1]) + 2.0 * PADDING + WORDS]
}

/// Puts each level into one row, or into several if it is wider than `limit`.
fn in_rows(levels: &[usize], sizes: &[[f32; 2]], limit: f32) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for level in 0..=levels.iter().copied().max().unwrap_or(0) {
        let mut filled = f32::INFINITY;
        for at in (0..sizes.len()).filter(|at| levels[*at] == level) {
            if filled + sizes[at][0] > limit {
                rows.push(Vec::new());
                filled = 0.0;
            }
            filled += sizes[at][0] + GAP;
            let last = rows.len() - 1;
            rows[last].push(at);
        }
    }
    rows
}

/// A place in a row: a block, or the lane of a line that passes.
struct Slot {
    block: Option<usize>,
    size: [f32; 2],
    /// Its middle.
    x: f32,
    /// What it is linked with in the row above and in the one below.
    up: Vec<usize>,
    down: Vec<usize>,
}

impl Slot {
    fn new(block: Option<usize>, size: [f32; 2]) -> Slot {
        Slot { block, size, x: 0.0, up: Vec::new(), down: Vec::new() }
    }

    fn left(&self) -> f32 {
        self.x - self.size[0] / 2.0
    }
}

struct Rows {
    /// Blocks have the same places here.
    slots: Vec<Slot>,
    rows: Vec<Vec<usize>>,
    /// The slots each line goes through, and for how many things it stands.
    ways: Vec<(Vec<usize>, usize)>,
}

impl Rows {
    /// Rows that aren't wider than `room`, if boxes of this `width` allow that.
    fn fitting(
        levels: &[usize],
        sizes: &[[f32; 2]],
        drawn: &BTreeMap<(usize, usize), usize>,
        width: f32,
        room: f32,
    ) -> Rows {
        // Lanes take room, too, so a row may have to end earlier.
        let mut limit = room;
        let mut rows = Rows::new(levels, sizes, drawn, limit);
        while rows.width() > room && limit > 2.0 * width {
            limit -= width / 2.0;
            rows = Rows::new(levels, sizes, drawn, limit);
        }
        rows
    }

    /// The blocks of a row take at most `limit`, but the lanes between them come on top.
    fn new(
        levels: &[usize],
        sizes: &[[f32; 2]],
        drawn: &BTreeMap<(usize, usize), usize>,
        limit: f32,
    ) -> Rows {
        let slots = sizes.iter().enumerate().map(|(at, size)| Slot::new(Some(at), *size)).collect();
        let mut rows = Rows { slots, rows: in_rows(levels, sizes, limit), ways: Vec::new() };
        let row_of = rows.row_of();
        for ((from, to), things) in drawn {
            let way = rows.connect(*from, *to, row_of[*from] + 1..row_of[*to]);
            rows.ways.push((way, *things));
        }
        rows.order();
        rows
    }

    /// Links two blocks, with a lane in each row `between` them. Returns the slots on the way.
    fn connect(&mut self, from: usize, to: usize, between: Range<usize>) -> Vec<usize> {
        let mut way = vec![from];
        for row in &mut self.rows[between] {
            row.push(self.slots.len());
            way.push(self.slots.len());
            self.slots.push(Slot::new(None, [LANE, 0.0]));
        }
        way.push(to);
        for pair in way.windows(2) {
            self.slots[pair[0]].down.push(pair[1]);
            self.slots[pair[1]].up.push(pair[0]);
        }
        way
    }

    /// The row that each slot is in.
    fn row_of(&self) -> Vec<usize> {
        let mut row_of = vec![0; self.slots.len()];
        for (row, slots) in self.rows.iter().enumerate() {
            slots.iter().for_each(|at| row_of[*at] = row);
        }
        row_of
    }

    /// Finds an order in each row in which few lines cross.
    fn order(&mut self) {
        const PASSES: usize = 16;
        (0..self.rows.len()).for_each(|row| self.count(row));
        let mut best = (self.crossings(), self.rows.clone());
        for pass in 0..PASSES {
            if best.0 == 0 {
                break;
            }
            let goes_down = pass % 2 == 0;
            for row in self.one_way(goes_down) {
                let slots = &self.slots;
                let want = |at: &usize| slots[*at].middle(slots, goes_down).unwrap_or(slots[*at].x);
                let mut order: Vec<(f32, usize)> = self.rows[row].iter().map(|at| (want(at), *at)).collect();
                order.sort_by(|a, b| a.0.total_cmp(&b.0));
                self.rows[row] = order.into_iter().map(|(_, at)| at).collect();
                self.count(row);
            }
            let crossings = self.crossings();
            if crossings < best.0 {
                best = (crossings, self.rows.clone());
            }
        }
        self.rows = best.1;
    }

    /// All rows, from the top or from the bottom.
    fn one_way(&self, goes_down: bool) -> Vec<usize> {
        let rows = 0..self.rows.len();
        if goes_down { rows.collect() } else { rows.rev().collect() }
    }

    /// Notes the place in the row, from its middle on.
    fn count(&mut self, row: usize) {
        let middle = (self.rows[row].len() - 1) as f32 / 2.0;
        self.rows[row].iter().enumerate().for_each(|(i, at)| self.slots[*at].x = i as f32 - middle);
    }

    fn crossings(&self) -> usize {
        let in_row = |row: &Vec<usize>| {
            let ends = row.iter().flat_map(|at| {
                let slot = &self.slots[*at];
                slot.down.iter().map(|down| (slot.x, self.slots[*down].x))
            });
            let ends: Vec<(f32, f32)> = ends.collect();
            let crossing = |(i, a): (usize, &(f32, f32))| {
                ends[i + 1..].iter().filter(|b| (a.0 - b.0) * (a.1 - b.1) < 0.0).count()
            };
            ends.iter().enumerate().map(crossing).sum::<usize>()
        };
        self.rows.iter().map(in_row).sum()
    }

    /// How far the middle of each slot is from that of the first one, when none is further away than needed.
    fn offsets(&self, row: &[usize]) -> Vec<f32> {
        let mut offsets = vec![0.0];
        for pair in row.windows(2) {
            let [a, b] = [&self.slots[pair[0]], &self.slots[pair[1]]];
            let gap = match (a.block, b.block) {
                (Some(_), Some(_)) => GAP,
                (None, None) => LANE / 3.0,
                _ => LANE,
            };
            offsets.push(offsets.last().copied().unwrap_or(0.0) + (a.size[0] + b.size[0]) / 2.0 + gap);
        }
        offsets
    }

    fn width(&self) -> f32 {
        let width = |row: &Vec<usize>| {
            let ends = [row[0], row[row.len() - 1]].map(|at| self.slots[at].size[0] / 2.0);
            self.offsets(row).last().copied().unwrap_or(0.0) + ends[0] + ends[1]
        };
        self.rows.iter().map(width).fold(0.0, f32::max)
    }

    /// Moves each slot as near to what it is linked with as the others in its row allow.
    fn place(&mut self, width: f32) {
        const PASSES: usize = 24;
        /// The last ones look both ways.
        const BOTH: usize = 20;
        (0..self.rows.len()).for_each(|row| self.settle(row, width, |_, _| width / 2.0));
        for pass in 0..PASSES {
            let goes_down = pass % 2 == 0;
            for row in self.one_way(goes_down) {
                self.settle(row, width, |slots, at| {
                    let slot: &Slot = &slots[at];
                    let near = slot.middle(slots, goes_down);
                    let other = slot.middle(slots, !goes_down).filter(|_| pass >= BOTH);
                    match (near, other) {
                        (Some(near), Some(other)) => (near + other) / 2.0,
                        (near, other) => near.or(other).unwrap_or(slot.x),
                    }
                });
            }
        }
    }

    /// Slots that push each other move as one, to the mean of what they want.
    fn settle(&mut self, row: usize, width: f32, want: impl Fn(&[Slot], usize) -> f32) {
        struct Run {
            sum: f32,
            weight: f32,
            slots: usize,
        }
        let row = &self.rows[row];
        let offsets = self.offsets(row);
        let mut runs: Vec<Run> = Vec::new();
        for (at, offset) in row.iter().zip(&offsets) {
            // Straight lanes look calm.
            let weight = if self.slots[*at].block.is_some() { 1.0 } else { 2.0 };
            let mut run = Run { sum: (want(&self.slots, *at) - offset) * weight, weight, slots: 1 };
            while let Some(before) = runs.pop_if(|before| before.sum / before.weight > run.sum / run.weight) {
                run.sum += before.sum;
                run.weight += before.weight;
                run.slots += before.slots;
            }
            runs.push(run);
        }
        let ends = [row[0], row[row.len() - 1]].map(|at| self.slots[at].size[0] / 2.0);
        let least = ends[0];
        let most = (width - ends[1] - offsets.last().copied().unwrap_or(0.0)).max(least);
        let starts = runs.iter().flat_map(|run| {
            let start = (run.sum / run.weight).clamp(least, most);
            std::iter::repeat_n(start, run.slots)
        });
        for ((at, offset), start) in row.iter().zip(&offsets).zip(starts) {
            self.slots[*at].x = start + offset;
        }
    }

    /// Where each row begins and ends.
    fn heights(&self) -> Vec<Range<f32>> {
        let mut top = 0.0;
        let row = |row: &Vec<usize>| {
            let slots = row.iter().map(|at| &self.slots[*at]);
            let bottom = top + slots.clone().map(|slot| slot.size[1]).fold(0.0, f32::max);
            let far =
                slots.flat_map(|slot| slot.down.iter().map(|down| (slot.x - self.slots[*down].x).abs()));
            let rise = (RISE.start + far.fold(0.0, f32::max) / 14.0).min(RISE.end);
            let height = top..bottom;
            top = bottom + if self.ways.is_empty() { GAP } else { rise };
            height
        };
        self.rows.iter().map(row).collect()
    }

    fn lines(&self, heights: &[Range<f32>]) -> Vec<Line> {
        let row_of = self.row_of();
        let line = |(way, things): &(Vec<usize>, usize)| {
            let first = &heights[row_of[way[0]]];
            let x = self.port(way[0], way[1], true);
            // Not all boxes in a row are as high as the row.
            let start = first.start + self.slots[way[0]].size[1];
            let mut path = Path::new().move_to([x, start]).line_to([x, first.end]);
            let mut tip = [x, first.end];
            for pair in way.windows(2) {
                let [from, to] = [self.port(pair[0], pair[1], true), self.port(pair[1], pair[0], false)];
                let (above, row) = (&heights[row_of[pair[0]]], &heights[row_of[pair[1]]]);
                let is_lane = self.slots[pair[1]].block.is_none();
                let end = if is_lane { row.start } else { row.start - TIP };
                let bend = (row.start - above.end) / 2.0;
                path = path.cubic_to([from, above.end + bend], [to, end - bend], [to, end]);
                if is_lane {
                    path = path.line_to([to, row.end]);
                }
                tip = [to, row.start];
            }
            Line { path, tip, width: 1.0 + (*things as f32).log2() * 0.5 }
        };
        self.ways.iter().map(line).collect()
    }

    /// Where the line to `other` leaves or reaches a slot. Several are next to each other, in the order of where they
    /// go.
    fn port(&self, at: usize, other: usize, goes_down: bool) -> f32 {
        let slot = &self.slots[at];
        if slot.block.is_none() {
            return slot.x;
        }
        let mut all = if goes_down { slot.down.clone() } else { slot.up.clone() };
        all.sort_by(|a, b| self.slots[*a].x.total_cmp(&self.slots[*b].x));
        let place = all.iter().position(|one| *one == other).unwrap_or(0) + 1;
        slot.left() + slot.size[0] * place as f32 / (all.len() + 1) as f32
    }
}

impl Slot {
    /// The middle of what it is linked with above, or below.
    fn middle(&self, slots: &[Slot], above: bool) -> Option<f32> {
        let linked = if above { &self.up } else { &self.down };
        let sum: f32 = linked.iter().map(|at| slots[*at].x).sum();
        (!linked.is_empty()).then(|| sum / linked.len() as f32)
    }
}

#[cfg(test)]
mod tests {
    use sidestack_core::map::{Part, Scope};

    use super::*;

    const ONE: [f32; 2] = [100.0, 50.0];

    /// Groups have to be in the order that a picture has them.
    fn picture(groups: &[&[usize]], arrows: &[(usize, usize)]) -> Picture {
        let part = |at: usize| Part {
            scope: Scope::Module(at.to_string()),
            name: at.to_string(),
            about: String::new(),
            modules: vec![at],
            lines: 1,
        };
        Picture {
            parts: (0..groups.iter().map(|group| group.len()).sum()).map(part).collect(),
            arrows: arrows.iter().map(|(from, to)| Arrow { from: *from, to: *to, things: 1 }).collect(),
            groups: groups.iter().map(|group| group.to_vec()).collect(),
            ..Picture::default()
        }
    }

    /// Boxes next to each other don't touch, and all are in the picture.
    fn check(layout: &Layout) {
        for (i, a) in layout.boxes.iter().enumerate() {
            let is_inside = a[0] >= -0.01
                && a[1] >= -0.01
                && a[0] + ONE[0] <= layout.size[0] + 0.01
                && a[1] + ONE[1] <= layout.size[1] + 0.01;
            assert!(is_inside, "{a:?} in {:?}", layout.size);
            for b in &layout.boxes[..i] {
                let is_apart = (a[0] - b[0]).abs() >= ONE[0] || (a[1] - b[1]).abs() >= ONE[1];
                assert!(is_apart, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn each_box_is_above_what_it_uses() {
        // 0 uses 1 and 2, both use 3, and 0 uses 3 itself.
        let picture = picture(&[&[0], &[1], &[2], &[3]], &[(0, 1), (0, 2), (1, 3), (2, 3), (0, 3)]);
        let layout = layout(&picture, ONE, 400.0);
        check(&layout);
        let tops: Vec<f32> = layout.boxes.iter().map(|at| at[1]).collect();
        assert!(tops[0] < tops[1] && tops[1] == tops[2] && tops[2] < tops[3], "{tops:?}");
        assert_eq!((layout.lines.len(), layout.implied, layout.apart), (4, 1, None));
        // The first and the last one are in the middle of the others.
        assert!((layout.boxes[0][0] - layout.boxes[3][0]).abs() < 1.0, "{:?}", layout.boxes);
        for line in &layout.lines {
            assert!(tops.iter().any(|top| (line.tip[1] - top).abs() < 0.01), "it ends at a box");
        }
    }

    #[test]
    fn boxes_that_need_each_other_share_a_frame() {
        let picture = picture(&[&[0], &[1, 2, 3], &[4], &[5]], &[(0, 1), (1, 2), (2, 3), (3, 1), (3, 4)]);
        let layout = layout(&picture, ONE, 500.0);
        check(&layout);
        let [Frame { place: [x, y], size: [width, height], boxes: 3, is_loop: true }] = layout.frames[..]
        else {
            panic!("{:?}", layout.frames)
        };
        for at in &layout.boxes[1..4] {
            assert!(at[0] > x && at[1] > y && at[0] + ONE[0] < x + width && at[1] + ONE[1] < y + height);
        }
        assert_eq!(layout.lines.len(), 2, "inside of a frame, there are none");
        // The last box has no link.
        assert!(layout.apart.is_some_and(|apart| apart > layout.boxes[4][1] && apart < layout.boxes[5][1]));
    }

    #[test]
    fn boxes_with_the_same_links_share_a_frame_and_its_lines() {
        // All of 0 to 5 use 6. That uses 7 and 8, which are too few for a frame, and only 5 uses 9.
        let arrows: Vec<(usize, usize)> =
            (0..6).map(|from| (from, 6)).chain([(5, 9), (6, 7), (6, 8)]).collect();
        let groups: Vec<[usize; 1]> = (0..10).map(|at| [at]).collect();
        let groups: Vec<&[usize]> = groups.iter().map(<[usize; 1]>::as_slice).collect();
        let layout = layout(&picture(&groups, &arrows), ONE, 500.0);
        check(&layout);
        let [Frame { place, size, boxes: 5, is_loop: false }] = layout.frames[..] else {
            panic!("{:?}", layout.frames)
        };
        assert!(layout.boxes[..5].iter().all(|at| at[0] > place[0] && at[1] < place[1] + size[1]));
        assert_eq!(layout.lines.len(), 5);
        // Five of them say the same, and a thicker line is for more.
        let widths: Vec<f32> = layout.lines.iter().map(|line| line.width).collect();
        assert!(widths[0] > 2.0 && widths[1..].iter().all(|width| *width == 1.0), "{widths:?}");
        assert!(layout.boxes[6][1] > place[1] + size[1]);
    }

    #[test]
    fn a_row_ends_where_there_is_no_room() {
        // One uses all others, and each of those one of its own.
        let count = 13;
        let groups: Vec<[usize; 1]> = (0..count).map(|at| [at]).collect();
        let groups: Vec<&[usize]> = groups.iter().map(<[usize; 1]>::as_slice).collect();
        let arrows: Vec<(usize, usize)> = (1..7).flat_map(|to| [(0, to), (to, to + 6)]).collect();
        for room in [50.0, 130.0, 350.0, 2000.0] {
            let layout = layout(&picture(&groups, &arrows), ONE, room);
            check(&layout);
            assert!(layout.size[0] <= room.max(330.0), "{:?} for {room}", layout.size);
        }
    }

    #[test]
    fn too_many_lines_are_not_drawn() {
        let groups: Vec<[usize; 1]> = (0..18).map(|at| [at]).collect();
        let groups: Vec<&[usize]> = groups.iter().map(<[usize; 1]>::as_slice).collect();
        // Each of nine uses all but one of the other nine.
        let arrows = (0..9).flat_map(|from| (9..18).map(move |to| (from, to)));
        let arrows: Vec<(usize, usize)> = arrows.filter(|(from, to)| from + 9 != *to).collect();
        let layout = layout(&picture(&groups, &arrows), ONE, 800.0);
        check(&layout);
        assert!(layout.too_many && layout.lines.is_empty());
        assert_eq!(super::layout(&Picture::default(), ONE, 800.0).size, [800.0, 0.0]);
    }
}
