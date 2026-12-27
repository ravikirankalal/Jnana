//! Where everything on a `SchemaMap` stands: the table's block and its
//! layers, the related tables, the lines between them, and the size of the
//! whole. Numbers only, in tiles and design pixels.
//!
//! Tile coordinates: `a` runs to the lower right, `b` to the lower left, two
//! pixels across for one down. Heights go straight up from the grid's plane,
//! which cuts every block at half its height: above it is positive, below it
//! negative.
//!
//! Tables this one points to stand on the right, tables that point to it on
//! the left; the left half is the right one with `a` and `b` exchanged. Lines
//! lie in the plane, run along the grid only, and leave and reach every block
//! at the middle of a side. The places were chosen by numbers: no block
//! covers another's words or a line that is not its own.
//!
//! Not here: colours, text and strokes (`paint`), what is chosen and how far
//! the columns are scrolled (`schema_map`).

use gpui_kit::SharedString;

use super::{MapKey, MapRelation, SchemaMap, Side, column_names};

/// Half a tile's width: a tile is 40 by 20 design pixels.
pub(super) const TILE: f32 = 20.;
/// How far a grid line goes down for each pixel across.
pub(super) const LEAN: f32 = 0.5;

/// Tables with more columns than this scroll.
pub(super) const ALL_COLUMNS: usize = 15;
/// The columns in sight of a table that scrolls: an odd number, so that one
/// of them lies in the plane.
pub(super) const WINDOW: usize = 13;
/// The related tables there is a place for on each side.
const PLACES: usize = 5;

const HALF: f32 = 3.;
const OTHER_HALF: f32 = 2.5;
pub(super) const COLUMN: f32 = 20.;
/// The bare layers over and under a related table's key columns.
const BARE: f32 = 8.;
/// Kept clear around the drawing.
const MARGIN: f32 = 16.;

/// A point of the plane.
pub(super) type Tile = (f32, f32);

/// The columns in sight: the first, and how many.
pub(super) fn window_of(columns: usize, top: usize) -> (usize, usize) {
    if columns <= ALL_COLUMNS { (0, columns) } else { (top.min(columns - WINDOW), WINDOW) }
}

/// How many related tables get a place of their own, and how many share the
/// last one.
pub(super) fn placed(tables: usize) -> (usize, usize) {
    if tables <= PLACES { (tables, 0) } else { (PLACES - 1, tables - (PLACES - 1)) }
}

/// A point of the plane in design pixels from the middle of the map.
pub(super) fn flat((a, b): Tile) -> (f32, f32) {
    ((a - b) * TILE, (a + b) * TILE * LEAN)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    /// A name on the left face, its type on the right.
    Column,
    /// Words about what is not in sight.
    Words,
    /// Nothing on it.
    Bare,
}

pub(super) struct Layer {
    pub kind: Kind,
    pub height: f32,
    /// "PK" or "FK", before the name.
    pub mark: &'static str,
    pub left: SharedString,
    pub right: SharedString,
    /// How strong the words are: 1 in full.
    pub ink: f32,
    /// A column of the relation chosen.
    pub lit: bool,
}

impl Layer {
    fn new(kind: Kind, height: f32, left: impl Into<SharedString>, right: impl Into<SharedString>) -> Self {
        Self { kind, height, mark: "", left: left.into(), right: right.into(), ink: 1., lit: false }
    }
}

/// A block of layers on a square, half of it over the plane.
pub(super) struct Block {
    pub at: Tile,
    pub half: f32,
    /// On the top face: the table's name, and a few words under it.
    pub name: SharedString,
    pub note: SharedString,
    /// From the top.
    pub layers: Vec<Layer>,
}

impl Block {
    /// How far it stands over the plane, and hangs under it.
    pub fn reach(&self) -> f32 {
        self.layers.iter().map(|l| l.height).sum::<f32>() / 2.
    }

