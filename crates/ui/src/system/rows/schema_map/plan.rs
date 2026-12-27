//! Where everything on a `SchemaMap` stands: the blocks and their layers, the
//! lines between them, and the size of the whole. Numbers only.
//!
//! The one rule: everything stands on the grid's crossings. The middle and the
//! corners of every block, and every bend of every line, are whole cells; a
//! [`Cell`] is a pair of whole numbers, so nothing else can be written down.
//! `a` runs to the lower right, `b` to the lower left, two pixels across for
//! one down. Heights go straight up from the grid's plane, which cuts every
//! block between two layers, in the middle or half a layer under it.
//!
//! Tables this one points to stand on the right, tables that point to it on
//! the left; the left half is the right one with `a` and `b` exchanged. The
//! table in the middle and the related ones are the same [`Block`]. A line ends
//! where it reaches a block's outline, so it never runs over its words.
//!
//! Not here: colours, text and strokes (`paint`), what is chosen and how far
//! the columns are scrolled (`schema_map`).

use std::collections::HashSet;

use gpui_kit::SharedString;

use super::{MapColumn, MapRead, MapRelation, MapTable, Side, column_names};

/// Half a cell's width in design pixels: a cell is 32 by 16.
pub(super) const CELL: f32 = 16.;
/// How far a grid line goes down for each pixel across.
pub(super) const LEAN: f32 = 0.5;
/// One layer's height: the app's compact row.
pub(super) const LAYER: f32 = 22.;

/// Tables with more columns than this scroll.
pub(super) const ALL_COLUMNS: usize = 20;
/// The columns in sight of a table that scrolls: never fewer than of one that
/// doesn't. With the words over and under them it has two layers more,
/// wherever it is scrolled to. The places leave room for any height: none is
/// over or under the middle table.
pub(super) const WINDOW: usize = ALL_COLUMNS;
/// The columns in sight of a related table that has more than one over this;
/// with the line that counts the rest, six layers. The places ([`places`])
/// have room for no more.
const SOME_COLUMNS: usize = 5;
/// The related tables there is a place for, both sides together. All of them
/// fit a pane of 1,150 by 700 at the least zoom.
const PLACES: usize = 40;
/// And on one side, when the other has few: as far as that zoom shows.
const PLACES_OF_A_SIDE: usize = FIRST.len() + 32;

/// Half a footprint's side, in cells.
const HALF: i32 = 4;
const OTHER_HALF: i32 = 3;
/// Kept clear around the drawing.
const MARGIN: f32 = 24.;

/// A crossing of the grid.
pub(super) type Cell = (i32, i32);
/// Any point of the plane, in cells.
pub(super) type Spot = (f32, f32);

fn spot((a, b): Cell) -> Spot {
    (a as f32, b as f32)
}

/// The columns in sight: the first, and how many.
pub(super) fn window_of(columns: usize, top: usize) -> (usize, usize) {
    if columns <= ALL_COLUMNS { (0, columns) } else { (top.min(columns - WINDOW), WINDOW) }
}

/// How many of a side's tables get a place of their own, and how many share
/// the last one. Half of all places are each side's for certain; what the
/// `other` side leaves of its half, this one may take.
pub(super) fn placed(tables: usize, other: usize) -> (usize, usize) {
    let room = (PLACES - other.min(PLACES / 2)).min(PLACES_OF_A_SIDE);
    if tables <= room { (tables, 0) } else { (room - 1, tables - (room - 1)) }
}

