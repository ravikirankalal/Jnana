//! Where everything on a `SchemaMap` stands: the table's stack and its
//! layers, the related tables, the lines between them on the grid, and the
//! size of the whole. Numbers only, in tiles and design pixels.
//!
//! Tile coordinates: `a` runs to the lower right, `b` to the lower left, and
//! heights go straight up. Tables this one points to stand on the right,
//! tables that point to it on the left; the left half is the right one with
//! `a` and `b` exchanged, so one set of places serves both.
//!
//! What keeps it readable: nothing stands straight behind the stack, every
//! line ends on a face turned to the reader, and each group of lines leaves
//! the stack in the order it turns off, so no two of them cross.
//!
//! Not here: colours, text and strokes (`paint`), what is selected and how far
//! the columns are scrolled (`schema_map`).

use gpui_kit::SharedString;

use super::{MapRelation, SchemaMap, Side, column_names};

/// Half a tile's width: a tile is 40 by 20 design pixels.
pub(super) const TILE: f32 = 20.;

/// Tables with more columns than this scroll.
pub(super) const ALL_COLUMNS: usize = 16;
/// The columns in sight of a stack that scrolls.
pub(super) const WINDOW: usize = 12;
/// The related tables there is a place for on each side.
const PLACES: usize = 5;

const STACK_HALF: f32 = 4.;
/// Half the front face's width, in tiles.
const STACK_CUT: f32 = 6.;
const OTHER_HALF: f32 = 2.;
const OTHER_CUT: f32 = 3.;

const NAME: f32 = 28.;
pub(super) const COLUMN: f32 = 20.;
const OTHER_NAME: f32 = 22.;
const OTHER_KEY: f32 = 18.;
const THIN: f32 = 4.;
/// Kept clear around the drawing.
const MARGIN: f32 = 24.;

/// A point on the grid.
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

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Name,
    Column,
    /// Words about what is not in sight.
    Words,
    /// A bare layer: one of many.
    Thin,
}

pub(super) struct Layer {
    pub kind: Kind,
    pub height: f32,
    pub mark: &'static str,
    pub text: SharedString,
    pub note: SharedString,
    /// How strong the words are: 1 in full.
    pub ink: f32,
    /// A column of the relation chosen.
    pub lit: bool,
}

impl Layer {
    fn new(kind: Kind, height: f32, text: impl Into<SharedString>) -> Self {
        Self { kind, height, mark: "", text: text.into(), note: SharedString::default(), ink: 1., lit: false }
    }
}

/// Stacked layers on a square whose near corner is cut off, so that its front
/// face is turned straight to the reader and words stand on it upright.
pub(super) struct Block {
    pub at: Tile,
    pub half: f32,
    pub cut: f32,
    /// From the top.
    pub layers: Vec<Layer>,
}

impl Block {
    pub fn height(&self) -> f32 {
        self.layers.iter().map(|l| l.height).sum()
    }

    /// The bottom and the top of layer `ix`, above the grid.
    pub fn span(&self, ix: usize) -> (f32, f32) {
        let above: f32 = self.layers[..ix].iter().map(|l| l.height).sum();
        let top = self.height() - above;
        (top - self.layers[ix].height, top)
    }

    /// The outline on the grid, from the far corner clockwise; the third and
    /// fourth points are the front face's right and left ends.
    pub fn outline(&self) -> [Tile; 5] {
        let ((a, b), h, near) = (self.at, self.half, self.half - self.cut);
        [(a - h, b - h), (a + h, b - h), (a + h, b + near), (a + near, b + h), (a - h, b + h)]
    }

    /// The box around it, in design pixels from the stack's centre: left,
    /// top, right, bottom.
    pub fn frame(&self) -> (f32, f32, f32, f32) {
        let (x, y) = flat(self.at);
        let wide = 2. * self.half * TILE;
        (x - wide, y - self.half * TILE - self.height(), x + wide, y + (2. * self.half - self.cut) * TILE / 2.)
    }
}

/// A grid point in design pixels from the stack's centre.
pub(super) fn flat((a, b): Tile) -> (f32, f32) {
    ((a - b) * TILE, (a + b) * TILE / 2.)
}

