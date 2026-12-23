//! The benchmark's runs, made from a fixed seed: the shapes, the two kinds of
//! load (one shape with a mix of identical results, or typical use of a
//! database), and the events a run streams.
//!
//! A result's content is a function of its content id and version alone, and
//! every result of a shape has the same byte length, so two different results
//! can't be told apart by size (the hardest case for finding identical ones).
//!
//! Not here: feeding them to the app (`bench.rs`).

use std::collections::HashMap;
use std::time::Duration;

use jnana_db::{CHUNK_ROWS, Column, FIRST_CHUNK_ROWS, StatementKind, StreamEvent, StreamOutcome, StreamSummary};

const SEED: u64 = 0x004A_4E41_4E41_0031;

// The typical load. Every number here is an ASSUMPTION about how a database
// is used, not a measurement (docs/PHASE31.md).

/// Tables in the database. Those never queried cost nothing: nothing is
/// loaded or kept for them.
const TABLES: u64 = 3_000;
/// Tables that get most runs.
const HOT_TABLES: u64 = 20;
/// Their share of the runs in percent. Measured at three settings, since the
/// figure is a guess: the middle one, a less repeated use and a more repeated
/// one.
pub const HOT_SHARE: u64 = 80;
pub const HOT_SHARE_LESS: u64 = 50;
pub const HOT_SHARE_MORE: u64 = 95;
/// The longer tail that gets the rest.
const WARM_TABLES: u64 = 200;
/// Different statements run on a hot table, and on a warm one.
const HOT_STATEMENTS: u64 = 3;
const WARM_STATEMENTS: u64 = 2;
/// One repeat in this many returns changed rows.
const CHANGE_ONE_IN: u64 = 5;
/// Rows that differ then (one cell of each, at the same length).
const CHANGED_ROWS: usize = 3;
/// Statements by the shape of their result, in percent.
const SHAPES: [(Shape, u64); 4] = [(Shape::Small, 60), (Shape::Rows500, 20), (Shape::Wide, 10), (Shape::Long, 10)];

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn letters(&mut self, n: usize) -> String {
        (0..n).map(|_| char::from(b'a' + (self.next() % 26) as u8)).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// 10 rows of 6 columns.
    Small,
    /// 500 rows of 6 columns.
    Rows500,
    /// 50 rows of 60 columns.
    Wide,
    /// 10 rows of 6 columns, two of them 2,000 characters.
    Long,
    /// 100,000 rows of 6 columns.
    Big,
}

impl Shape {
    pub fn rows(self) -> usize {
        match self {
            Shape::Small | Shape::Long => 10,
            Shape::Rows500 => 500,
            Shape::Wide => 50,
            Shape::Big => 100_000,
        }
    }

    pub fn width(self) -> usize {
        if self == Shape::Wide { 60 } else { 6 }
    }

    pub fn columns(self) -> Vec<Column> {
        const TYPES: [&str; 6] = ["int4", "text", "numeric", "timestamp", "bool", "text"];
        (0..self.width()).map(|c| Column::new(format!("column_{c}"), TYPES[c % TYPES.len()])).collect()
    }

    /// Row-major cells of content `id`; the sixth column has NULLs, at the
    /// same places in every result.
    fn cells(self, id: u64) -> Vec<Option<Box<str>>> {
        let mut rng = Rng(SEED ^ id.wrapping_mul(0x2545_F491_4F6C_DD1D));
        let width = self.width();
        let mut cells = Vec::with_capacity(self.rows() * width);
        for row in 0..self.rows() {
            for c in 0..width {
                let long = self == Shape::Long && (c == 1 || c == 5);
                let value = match c % 6 {
                    _ if long => rng.letters(2_000),
                    0 => format!("{:08}", rng.next() % 100_000_000),
                    1 => rng.letters(12),
                    2 => format!("{:05}.{:02}", rng.next() % 100_000, rng.next() % 100),
                    3 => format!("2026-{:02}-{:02} {:02}:{:02}:00", 1 + rng.next() % 12, 1 + rng.next() % 28, rng.next() % 24, rng.next() % 60),
                    4 => String::from(if rng.next() & 1 == 0 { "t" } else { "f" }),
                    _ => rng.letters(12),
                };
                cells.push((long || c % 6 != 5 || row % 7 != 0).then(|| value.into_boxed_str()));
            }
        }
        cells
    }