/// A point of the plane in design pixels from the middle of the map.
pub(super) fn flat((a, b): Spot) -> (f32, f32) {
    ((a - b) * CELL, (a + b) * CELL * LEAN)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mark {
    Primary,
    Foreign,
}

/// One layer: a name on the left face, a type or a few words on the right one.
#[derive(Clone, Default)]
pub(super) struct Layer {
    pub mark: Option<Mark>,
    pub left: SharedString,
    pub right: SharedString,
    /// Words about what is not in sight, not a column.
    pub words: bool,
    /// How strong the words are: 1 in full.
    pub ink: f32,
    /// A column that ties two tables: in a related table always, in the
    /// middle one those of the relation chosen.
    pub lit: bool,
    /// Every other one: rows are followed from a name to its type by it.
    pub striped: bool,
}

impl Layer {
    /// The `n`th of its table's columns, or of the rows shown of it.
    fn nth(self, n: usize) -> Self {
        Self { striped: n % 2 == 1, ..self }
    }

    fn column(column: &MapColumn, foreign: bool, lit: bool) -> Self {
        let mark = if column.primary {
            Some(Mark::Primary)
        } else if foreign || column.foreign {
            Some(Mark::Foreign)
        } else {
            None
        };
        Self { mark, left: column.name.clone(), right: column.type_name.clone(), words: false, ink: 1., lit, striped: false }
    }

    fn words(left: impl Into<SharedString>, right: impl Into<SharedString>) -> Self {
        Self { left: left.into(), right: right.into(), words: true, ink: 1., ..Default::default() }
    }
}

/// A block with a layer for each row it shows and no other. The plane falls
/// between two of them, in the middle or, with an odd number, half a layer
/// under it: the odd one stands over the plane. A single one stands on it.
pub(super) struct Block {
    pub at: Cell,
    /// Half its footprint's side, in cells.
    pub half: i32,
    /// On the top face: the table's name, and a few words under it.
    pub name: SharedString,
    pub note: SharedString,
    /// From the top.
    pub layers: Vec<Layer>,
}

impl Block {
    pub fn is_main(&self) -> bool {
        self.half == HALF
    }

    fn is_column(&self, ix: usize) -> bool {
        self.layers.get(ix).is_some_and(|layer| !layer.words && !layer.left.is_empty())
    }

    /// How far it stands over the plane.
    pub fn over(&self) -> f32 {
        self.layers.len().div_ceil(2) as f32 * LAYER
    }

    /// How far it hangs under the plane: as much, or a layer less.
    pub fn under(&self) -> f32 {
        (self.layers.len() / 2) as f32 * LAYER
    }

    /// The top of layer `ix`, from the plane.
    pub fn top_of(&self, ix: usize) -> f32 {
        self.over() - ix as f32 * LAYER
    }

    pub fn middle(&self) -> (f32, f32) {
        flat(spot(self.at))
    }

    /// One face's width in design pixels, and how far it goes down over it.
    pub fn face(&self) -> (f32, f32) {
        let wide = 2. * self.half as f32 * CELL;
        (wide, wide * LEAN)
    }

    /// The box around it: left, top, right, bottom.
    pub fn frame(&self) -> (f32, f32, f32, f32) {
        let ((x, y), (wide, down)) = (self.middle(), self.face());
        (x - wide, y - down - self.over(), x + wide, y + down + self.under())
    }

    /// The top and the bottom of its outline as drawn, `across` from its
    /// middle to either side.
    fn span(&self, across: f32) -> (f32, f32) {
        let ((_, y), (_, down)) = (self.middle(), self.face());
        let half = down - across * LEAN;
        (y - half - self.over(), y + half + self.under())
    }

    /// What of it is drawn at a point: `None` beside it, else the layer whose
    /// faces are there (none on the top face).
    fn hit(&self, (px, py): (f32, f32)) -> Option<Option<usize>> {
        let across = (px - self.middle().0).abs();
        let (top, bottom) = self.span(across);
        if across >= self.face().0 || py <= top || py >= bottom {
            return None;
        }
        // From the top face's front edge down.
        let faces = bottom - self.over() - self.under();
        Some((py > faces).then(|| (((py - faces) / LAYER) as usize).min(self.layers.len() - 1)))
    }

    /// Whether this point of the plane lies inside its outline as drawn, with
    /// a little air around it.
    fn covers(&self, spot: Spot) -> bool {
        const AIR: f32 = 2.;
        let (px, py) = flat(spot);
        let across = (px - self.middle().0).abs();
        let (top, bottom) = self.span(across);
        across < self.face().0 + AIR && py > top - AIR && py < bottom + AIR
    }
}

/// A related table, or the one place that stands for the rest.
pub(super) struct Other {
    pub side: Side,
    /// Its place in the side's list; `None` for the rest.
    pub which: Option<usize>,
    pub block: Block,
    /// It and its keys, as a screen reader names it.
    pub said: SharedString,
}

pub(super) struct Line {
    /// The related table it belongs to; `None` for the table itself.
    pub of: Option<(Side, Option<usize>)>,
    /// In the plane, from the table that holds the key to the one it points
    /// to, between their outlines.
    pub path: Vec<Spot>,
}

impl Line {
    fn new(of: Option<(Side, Option<usize>)>, way: &[Cell], from: &Block, to: &Block) -> Self {
        let mut path: Vec<Spot> = way.iter().copied().map(spot).collect();
        trim(&mut path, to);
        path.reverse();
        trim(&mut path, from);
        path.reverse();
        Self { of, path }
    }
}

/// Takes from the end of `path` what lies inside `block`'s outline.
fn trim(path: &mut Vec<Spot>, block: &Block) {
    while let [.., from, to] = path.as_slice() {
        let (from, to) = (*from, *to);
        let steps = 200;
        let at = |n: i32| {
            let share = n as f32 / steps as f32;
            (to.0 + (from.0 - to.0) * share, to.1 + (from.1 - to.1) * share)
        };
        path.pop();
        if let Some(end) = (0..steps).map(at).find(|p| !block.covers(*p)) {
            path.push(end);
            return;
        }
        if path.len() < 2 {
            // Two blocks that touch: a stroke of nothing.
            path.push(from);
            return;
        }
    }
}

pub(super) struct Plan {
    pub main: Block,
    pub others: Vec<Other>,
    pub lines: Vec<Line>,
    /// Keys that point to the table itself, in words over it: the middle of
    /// each line, in design pixels.
    pub notes: Vec<((f32, f32), SharedString)>,
    pub scrolls: bool,
    /// The table and the columns in sight, for a screen reader.
    pub said_of_main: SharedString,
    pub said_of_columns: SharedString,
    /// Half the map's width and height: the table is always in the middle.
    pub half: (f32, f32),
}

/// Whose block it is: the table's own (`None`), or a related one's.
pub(super) type Whose = Option<(Side, Option<usize>)>;

/// What the pointer is on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pointed {
    pub block: Whose,
    /// The layer, while it is a column's.
    pub column: Option<usize>,
}