/// A related table, or the one place that stands for the rest.
pub(super) struct Other {
    pub side: Side,
    /// Its place in the side's list; `None` for the rest.
    pub which: Option<usize>,
    pub block: Block,
}

/// Where a line meets the stack: up its side face to a layer.
pub(super) struct Riser {
    pub foot: Tile,
    pub layer: usize,
    /// The column is scrolled out of sight: the layer is the words that name
    /// it.
    pub hidden: bool,
}

pub(super) struct Line {
    /// The related table it belongs to; `None` for the table itself.
    pub of: Option<(Side, Option<usize>)>,
    /// On the grid, from the key column to the column it points to.
    pub path: Vec<Tile>,
    pub risers: Vec<Riser>,
}

pub(super) struct Plan {
    pub stack: Block,
    pub others: Vec<Other>,
    pub lines: Vec<Line>,
    /// Words on the grid for keys that point to the table itself.
    pub notes: Vec<(Tile, SharedString)>,
    pub scrolls: bool,
    /// Left, top, right, bottom, from the stack's centre.
    pub frame: (f32, f32, f32, f32),
}

/// The three ways off the stack's right side.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Up to the right.
    Back(f32),
    /// Down to the right.
    Along(f32),
    /// Down to the right, then in front.
    Front,
}

/// The places on a side, in the order they are taken.
const WAYS: [Way; PLACES] = [Way::Back(-11.), Way::Along(11.), Way::Front, Way::Back(-17.), Way::Along(17.)];

impl Way {
    fn centre(self) -> Tile {
        match self {
            Way::Back(b) => (2., b),
            Way::Along(a) => (a, -6.),
            Way::Front => (14., 6.),
        }
    }

    /// Which lines leave the stack first, from its far corner: those that
    /// turn off soonest.
    fn order(self) -> f32 {
        match self {
            Way::Back(b) => -b,
            Way::Along(a) => 100. + a,
            Way::Front => 200.,
        }
    }

    fn is_back(self) -> bool {
        matches!(self, Way::Back(_))
    }

    /// From the stack's right face at `lane`, the `nth` of its group, to the
    /// table; `key` of `keys` between the same two tables.
    fn path(self, lane: f32, nth: usize, key: usize, keys: usize) -> Vec<Tile> {
        let (a, b) = self.centre();
        let apart = (key as f32 - (keys as f32 - 1.) / 2.) * (0.9 / keys as f32).min(0.5);
        match self {
            Way::Back(_) => {
                let turn = STACK_HALF + 0.7 + 0.2 * nth as f32;
                let end = b - 1.5 - apart;
                vec![(STACK_HALF, lane), (turn, lane), (turn, end), (a + OTHER_HALF, end)]
            }
            Way::Along(_) => {
                let end = a - 1.5 + apart;
                vec![(STACK_HALF, lane), (end, lane), (end, b + OTHER_HALF)]
            }
            Way::Front => {
                // The outer line goes the longer way round, so they nest.
                let turn = a + OTHER_HALF + 0.8 - apart;
                let end = b - 1.5 - apart;
                vec![(STACK_HALF, lane), (turn, lane), (turn, end), (a + OTHER_HALF, end)]
            }
        }
    }
}

fn mirrored(path: Vec<Tile>) -> Vec<Tile> {
    path.into_iter().map(|(a, b)| (b, a)).collect()
}

impl Plan {
    pub fn new(map: &SchemaMap, top: usize, chosen: Option<(Side, usize)>) -> Self {
        let lit: Vec<&str> = chosen
            .and_then(|(side, ix)| map.side(side).get(ix).map(|r| (side, r)))
            .map(|(side, r)| r.keys.iter().flat_map(|k| column_names(side.here(k))).collect())
            .unwrap_or_default();
        let (stack, scrolls) = stack(map, top, &lit);
        let mut plan = Self { stack, others: Vec::new(), lines: Vec::new(), notes: Vec::new(), scrolls, frame: (0., 0., 0., 0.) };
        for side in [Side::Out, Side::In] {
            plan.add_side(map, side, top);
        }
        plan.add_itself(map, top);
        plan.frame = plan.around();
        plan
    }