    /// The bottom and the top of layer `ix`, from the plane.
    pub fn span(&self, ix: usize) -> (f32, f32) {
        let above: f32 = self.layers[..ix].iter().map(|l| l.height).sum();
        let top = self.reach() - above;
        (top - self.layers[ix].height, top)
    }

    /// Its corners in the plane: far, right, front, left.
    pub fn corners(&self) -> [Tile; 4] {
        let ((a, b), h) = (self.at, self.half);
        [(a - h, b - h), (a + h, b - h), (a + h, b + h), (a - h, b + h)]
    }

    /// One face's width in design pixels, and how far it goes down over it.
    pub fn face(&self) -> (f32, f32) {
        let wide = 2. * self.half * TILE;
        (wide, wide * LEAN)
    }

    /// The box around it: left, top, right, bottom.
    pub fn frame(&self) -> (f32, f32, f32, f32) {
        let ((x, y), (wide, down), reach) = (flat(self.at), self.face(), self.reach());
        (x - wide, y - down - reach, x + wide, y + down + reach)
    }

    /// Whether what stands over the plane hides this point of it.
    fn hides(&self, tile: Tile) -> bool {
        let ((x, y), (px, py), (wide, down)) = (flat(self.at), flat(tile), self.face());
        let across = (px - x).abs();
        // From the front edges on the plane up to the top face's far edges.
        across < wide && py < y + down - across * LEAN && py > y - self.reach() - down + across * LEAN
    }
}

/// A related table, or the one place that stands for the rest.
pub(super) struct Other {
    pub side: Side,
    /// Its place in the side's list; `None` for the rest.
    pub which: Option<usize>,
    pub block: Block,
}

pub(super) struct Line {
    /// The related table it belongs to; `None` for the table itself.
    pub of: Option<(Side, Option<usize>)>,
    /// In the plane, from the table that holds the key to the one it points
    /// to.
    pub path: Vec<Tile>,
    /// The arrow's tip and its direction: at the block it reaches, or where
    /// the line goes out of sight behind that block.
    pub tip: (Tile, Tile),
}

impl Line {
    fn new(of: Option<(Side, Option<usize>)>, path: Vec<Tile>, reached: &Block) -> Self {
        let (from, to) = (path[path.len() - 2], path[path.len() - 1]);
        let (a, b) = (to.0 - from.0, to.1 - from.1);
        let long = a.hypot(b).max(0.001);
        let way = (a / long, b / long);
        let (mut tip, mut back) = (to, 0.);
        while back < long && reached.hides(tip) {
            back += 0.05;
            tip = (to.0 - way.0 * back, to.1 - way.1 * back);
        }
        Self { of, path, tip: (tip, way) }
    }
}

pub(super) struct Plan {
    pub main: Block,
    pub others: Vec<Other>,
    pub lines: Vec<Line>,
    /// Keys that point to the table itself, in words over it: the middle of
    /// each line, in design pixels.
    pub notes: Vec<((f32, f32), SharedString)>,
    /// The side the chosen relation's line is on, and the heights of its key
    /// columns.
    pub trace: Option<(Side, Vec<f32>)>,
    pub scrolls: bool,
    /// Left, top, right, bottom, from the middle.
    pub frame: (f32, f32, f32, f32),
}

/// A place on the right side: its middle, and the way to it from the table.
struct Place {
    at: Tile,
    path: &'static [Tile],
}

/// In the order they are taken.
const RIGHT: [Place; PLACES] = [
    Place { at: (0., -12.5), path: &[(0., -3.), (0., -10.)] },
    Place { at: (12.5, 0.), path: &[(3., 0.), (10., 0.)] },
    Place { at: (11., -11.), path: &[(0., -3.), (0., -7.), (11., -7.), (11., -8.5)] },
    Place { at: (2., -20.), path: &[(0., -3.), (0., -7.), (6., -7.), (6., -20.), (4.5, -20.)] },
    Place { at: (20., -2.), path: &[(3., 0.), (8.5, 0.), (8.5, 3.5), (20., 3.5), (20., 0.5)] },
];