/// A place on the right side: its middle, and the way to it from the table.
type Place = (Cell, Vec<Cell>);

/// The first places on the right: up, down, across, then further up and down.
/// Far enough apart that no two of the tallest blocks touch, with a way
/// between them for each line. The way across arrives two cells beside the
/// middle, where its last stretch has room for a bend and an arrow head.
const FIRST: [(Cell, &[Cell]); 5] = [
    ((0, -17), &[(0, 0), (0, -17)]),
    ((17, 0), &[(0, 0), (17, 0)]),
    ((16, -16), &[(0, 0), (9, 0), (9, -8), (14, -8), (14, -16)]),
    ((0, -30), &[(0, 0), (0, -9), (8, -9), (8, -30), (0, -30)]),
    ((30, 0), &[(0, 0), (9, 0), (9, -8), (30, -8), (30, 0)]),
];

/// Further out, blocks stand in the squares of a wider grid, [`SQUARE`] cells
/// each: how many squares down the right and up it. The nearest come first.
/// Each is followed by its mirror image under the middle table, but for the
/// two straight across from it, which are their own.
const OUTWARD: [(i32, i32); 17] = [
    (1, 2),
    (-1, 2),
    (0, 3),
    (-1, 3),
    (2, 2),
    (1, 3),
    (0, 4),
    (-2, 3),
    (-1, 4),
    (2, 3),
    (1, 4),
    (0, 5),
    (-2, 4),
    (-1, 5),
    (3, 3),
    (2, 4),
    (1, 5),
];

/// The tallest blocks in squares side by side stand 24 px apart, and a line
/// between them keeps 14 px from both.
const SQUARE: i32 = 16;

/// The places on the right, in the order they are taken: the same for any
/// number of tables, so one more never moves the others.
fn places() -> impl Iterator<Item = Place> {
    let first = FIRST.into_iter().map(|(at, way)| (at, way.to_vec()));
    let outward = OUTWARD.into_iter().flat_map(|(down, up)| {
        let above = further(down, up);
        // Up and down change places.
        let under = |(a, b): Cell| (-b, -a);
        let below = (down != up).then(|| (under(above.0), above.1.iter().copied().map(under).collect()));
        std::iter::once(above).chain(below)
    });
    first.chain(outward)
}

/// A place in the upper half. Its line leaves the table with all the others
/// of that half, along one trunk that runs outward between the first two files
/// of squares. The blocks beside the trunk have a branch straight to them; for
/// the others a branch turns off between two rows. So lines that have parted
/// never meet again, and none crosses another.
fn further(down: i32, up: i32) -> Place {
    const TRUNK: i32 = SQUARE / 2;
    let (a, b) = (down * SQUARE, -up * SQUARE);
    let mut way = vec![(0, 0), (0, -TRUNK - 1), (TRUNK, -TRUNK - 1)];
    match down {
        0 | 1 => way.push((TRUNK, b)),
        // On the near side of its row, or on the far one.
        2.. => way.extend([(TRUNK, b + TRUNK), (a, b + TRUNK)]),
        _ => way.extend([(TRUNK, b - TRUNK), (a, b - TRUNK)]),
    }
    way.push((a, b));
    ((a, b), way)
}

/// Behind the table, from its right side to its left one; beside the lines to
/// its middle, so that no arrow lands on another.
const ROUND: [Cell; 5] = [(-2, 0), (-2, -12), (-12, -12), (-12, -2), (0, -2)];

impl Plan {
    pub fn new(map: &MapTable, top: usize, chosen: Option<(Side, usize)>) -> Self {
        let relation = chosen.and_then(|(side, ix)| Some((side, map.side(side).get(ix)?)));
        let lit: Vec<&str> = relation.iter().flat_map(|(side, r)| r.keys.iter().flat_map(move |k| column_names(side.here(k)))).collect();
        let main = main_block(map, top, &lit);
        let mut plan = Self {
            main,
            others: Vec::new(),
            lines: Vec::new(),
            notes: Vec::new(),
            scrolls: map.columns.len() > ALL_COLUMNS,
            said_of_main: map.stack_said(top).into(),
            said_of_columns: map.columns_said(top).into(),
            half: (0., 0.),
        };
        for side in [Side::Out, Side::In] {
            plan.add_side(map, side);
        }
        if !map.itself.is_empty() {
            plan.lines.push(Line::new(None, &ROUND, &plan.main, &plan.main));
            let over = plan.main.frame().1.min(flat(spot(ROUND[2])).1) - 14.;
            let count = map.itself.len();
            plan.notes.extend(map.itself.iter().enumerate().map(|(n, key)| {
                let up = (count - 1 - n) as f32 * 16.;
                ((0., over - up), SharedString::from(format!("{} → {}", key.from, key.to)))
            }));
        }
        plan.half = plan.around();
        plan
    }

    /// Every block, from the far ones to the near ones, as they are drawn.
    pub fn blocks(&self) -> Vec<(Whose, &Block)> {
        let mut all: Vec<(Whose, &Block)> = self.others.iter().map(|o| (Some((o.side, o.which)), &o.block)).collect();
        all.push((None, &self.main));
        all.sort_by_key(|(_, b)| b.at.0 + b.at.1);
        all
    }