    /// The layer a column is on, or the words that name it while it is out of
    /// sight.
    fn riser(map: &SchemaMap, column: &str, foot: Tile, top: usize) -> Riser {
        let (first, shown) = window_of(map.columns.len(), top);
        let above = usize::from(map.columns.len() > ALL_COLUMNS);
        let name = column_names(column).next().unwrap_or_default();
        let (layer, hidden) = match map.columns.iter().position(|c| *c.name == *name) {
            Some(ix) if ix < first => (1, true),
            Some(ix) if ix >= first + shown => (1 + above + shown, true),
            Some(ix) => (1 + above + ix - first, false),
            None => (0, false),
        };
        Riser { foot, layer, hidden }
    }

    fn add_side(&mut self, map: &SchemaMap, side: Side, top: usize) {
        let relations = map.side(side);
        let (shown, more) = placed(relations.len());
        let turned = |t: Tile| if side == Side::Out { t } else { (t.1, t.0) };
        for (ix, relation) in relations.iter().take(shown).enumerate() {
            let block = Block { at: turned(WAYS[ix].centre()), half: OTHER_HALF, cut: OTHER_CUT, layers: other_layers(relation) };
            self.others.push(Other { side, which: Some(ix), block });
        }
        if more > 0 {
            let mut layers = vec![Layer::new(Kind::Name, OTHER_NAME, format!("{more} more tables")), Layer::new(Kind::Words, OTHER_KEY, "show the list")];
            layers.extend((0..3).map(|_| Layer::new(Kind::Thin, THIN, "")));
            self.others.push(Other { side, which: None, block: Block { at: turned(WAYS[PLACES - 1].centre()), half: OTHER_HALF, cut: OTHER_CUT, layers } });
        }
        // Every line of the side: its place, its table, its key.
        let mut lines: Vec<(Way, Option<usize>, usize, usize)> = Vec::new();
        for (ix, relation) in relations.iter().take(shown).enumerate() {
            lines.extend((0..relation.keys.len()).map(|key| (WAYS[ix], Some(ix), key, relation.keys.len())));
        }
        if more > 0 {
            lines.push((WAYS[PLACES - 1], None, 0, 1));
        }
        lines.sort_by(|x, y| x.0.order().total_cmp(&y.0.order()).then(x.2.cmp(&y.2)));
        let backs = lines.iter().filter(|l| l.0.is_back()).count();
        for (n, (way, which, key, keys)) in lines.iter().enumerate() {
            let (nth, first, group, room) = if way.is_back() { (n, -3.8, backs, 0.7) } else { (n - backs, -2.95, lines.len() - backs, 0.6) };
            let step = if group > 1 { (room / (group - 1) as f32).min(0.2) } else { 0. };
            let mut path = way.path(first + step * nth as f32, nth, *key, *keys);
            if side == Side::In {
                path = mirrored(path);
            }
            let foot = path[0];
            let risers = match which {
                Some(ix) => vec![Self::riser(map, side.here(&relations[*ix].keys[*key]), foot, top)],
                // The rest share one line, to the column most of them use.
                None => vec![Self::riser(map, most_used(&relations[shown..], side), foot, top)],
            };
            if side == Side::In {
                path.reverse();
            }
            self.lines.push(Line { of: Some((side, *which)), path, risers });
        }
    }

    /// Keys that point to the table itself: round its front, right to left.
    fn add_itself(&mut self, map: &SchemaMap, top: usize) {
        let keys = map.itself.len();
        for (k, (from, to)) in map.itself.iter().enumerate() {
            let lane = -2.2 + 0.12 * k as f32;
            let out = 6. + 0.5 * (keys - 1 - k) as f32;
            let path = vec![(STACK_HALF, lane), (out, lane), (out, out), (lane, out), (lane, STACK_HALF)];
            let risers = vec![Self::riser(map, from, path[0], top), Self::riser(map, to, path[4], top)];
            self.lines.push(Line { of: None, path, risers });
            let below = 6.6 + 0.5 * (keys - 1) as f32 + 0.8 * k as f32;
            self.notes.push(((below, below), format!("{from} → {to}").into()));
        }
    }