    /// Roughly what one copy of one result takes: each cell's pointer and its
    /// text rounded up to 16 bytes.
    pub fn bytes_of_one(self) -> usize {
        self.cells(1).iter().map(|c| 16 + c.as_deref().map_or(0, |s| s.len().next_multiple_of(16))).sum()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mix {
    /// Every result its own.
    Distinct,
    /// One in ten is the same result.
    Tenth,
    /// 49 in 50 are the same result.
    Same,
}

impl Mix {
    /// Which content the `i`th result of a load has.
    fn id(self, i: usize) -> u64 {
        let own = i as u64 + 1;
        match self {
            Mix::Distinct => own,
            Mix::Tenth if i % 10 == 0 => 0,
            Mix::Tenth => own,
            Mix::Same if i % 50 == 49 => own,
            Mix::Same => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Load {
    /// Results of one shape; each run's statement is new text.
    Uniform(Shape, Mix),
    /// Mostly the same few statements on a few tables of a large database,
    /// results of several shapes. The number is the hot tables' share of the
    /// runs in percent.
    Typical(u64),
}

impl Load {
    /// Roughly what one copy of an average result takes.
    pub fn bytes_of_one(self) -> usize {
        match self {
            Load::Uniform(shape, _) => shape.bytes_of_one(),
            Load::Typical(_) => SHAPES.iter().map(|(shape, share)| shape.bytes_of_one() * *share as usize).sum::<usize>() / 100,
        }
    }
}

/// One run: its statement's text and the result it returns.
#[derive(Clone)]
pub struct Run {
    /// `None`: a new text, which the benchmark numbers.
    pub sql: Option<String>,
    pub shape: Shape,
    /// Which content, and how many times it has changed since: equal in both
    /// (and in shape) is an identical result.
    pub id: u64,
    pub version: u32,
}

impl Run {
    fn new_text(shape: Shape, id: u64) -> Self {
        Self { sql: None, shape, id, version: 0 }
    }

    pub fn cells(&self) -> Vec<Option<Box<str>>> {
        let mut cells = self.shape.cells(self.id);
        let width = self.shape.width();
        for version in 1..=self.version {
            let mut rng = Rng(SEED ^ self.id.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ (u64::from(version) << 40));
            for _ in 0..CHANGED_ROWS {
                // The second column is text in every shape, never NULL.
                let at = rng.below(self.shape.rows() as u64) as usize * width + 1;
                let len = cells[at].as_deref().map_or(0, str::len);
                cells[at] = Some(rng.letters(len).into_boxed_str());
            }
        }
        cells
    }
}

/// A load's runs in order, the same every time.
pub struct Source {
    load: Load,
    /// Runs given so far (a uniform load's).
    given: usize,
    rng: Rng,
    /// How many times each statement's rows have changed (typical).
    versions: HashMap<u64, u32>,
}

impl Source {
    pub fn new(load: Load) -> Self {
        Self { load, given: 0, rng: Rng(SEED), versions: HashMap::new() }
    }

    /// The load's next run.
    pub fn next(&mut self) -> Run {
        match self.load {
            Load::Uniform(shape, mix) => {
                self.given += 1;
                Run::new_text(shape, mix.id(self.given - 1))
            }
            Load::Typical(hot_share) => self.typical(hot_share),
        }
    }

    /// A run for a number taken outside the load: a uniform load's is always
    /// the same result, a typical one is the next run of its use.
    pub fn probe(&mut self) -> Run {
        match self.load {
            Load::Uniform(shape, _) => Run::new_text(shape, 1),
            Load::Typical(hot_share) => self.typical(hot_share),
        }
    }

    fn typical(&mut self, hot_share: u64) -> Run {
        let hot = self.rng.below(100) < hot_share;
        let (first, tables, statements) = if hot { (0, HOT_TABLES, HOT_STATEMENTS) } else { (HOT_TABLES, WARM_TABLES, WARM_STATEMENTS) };
        let table = first + self.rng.below(tables);
        let statement = self.rng.below(statements);
        let key = table * 16 + statement;
        let version = match self.versions.get_mut(&key) {
            // Its first run: nothing to differ from.
            None => {
                self.versions.insert(key, 0);
                0
            }
            Some(version) => {
                if self.rng.below(CHANGE_ONE_IN) == 0 {
                    *version += 1;
                }
                *version
            }
        };
        typical_run(table, statement, shape_of(key), version)
    }
}

/// A statement's shape, the same each time it runs.
fn shape_of(key: u64) -> Shape {
    let mut pick = Rng(SEED ^ key).below(100);
    for (shape, share) in SHAPES {
        if pick < share {
            return shape;
        }
        pick -= share;
    }
    Shape::Small
}

fn typical_run(table: u64, statement: u64, shape: Shape, version: u32) -> Run {
    // The queried tables are spread through the database's.
    let number = table * (TABLES / (HOT_TABLES + WARM_TABLES));
    Run {
        sql: Some(format!("SELECT * FROM app.table_{number:04} WHERE kind = {statement};")),
        shape,
        id: table * 16 + statement + 1,
        version,
    }
}

/// The typical load's result to scroll, sort and find in: 500 rows of the
/// first hot table.
pub fn typical_shown() -> Run {
    typical_run(0, 0, Shape::Rows500, 0)
}

/// The events statement `stmt` streams for `run`, its rows in the server
/// stream's chunk sizes.
pub fn events(stmt: usize, sql: &str, run: &Run) -> Vec<StreamEvent> {
    let width = run.shape.width();
    let mut out = vec![
        StreamEvent::Started { stmt, sql: sql.to_string() },
        StreamEvent::Columns { stmt, columns: run.shape.columns() },
    ];
    let mut rest = run.cells().into_iter();
    let mut size = FIRST_CHUNK_ROWS;
    loop {
        let cells: Vec<Option<Box<str>>> = rest.by_ref().take(size * width).collect();
        if cells.is_empty() {
            break;
        }
        out.push(StreamEvent::Rows { stmt, cells });
        size = CHUNK_ROWS;
    }
    out.push(StreamEvent::Done {
        stmt,
        summary: StreamSummary {
            sql: sql.to_string(),
            outcome: StreamOutcome::Rows { count: run.shape.rows(), truncated: false },
            elapsed: Duration::from_millis(2),
            first_rows_after: None,
            error_kind: None,
            note: None,
            sent: true,
            notices: Vec::new(),
            kind: StatementKind::Read,
        },
    });
    out
}