    /// What is drawn at a point, in design pixels from the middle.
    pub fn at(&self, point: (f32, f32)) -> Option<Pointed> {
        self.blocks().into_iter().rev().find_map(|(whose, block)| {
            let layer = block.hit(point)?;
            Some(Pointed { block: whose, column: layer.filter(|ix| block.is_column(*ix)) })
        })
    }

    /// What of `pointed`, found on an earlier plan, is on this one.
    pub fn still(&self, pointed: Pointed) -> Option<Pointed> {
        let (_, block) = self.blocks().into_iter().find(|(whose, _)| *whose == pointed.block)?;
        Some(Pointed { column: pointed.column.filter(|ix| block.is_column(*ix)), ..pointed })
    }

    /// The column pointed at in words, in full where the drawing cuts it:
    /// "orders.total numeric(10,2)"; `far` off, where only names are drawn,
    /// the table: "customers, customer_id → id".
    pub fn said(&self, pointed: Pointed, far: bool) -> Option<String> {
        let (_, block) = self.blocks().into_iter().find(|(whose, _)| *whose == pointed.block)?;
        if far {
            return Some(format!("{}, {}", block.name, block.note));
        }
        let layer = block.layers.get(pointed.column?)?;
        Some(format!("{}.{} {}", block.name, layer.left, layer.right).trim_end().to_string())
    }

    fn add_side(&mut self, map: &MapTable, side: Side) {
        let relations = map.side(side);
        let (shown, more) = map.placed(side);
        let mut blocks: Vec<(Option<usize>, Block)> = relations.iter().take(shown).enumerate().map(|(ix, r)| (Some(ix), other_block(r, side))).collect();
        if more > 0 {
            blocks.push((None, rest_block(&relations[shown..])));
        }
        for ((which, mut block), (at, mut way)) in blocks.into_iter().zip(places()) {
            block.at = at;
            if side == Side::In {
                block.at = (at.1, at.0);
                // The key is on the other table: the line starts there.
                way = way.into_iter().rev().map(|(a, b)| (b, a)).collect();
            }
            let (from, to) = if side == Side::Out { (&self.main, &block) } else { (&block, &self.main) };
            self.lines.push(Line::new(Some((side, which)), &way, from, to));
            let said = match which {
                Some(ix) => map.said(side, ix),
                None if side == Side::Out => format!("{more} more tables that it points to: show the list"),
                None => format!("{more} more tables that point to it: show the list"),
            };
            self.others.push(Other { side, which, block, said: said.into() });
        }
    }

    fn around(&self) -> (f32, f32) {
        let (_, _, wide, tall) = self.main.frame();
        let (mut wide, mut tall) = (wide, tall);
        for (l, t, r, b) in self.others.iter().map(|o| o.block.frame()) {
            wide = wide.max(-l).max(r);
            tall = tall.max(-t).max(b);
        }
        for (x, y) in self.lines.iter().flat_map(|l| &l.path).map(|p| flat(*p)) {
            // Lines need less air than blocks.
            wide = wide.max(x.abs() - MARGIN * 0.75);
            tall = tall.max(y.abs() - MARGIN * 0.75);
        }
        for ((_, y), _) in &self.notes {
            tall = tall.max(10. - y);
        }
        (wide + MARGIN, tall + MARGIN)
    }
}

/// "8 columns, 5 relations".
fn summary(map: &MapTable) -> SharedString {
    let relations = map.out.iter().chain(&map.into).map(|r| r.keys.len()).sum::<usize>() + map.itself.len();
    let relations = match (map.relations_unread(), relations) {
        (Some(why), _) => why.to_string(),
        (None, 0) => "no relations".into(),
        (None, 1) => "1 relation".into(),
        (None, n) => format!("{n} relations"),
    };
    format!("{}, {relations}", map.columns_counted()).into()
}

/// The table's own block; a table with many columns has words over and under
/// the ones in sight.
fn main_block(map: &MapTable, top: usize, lit: &[&str]) -> Block {
    let total = map.columns.len();
    let (first, shown) = window_of(total, top);
    let scrolls = total > ALL_COLUMNS;
    let below = total - first - shown;
    let used = if scrolls { map.key_columns() } else { HashSet::new() };
    let mut rows = Vec::new();
    if scrolls {
        let words = if first == 0 { "from the first".to_string() } else { format!("{first} more above") };
        rows.push(Layer::words(words, keys_among(&map.columns[..first], &used)));
    }
    for (n, column) in map.columns.iter().enumerate().skip(first).take(shown) {
        // By its number in the table, so a stripe scrolls with its column.
        let mut layer = Layer::column(column, map.points_out(&column.name), lit.contains(&&*column.name)).nth(n);
        let (from_top, from_bottom) = (n - first, first + shown - 1 - n);
        // Only the last two before an end with more behind it, never the
        // columns of the relation chosen.
        let edge = [(first > 0).then_some(from_top), (below > 0).then_some(from_bottom)].into_iter().flatten().min();
        layer.ink = match edge {
            Some(0) if !layer.lit => 0.45,
            Some(1) if !layer.lit => 0.75,
            _ => 1.,
        };
        rows.push(layer);
    }
    if scrolls {
        let words = if below == 0 { "to the last".to_string() } else { format!("{below} more below") };
        rows.push(Layer::words(words, keys_among(&map.columns[first + shown..], &used)));
    }
    if rows.is_empty() {
        // Reading and failing are said on the top face, over a plain body.
        rows.push(if map.columns_read == MapRead::Done { Layer::words("no columns", "") } else { Layer::default() });
    }
    Block { at: (0, 0), half: HALF, name: map.table.clone(), note: summary(map), layers: rows }
}

