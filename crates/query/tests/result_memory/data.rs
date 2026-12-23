//! The benchmark's results, made from a fixed seed: the shapes, the mixes of
//! identical ones, and the events a run of one streams.
//!
//! A result's content is a function of its id alone, and every result of a
//! shape has the same byte length, so two different results can't be told
//! apart by size (the hardest case for finding identical ones).
//!
//! Not here: feeding them to the app (`bench.rs`).

use std::time::Duration;

use jnana_db::{CHUNK_ROWS, Column, FIRST_CHUNK_ROWS, StatementKind, StreamEvent, StreamOutcome, StreamSummary};

const SEED: u64 = 0x004A_4E41_4E41_0031;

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

    /// Row-major cells of result `id`; the sixth column has NULLs, at the
    /// same places in every result.
    pub fn cells(self, id: u64) -> Vec<Option<Box<str>>> {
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
    pub fn id(self, i: usize) -> u64 {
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

/// The events statement `stmt` streams for result `id`, its rows in the
/// server stream's chunk sizes.
pub fn events(stmt: usize, sql: &str, shape: Shape, id: u64) -> Vec<StreamEvent> {
    let width = shape.width();
    let mut out = vec![
        StreamEvent::Started { stmt, sql: sql.to_string() },
        StreamEvent::Columns { stmt, columns: shape.columns() },
    ];
    let mut rest = shape.cells(id).into_iter();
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
            outcome: StreamOutcome::Rows { count: shape.rows(), truncated: false },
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