/// Behind the table, from its right side to its left one.
const ROUND: [Tile; 5] = [(0., -3.), (0., -7.), (-7., -7.), (-7., 0.), (-3., 0.)];

impl Plan {
    pub fn new(map: &SchemaMap, top: usize, chosen: Option<(Side, usize)>) -> Self {
        let relation = chosen.and_then(|(side, ix)| Some((side, map.side(side).get(ix)?)));
        let lit: Vec<&str> = relation.iter().flat_map(|(side, r)| r.keys.iter().flat_map(move |k| column_names(side.here(k)))).collect();
        let (main, scrolls) = main_block(map, top, &lit);
        let trace = relation.map(|(side, _)| (side, lit.iter().filter_map(|name| height_of(map, &main, name, top)).collect()));
        let mut plan = Self { main, others: Vec::new(), lines: Vec::new(), notes: Vec::new(), trace, scrolls, frame: (0., 0., 0., 0.) };
        for side in [Side::Out, Side::In] {
            plan.add_side(map, side);
        }
        if !map.itself.is_empty() {
            plan.lines.push(Line::new(None, ROUND.to_vec(), &plan.main));
            let over = plan.main.frame().1.min(flat(ROUND[2]).1) - 14.;
            let count = map.itself.len();
            plan.notes.extend(map.itself.iter().enumerate().map(|(n, key)| {
                let up = (count - 1 - n) as f32 * 16.;
                ((0., over - up), SharedString::from(format!("{} → {}", key.from, key.to)))
            }));
        }
        plan.frame = plan.around();
        plan
    }

    fn add_side(&mut self, map: &SchemaMap, side: Side) {
        let relations = map.side(side);
        let (shown, more) = placed(relations.len());
        let mut blocks: Vec<(Option<usize>, Block)> = relations.iter().take(shown).enumerate().map(|(ix, r)| (Some(ix), other_block(r, side))).collect();
        if more > 0 {
            let layers = (0..3).map(|_| Layer::new(Kind::Bare, 12., "", "")).collect();
            blocks.push((None, Block { at: (0., 0.), half: OTHER_HALF, name: format!("{more} more tables").into(), note: "show the list".into(), layers }));
        }
        for ((which, mut block), place) in blocks.into_iter().zip(&RIGHT) {
            let mut path = place.path.to_vec();
            block.at = place.at;
            if side == Side::In {
                block.at = (place.at.1, place.at.0);
                // The key is on the other table: the line starts there.
                path = path.into_iter().rev().map(|(a, b)| (b, a)).collect();
            }
            let reached = if side == Side::Out { &block } else { &self.main };
            self.lines.push(Line::new(Some((side, which)), path, reached));
            self.others.push(Other { side, which, block });
        }
    }

    fn around(&self) -> (f32, f32, f32, f32) {
        let mut frame = self.main.frame();
        // Room for the grid to be seen as one, with nothing on it.
        frame = (frame.0.min(-200.), frame.1.min(-110.), frame.2.max(200.), frame.3.max(110.));
        for (l, t, r, b) in self.others.iter().map(|o| o.block.frame()) {
            frame = (frame.0.min(l), frame.1.min(t), frame.2.max(r), frame.3.max(b));
        }
        for ((_, y), _) in &self.notes {
            frame.1 = frame.1.min(y - 10.);
        }
        (frame.0 - MARGIN, frame.1 - MARGIN, frame.2 + MARGIN, frame.3 + MARGIN)
    }
}

/// "8 columns, 5 relations".
fn summary(map: &SchemaMap) -> SharedString {
    let relations = map.out.iter().chain(&map.into).map(|r| r.keys.len()).sum::<usize>() + map.itself.len();
    let said = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    let relations = if relations == 0 { "no relations".to_string() } else { said(relations, "relation") };
    format!("{}, {relations}", said(map.columns.len(), "column")).into()
}