/// Those of `columns` that a relation uses: "reviewer_id +2".
fn keys_among(columns: &[MapColumn], used: &HashSet<&str>) -> SharedString {
    let mut keys = columns.iter().filter(|c| used.contains(&*c.name)).map(|c| &c.name);
    let Some(first) = keys.next() else { return SharedString::default() };
    match keys.count() {
        0 => first.clone(),
        more => format!("{first} +{more}").into(),
    }
}

/// A related table: its columns in its own order, the key columns always
/// among them and lit, chosen or not, and how many more there are. A block
/// grown for a key of more columns than it shows would cover its neighbour's
/// words, so the last line says how many of those are left, and is lit.
fn other_block(relation: &MapRelation, side: Side) -> Block {
    let keys: Vec<&str> = relation.keys.iter().flat_map(|k| column_names(side.there(k))).collect();
    let is_key = |name: &str| keys.contains(&name);
    // Known by its keys alone: those are its columns.
    let mut named: Vec<&str> = Vec::new();
    for key in &keys {
        if !named.contains(key) {
            named.push(key);
        }
    }
    let by_keys: Vec<MapColumn> = named.iter().map(|name| MapColumn::new(name.to_string(), "")).collect();
    let columns: &[MapColumn] = if relation.columns.is_empty() { &by_keys } else { &relation.columns };
    let total = columns.len();
    let room = if total <= SOME_COLUMNS + 1 { total } else { SOME_COLUMNS };
    let mut shown: Vec<usize> = (0..total).filter(|ix| is_key(&columns[*ix].name)).collect();
    let keys_left = shown.len().saturating_sub(room);
    shown.truncate(room);
    for ix in 0..total {
        if shown.len() < room && !shown.contains(&ix) {
            shown.push(ix);
        }
    }
    shown.sort_unstable();
    let mut rows: Vec<Layer> = shown
        .iter()
        .enumerate()
        .map(|(row, ix)| {
            let key = is_key(&columns[*ix].name);
            Layer::column(&columns[*ix], key && side == Side::In, key).nth(row)
        })
        .collect();
    if total > shown.len() {
        let of_the_key = if keys_left > 0 { format!("{keys_left} in the key") } else { String::new() };
        rows.push(Layer { lit: keys_left > 0, ..Layer::words(format!("{} more", total - shown.len()), of_the_key) });
    }
    let note = match relation.keys.as_slice() {
        [one] => format!("{} → {}", one.from, one.to),
        keys => format!("{} keys", keys.len()),
    };
    Block { at: (0, 0), half: OTHER_HALF, name: relation.table.clone(), note: note.into(), layers: rows }
}