    fn around(&self) -> (f32, f32, f32, f32) {
        let mut frame = self.stack.frame();
        // Room for the grid to be seen as one, with nothing on it.
        frame = (frame.0.min(-220.), frame.1, frame.2.max(220.), frame.3.max(70.));
        for (l, t, r, b) in self.others.iter().map(|o| o.block.frame()) {
            frame = (frame.0.min(l), frame.1.min(t), frame.2.max(r), frame.3.max(b));
        }
        for (at, _) in &self.notes {
            frame.3 = frame.3.max(flat(*at).1 + 16.);
        }
        (frame.0 - MARGIN, frame.1 - MARGIN, frame.2 + MARGIN, frame.3 + MARGIN)
    }
}

/// The table's own layers: its name, then its columns; a table with many has
/// words over and under the ones in sight.
fn stack(map: &SchemaMap, top: usize, lit: &[&str]) -> (Block, bool) {
    let total = map.columns.len();
    let (first, shown) = window_of(total, top);
    let scrolls = total > ALL_COLUMNS;
    let below = total - first - shown;
    let mut name = Layer::new(Kind::Name, NAME, map.table.clone());
    name.note = if total == 1 { "1 column".into() } else { format!("{total} columns").into() };
    let mut layers = vec![name];
    if scrolls {
        let mut words = Layer::new(Kind::Words, COLUMN, if first == 0 { "from the first".to_string() } else { format!("{first} more above") });
        words.note = keys_among(map, 0, first);
        layers.push(words);
    }
    for (n, column) in map.columns.iter().enumerate().skip(first).take(shown) {
        let lit = lit.contains(&&*column.name);
        let mut layer = Layer::new(Kind::Column, COLUMN, column.name.clone());
        layer.note = column.type_name.clone();
        layer.mark = if column.primary {
            "PK"
        } else if map.points_out(&column.name) {
            "FK"
        } else {
            ""
        };
        layer.lit = lit;
        let (from_top, from_bottom) = (n - first, first + shown - 1 - n);
        // Only the last two before an edge with more behind it, never the
        // columns of the relation chosen.
        let edge = [(first > 0).then_some(from_top), (below > 0).then_some(from_bottom)].into_iter().flatten().min();
        layer.ink = match edge {
            Some(0) if !lit => 0.4,
            Some(1) if !lit => 0.7,
            _ => 1.,
        };
        layers.push(layer);
    }
    if scrolls {
        let mut words = Layer::new(Kind::Words, COLUMN, if below == 0 { "to the last".to_string() } else { format!("{below} more below") });
        words.note = keys_among(map, first + shown, total);
        layers.push(words);
    }
    (Block { at: (0., 0.), half: STACK_HALF, cut: STACK_CUT, layers }, scrolls)
}

/// The columns from `from` to `to` that a line leads to: "reviewer_id +2".
fn keys_among(map: &SchemaMap, from: usize, to: usize) -> SharedString {
    let mut names = map.columns[from..to].iter().filter(|c| map.has_line(&c.name)).map(|c| c.name.clone());
    let Some(first) = names.next() else { return SharedString::default() };
    match names.count() {
        0 => first,
        more => format!("{first} +{more}").into(),
    }
}

fn other_layers(relation: &MapRelation) -> Vec<Layer> {
    let said = |(from, to): &(SharedString, SharedString)| Layer::new(Kind::Column, OTHER_KEY, format!("{from} → {to}"));
    let mut layers = vec![Layer::new(Kind::Name, OTHER_NAME, relation.table.clone())];
    match relation.keys.as_slice() {
        [first, _, _, ..] => {
            layers.push(said(first));
            layers.push(Layer::new(Kind::Words, OTHER_KEY, format!("{} more keys", relation.keys.len() - 1)));
        }
        keys => layers.extend(keys.iter().map(said)),
    }
    layers
}

/// The stack's column that most of `relations` use (the first of equals).
fn most_used(relations: &[MapRelation], side: Side) -> &str {
    let used: Vec<&str> = relations.iter().flat_map(|r| r.keys.iter()).map(|k| &**side.here(k)).collect();
    used.iter().rev().copied().max_by_key(|name| used.iter().filter(|u| *u == name).count()).unwrap_or_default()
}