/// The table's own block: a layer for each column in sight; a table with many
/// has words over and under them.
fn main_block(map: &SchemaMap, top: usize, lit: &[&str]) -> (Block, bool) {
    let total = map.columns.len();
    let (first, shown) = window_of(total, top);
    let scrolls = total > ALL_COLUMNS;
    let below = total - first - shown;
    let mut layers = Vec::new();
    if scrolls {
        let words = if first == 0 { "from the first".to_string() } else { format!("{first} more above") };
        layers.push(Layer::new(Kind::Words, COLUMN, words, keys_among(map, 0, first)));
    }
    for (n, column) in map.columns.iter().enumerate().skip(first).take(shown) {
        let mut layer = Layer::new(Kind::Column, COLUMN, column.name.clone(), column.type_name.clone());
        layer.mark = if column.primary {
            "PK"
        } else if map.points_out(&column.name) {
            "FK"
        } else {
            ""
        };
        layer.lit = lit.contains(&&*column.name);
        let (from_top, from_bottom) = (n - first, first + shown - 1 - n);
        // Only the last two before an end with more behind it, never the
        // columns of the relation chosen.
        let edge = [(first > 0).then_some(from_top), (below > 0).then_some(from_bottom)].into_iter().flatten().min();
        layer.ink = match edge {
            Some(0) if !layer.lit => 0.4,
            Some(1) if !layer.lit => 0.7,
            _ => 1.,
        };
        layers.push(layer);
    }
    if scrolls {
        let words = if below == 0 { "to the last".to_string() } else { format!("{below} more below") };
        layers.push(Layer::new(Kind::Words, COLUMN, words, keys_among(map, first + shown, total)));
    }
    if layers.is_empty() {
        layers.push(Layer::new(Kind::Words, COLUMN, "no columns", ""));
    }
    (Block { at: (0., 0.), half: HALF, name: map.table.clone(), note: summary(map), layers }, scrolls)
}

/// The height of a column's layer, or of the words that name it while it is
/// scrolled out of sight.
fn height_of(map: &SchemaMap, main: &Block, column: &str, top: usize) -> Option<f32> {
    let at = map.columns.iter().position(|c| *c.name == *column)?;
    let (first, shown) = window_of(map.columns.len(), top);
    let above = usize::from(map.columns.len() > ALL_COLUMNS);
    let layer = if at < first { 0 } else { (at - first).min(shown) + above };
    let (low, high) = main.span(layer);
    Some((low + high) / 2.)
}

/// The columns from `from` to `to` that a relation uses: "reviewer_id +2".
fn keys_among(map: &SchemaMap, from: usize, to: usize) -> SharedString {
    let mut names = map.columns[from..to].iter().filter(|c| map.is_key(&c.name)).map(|c| c.name.clone());
    let Some(first) = names.next() else { return SharedString::default() };
    match names.count() {
        0 => first,
        more => format!("{first} +{more}").into(),
    }
}

/// A related table: its key columns between two bare layers, so that they lie
/// at the plane.
fn other_block(relation: &MapRelation, side: Side) -> Block {
    let column = |key: &MapKey| {
        let there = if side == Side::Out { &key.to } else { &key.from };
        Layer::new(Kind::Column, COLUMN, there.clone(), key.type_name.clone())
    };
    let mut layers = vec![Layer::new(Kind::Bare, BARE, "", "")];
    match relation.keys.as_slice() {
        [first, _, _, ..] => {
            layers.push(column(first));
            layers.push(Layer::new(Kind::Words, COLUMN, format!("{} more keys", relation.keys.len() - 1), ""));
        }
        // Two keys to one column: that column once.
        [first, second] if side == Side::Out && first.to == second.to => layers.push(column(first)),
        keys => layers.extend(keys.iter().map(column)),
    }
    layers.push(Layer::new(Kind::Bare, BARE, "", ""));
    let note = match relation.keys.as_slice() {
        [one] => format!("{} → {}", one.from, one.to),
        keys => format!("{} keys", keys.len()),
    };
    Block { at: (0., 0.), half: OTHER_HALF, name: relation.table.clone(), note: note.into(), layers }
}