/// The place that stands for the tables without one: the first of them by
/// name.
fn rest_block(rest: &[MapRelation]) -> Block {
    let shown = if rest.len() <= SOME_COLUMNS + 1 { rest.len() } else { SOME_COLUMNS };
    let mut rows: Vec<Layer> = rest.iter().take(shown).enumerate().map(|(row, r)| Layer::words(r.table.clone(), "").nth(row)).collect();
    if rest.len() > shown {
        rows.push(Layer::words(format!("{} more", rest.len() - shown), ""));
    }
    Block { at: (0, 0), half: OTHER_HALF, name: format!("{} more tables", rest.len()).into(), note: "show the list".into(), layers: rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule of the drawing, for every place on both sides and the line of
    /// a table that points to itself: blocks and bends stand on crossings,
    /// lines follow the grid, and the plane never cuts a layer.
    #[test]
    fn everything_stands_on_the_grids_crossings() {
        for columns in [1, 2, 8, 19, 20, 21, 200] {
            let names = (0..columns).map(|n| MapColumn::new(format!("c{n}"), "text"));
            let map = MapTable::new("t").columns(names).points_to_itself("c0", "c0");
            let map = (0..PLACES_OF_A_SIDE + 1).fold(map, |map, n| {
                let other = MapRelation::new(format!("o{n}")).columns((0..n).map(|c| MapColumn::new(format!("c{c}"), "text"))).key("c0", "c0");
                let map = if n < PLACES - PLACES_OF_A_SIDE { map.points_to(other.clone()) } else { map };
                map.pointed_to_by(other)
            });
            let plan = Plan::new(&map, 0, None);
            assert_eq!((plan.others.len(), plan.lines.len()), (PLACES, PLACES + 1));
            for (_, block) in plan.blocks() {
                let (over, under) = (block.over() / LAYER, block.under() / LAYER);
                assert!(over.fract() == 0. && under.fract() == 0., "{}: the plane falls between two layers", block.name);
                assert_eq!((over + under) as usize, block.layers.len(), "{}: no layer without a row", block.name);
                assert!(over - under == 0. || over - under == 1., "{}: {over} over the plane, {under} under it", block.name);
                let (x, y) = block.middle();
                for (dx, dy) in [(0., 0.), (block.face().0, 0.), (0., block.face().1)] {
                    let (across, down) = ((x + dx) / CELL, (y + dy) / (CELL * LEAN));
                    // A crossing: both whole, and even or odd together.
                    assert!(across.fract() == 0. && down.fract() == 0. && (across + down) % 2. == 0., "{}: {across}, {down}", block.name);
                }
            }
            for line in &plan.lines {
                for bend in &line.path[1..line.path.len() - 1] {
                    assert!(bend.0.fract() == 0. && bend.1.fract() == 0., "a bend at {bend:?}");
                }
                for stretch in line.path.windows(2) {
                    let (from, to) = (stretch[0], stretch[1]);
                    assert!((from.0 - to.0).abs() < 1e-4 || (from.1 - to.1).abs() < 1e-4, "from {from:?} to {to:?}");
                }
            }
        }
    }

    /// The columns that tie a related table to the middle one are lit whether
    /// it is chosen or not, all of a key's and of every key's, and none goes
    /// unsaid; in the middle table only those of the table chosen are.
    #[test]
    fn what_ties_a_table_is_lit_at_rest_and_in_the_middle_by_choice() {
        let named = |names: &[&str]| names.iter().map(|name| MapColumn::new(name.to_string(), "text")).collect::<Vec<_>>();
        let map = MapTable::new("orders")
            .columns(named(&["id", "no", "customer_id", "parent_id", "note"]))
            .points_to_itself("parent_id", "id")
            .points_to(MapRelation::new("customers").columns(named(&["name", "email", "city", "zip", "id"])).key("customer_id", "id"))
            .pointed_to_by(MapRelation::new("lines").columns(named(&["sku", "order_id", "price", "tax", "order_no"])).key("order_id, order_no", "id, no"))
            .pointed_to_by(MapRelation::new("swaps").columns(named(&["id", "given", "note", "at", "taken"])).key("given", "id").key("taken", "id"))
            .pointed_to_by(MapRelation::new("wide").columns(named(&["a", "b", "c", "d", "e", "f", "g", "h"])).key("a, b, c, d, e, f", "id, no"));
        let lit = |block: &Block| block.layers.iter().filter(|l| l.lit).map(|l| l.left.to_string()).collect::<Vec<_>>();
        for (chosen, middle) in [(None, vec![]), (Some((Side::Out, 0)), vec!["customer_id"]), (Some((Side::In, 0)), vec!["id", "no"])] {
            let plan = Plan::new(&map, 0, chosen);
            assert_eq!(lit(&plan.main), middle);
            let others: Vec<_> = plan.others.iter().map(|other| lit(&other.block)).collect();
            assert_eq!(others, [vec!["id"], vec!["order_id", "order_no"], vec!["given", "taken"], vec!["a", "b", "c", "d", "e", "3 more"]]);
        }
        let plan = Plan::new(&map, 0, None);
        assert_eq!(&*plan.others[3].block.layers[5].right, "1 in the key");
    }

    /// So many tables it points to and that point to it, each of `columns`.
    fn surrounded(middle: usize, (out, into): (usize, usize), columns: impl Fn(usize) -> usize) -> MapTable {
        let named = |count: usize| (0..count).map(|n| MapColumn::new(format!("c{n}"), "text"));
        let other = |n: usize| MapRelation::new(format!("o{n}")).columns(named(columns(n))).key("c0", "c0");
        let map = (0..out).fold(MapTable::new("t").columns(named(middle)), |map, n| map.points_to(other(n)));
        (0..into).fold(map, |map, n| map.pointed_to_by(other(n)))
    }

    /// Every table has a place while there are places, on one side nearly all
    /// of them; no side is left with less than half by the other.
    #[test]
    fn the_places_are_shared_by_both_sides() {
        let shares = |out, into| MapTable::drawn_of(out, into);
        for all in [(0, 0), (5, 5), (6, 1), (20, 20), (3, 37), (37, 0), (12, 28)] {
            assert_eq!(shares(all.0, all.1), all);
        }
        // With more, the last place of a side says how many.
        assert_eq!(shares(41, 0), (36, 0));
        assert_eq!(shares(4, 100), (4, 35));
        assert_eq!(shares(21, 20), (19, 20));
        assert_eq!(shares(100, 100), (19, 19));
        for (out, into) in (0..60).flat_map(|out| (0..60).map(move |into| (out, into))) {
            let ((a, more_a), (b, more_b)) = (placed(out, into), placed(into, out));
            assert!((a + more_a, b + more_b) == (out, into));
            assert!(a + b + usize::from(more_a > 0) + usize::from(more_b > 0) <= PLACES, "{out} and {into}");
        }
        assert_eq!(places().count(), PLACES_OF_A_SIDE);
    }

    /// One table more moves none of those that stand.
    #[test]
    fn a_table_keeps_its_place_as_others_come() {
        let standing = |count: usize| {
            let plan = Plan::new(&surrounded(3, (count, 3), |_| 2), 0, None);
            plan.others.iter().filter(|o| o.side == Side::Out && o.which.is_some()).map(|o| o.block.at).collect::<Vec<_>>()
        };
        let all = standing(PLACES_OF_A_SIDE);
        assert_eq!(all[..5], [(0, -17), (17, 0), (16, -16), (0, -30), (30, 0)], "those the user knows");
        for count in 0..PLACES_OF_A_SIDE + 3 {
            assert!(all.starts_with(&standing(count)), "{count}");
        }
    }

    /// Lines share a trunk from the table on; once parted they neither meet
    /// nor cross, so each can be followed to its table.
    #[test]
    fn lines_that_have_parted_never_meet_again() {
        let crossings = |way: Vec<Cell>| {
            let mut all = vec![way[0]];
            for stretch in way.windows(2) {
                let ((a, b), (to_a, to_b)) = (stretch[0], stretch[1]);
                let long = (to_a - a).abs() + (to_b - b).abs();
                all.extend((1..=long).map(|n| (a + (to_a - a).signum() * n, b + (to_b - b).signum() * n)));
            }
            all
        };
        let ways: Vec<Vec<Cell>> = places().map(|(_, way)| crossings(way)).collect();
        for (at, one) in ways.iter().enumerate() {
            for other in &ways[at + 1..] {
                let shared = one.iter().zip(other).take_while(|(one, other)| one == other).count();
                let rest: HashSet<&Cell> = one[shared..].iter().collect();
                assert!(other[shared..].iter().all(|cell| !rest.contains(cell)), "to {:?} and {:?}", one.last(), other.last());
            }
        }
    }

    /// A pane of 1,150 by 700 shows all places, however they are shared.
    #[test]
    fn all_places_are_in_sight_at_once() {
        use super::super::sight::{Pane, Wanted};
        for sides in [(20, 20), (37, 3), (3, 37)] {
            let plan = Plan::new(&surrounded(200, sides, |_| 9), 0, None);
            let pane = Pane { wide: 1150., tall: 700., base: 1. };
            let sight = Wanted::All.sight(plan.half, pane);
            let (left, top, right, bottom) = sight.frame(pane);
            for (l, t, r, b) in plan.others.iter().map(|o| o.block.frame()) {
                assert!(l > left && t > top && r < right && b < bottom, "{sides:?} at {}", sight.zoom);
            }
        }
    }

    /// However many columns the middle table has, the others stand where they
    /// stood, beside it with their lines, and it is whole and readable at
    /// first in a pane of 1,150 by 700.
    #[test]
    fn a_taller_middle_moves_nothing_and_covers_nothing() {
        use super::super::sight::{Pane, Wanted};
        let standing = |plan: &Plan| plan.others.iter().map(|o| o.block.at).collect::<Vec<_>>();
        let first = standing(&Plan::new(&surrounded(0, (20, 20), |_| 9), 0, None));
        for columns in (1..=ALL_COLUMNS + 1).chain([200]) {
            let plan = Plan::new(&surrounded(columns, (20, 20), |_| 9), 0, None);
            assert_eq!(plan.main.layers.len(), if columns > ALL_COLUMNS { WINDOW + 2 } else { columns });
            assert_eq!(standing(&plan), first, "{columns} columns");
            let (left, top, right, bottom) = plan.main.frame();
            for (l, _, r, _) in plan.others.iter().map(|o| o.block.frame()) {
                assert!(r + 30. < left || l > right + 30., "{columns} columns: a block over or under the table");
            }
            for bend in plan.lines.iter().flat_map(|l| &l.path[1..l.path.len() - 1]) {
                assert!(flat(*bend).0.abs() > right + 14., "{columns} columns: a line behind the table");
            }
            let seen = Wanted::First.sight(plan.half, Pane { wide: 1150., tall: 700., base: 1. });
            let sight = seen.frame(Pane { wide: 1150., tall: 700., base: 1. });
            assert!(seen.zoom >= 0.75 && left > sight.0 && top > sight.1 && right < sight.2 && bottom < sight.3, "{columns} columns at {}", seen.zoom);
        }
    }

    /// Whatever their number and heights, no two blocks touch as they are
    /// drawn, no line runs under a table it doesn't belong to, and each
    /// arrives with room for its bend and its arrow head. Fewer tables stand
    /// in the first of the same places, so the full map stands for them.
    #[test]
    fn blocks_and_lines_keep_clear_of_each_other() {
        for (middle, sides) in [(1, (37, 3)), (20, (20, 20)), (200, (3, 37))] {
            for (what, columns) in [("tall", [9, 9, 9, 9, 9]), ("mixed", [2, 9, 4, 6, 1]), ("mixed", [9, 1, 9, 3, 7])] {
                let plan = Plan::new(&surrounded(middle, sides, |n| columns[n % 5]), 0, None);
                assert_eq!(plan.others.len(), PLACES);
                let blocks = plan.blocks();
                for (at, (_, one)) in blocks.iter().enumerate() {
                    assert!(one.is_main() || one.layers.len() <= 6, "{}: {} layers", one.name, one.layers.len());
                    for (_, other) in &blocks[at + 1..] {
                        let (l1, _, r1, _) = one.frame();
                        let (l2, _, r2, _) = other.frame();
                        for x in l1.max(l2) as i32..=r1.min(r2) as i32 {
                            let span = |block: &Block| block.span((x as f32 - block.middle().0).abs());
                            let ((top1, bottom1), (top2, bottom2)) = (span(one), span(other));
                            assert!(bottom1 <= top2 || bottom2 <= top1, "{what}: {:?} and {:?} touch", one.at, other.at);
                        }
                    }
                }
                for line in &plan.lines {
                    let long = |stretch: &[Spot]| (stretch[1].0 - stretch[0].0).abs() + (stretch[1].1 - stretch[0].1).abs();
                    let (out, stretches) = (matches!(line.of, Some((Side::Out, _))), line.path.windows(2));
                    // The one at the related table.
                    let last = if out { stretches.last() } else { line.path.windows(2).next() };
                    assert!(last.is_some_and(|last| long(last) > 1.6), "{what}: no room at the end of {:?}", line.path);
                    for (_, block) in blocks.iter().filter(|(whose, _)| whose.is_some() && *whose != line.of) {
                        for stretch in line.path.windows(2) {
                            let on = |share: f32| (stretch[0].0 + (stretch[1].0 - stretch[0].0) * share, stretch[0].1 + (stretch[1].1 - stretch[0].1) * share);
                            // Twice in every cell.
                            let steps = (long(stretch) * 2.).ceil().max(1.);
                            assert!((0..=steps as i32).all(|n| !block.covers(on(n as f32 / steps))), "{what}: a line under {:?}", block.at);
                        }
                    }
                }
            }
        }
    }

    /// A block has a layer for each of its rows and none for nothing: every
    /// row is found where it is drawn, the top face over the first and the
    /// grid right under the last.
    #[test]
    fn a_block_ends_with_its_last_row() {
        for rows in 1..=7 {
            let plan = Plan::new(&surrounded(rows, (0, 0), |_| 0), 0, None);
            assert_eq!(plan.main.layers.len(), rows);
            // Down the left face, a little beside the front edge.
            let (x, edge) = (-10., 64. - 5. - rows.div_ceil(2) as f32 * 22.);
            let at = |down: f32| plan.at((x, edge + down)).map(|pointed| pointed.column);
            assert_eq!(at(-3.), Some(None), "{rows} rows: the top face");
            for row in 0..rows {
                assert_eq!(at(row as f32 * 22. + 11.), Some(Some(row)), "{rows} rows");
            }
            let end = rows as f32 * 22.;
            assert_eq!((at(end - 2.), at(end + 2.)), (Some(Some(rows - 1)), None), "{rows} rows: nothing under the last");
            let (_, top, _, bottom) = plan.main.frame();
            assert_eq!(bottom - top, 128. + end);
        }
        // Scrolling, a table is as tall at its ends as between them.
        let map = surrounded(200, (0, 0), |_| 0);
        assert!([0, 1, 90, 180].into_iter().all(|top| Plan::new(&map, top, None).main.layers.len() == WINDOW + 2));
    }

    /// Twenty columns stand in full. Of one more, twenty are in sight, between
    /// the lines that count the rest.
    #[test]
    fn twenty_columns_stand_before_any_is_hidden() {
        let rows = |columns: usize, top: usize| {
            let plan = Plan::new(&surrounded(columns, (0, 0), |_| 0), top, None);
            (plan.scrolls, plan.main.layers.iter().map(|l| l.left.to_string()).collect::<Vec<_>>())
        };
        let named = |from: usize, to: usize| (from..to).map(|n| format!("c{n}")).collect::<Vec<_>>();
        assert_eq!(rows(20, 0), (false, named(0, 20)));
        for (top, above, below) in [(0, "from the first", "1 more below"), (1, "1 more above", "to the last")] {
            assert_eq!(rows(21, top), (true, [vec![above.to_string()], named(top, top + 20), vec![below.to_string()]].concat()));
        }
    }

    /// Up to six columns are shown whole, of more five and how many are left.
    /// Every other row is striped; in a table that scrolls by the column's
    /// number, so that a stripe goes with its column.
    #[test]
    fn five_columns_are_shown_and_every_other_row_is_striped() {
        let striped = |block: &Block| block.layers.iter().filter(|l| l.striped).map(|l| l.left.to_string()).collect::<Vec<_>>();
        let map = surrounded(200, (2, 2), |n| 6 + n);
        let plan = Plan::new(&map, 0, None);
        let left = |at: usize| plan.others[at].block.layers.iter().map(|l| l.left.to_string()).collect::<Vec<_>>();
        assert_eq!(left(0), ["c0", "c1", "c2", "c3", "c4", "c5"]);
        assert_eq!(left(1), ["c0", "c1", "c2", "c3", "c4", "2 more"]);
        assert_eq!(striped(&plan.others[1].block), ["c1", "c3"], "the count is no column");
        let odd: Vec<String> = (1..20).step_by(2).map(|n| format!("c{n}")).collect();
        assert_eq!(striped(&plan.main), odd);
        assert_eq!(striped(&Plan::new(&map, 1, None).main), odd, "scrolled by one, the same columns");
    }
}
