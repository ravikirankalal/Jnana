//! How much of long values a result holds, so that rows of them can't use up
//! the memory: each value whole, or a stand-in for it
//! ([`crate::is_stand_in`]), never a cut one.
//!
//! Not here: the result model and the stand-in's mark (`results.rs`), counting
//! rows as they come in (`stream.rs`, the drivers), what an agent is given of
//! a cell (`jnana_query`).

use crate::{Column, ValueKind, not_shown};

/// The most bytes of one binary value a cell holds (2 MiB of hex).
const VALUE_BYTES_MAX: usize = 1 << 20;
/// The most text of one other value a cell holds.
pub const VALUE_TEXT_MAX: usize = 16 << 20;
/// The most bytes of one value, binary or text, a query's export writes.
pub const EXPORT_VALUE_BYTES_MAX: usize = 256 << 20;
/// The text of long values one result holds, all together.
pub const RESULT_LONG_TEXT: usize = 64 << 20;
/// A value's text up to this long is always whole and is not counted.
pub const SHORT_VALUE_TEXT: usize = 4 << 10;

/// The most one value may be, by where its result goes: kept in cells, or
/// written to a file as it comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValueMax {
    /// Bytes of a binary value.
    pub binary: usize,
    /// Bytes of any other value's text.
    pub text: usize,
    /// Oracle: the largest CLOB (characters) and BLOB (bytes) read through
    /// their locators.
    pub clob: usize,
    pub blob: usize,
    /// What a stand-in says of a value over its limit.
    pub over: &'static str,
}

impl ValueMax {
    // A CLOB read by its locator (an NCLOB) shows as far as one that comes
    // with its row does.
    const CELL: Self =
        Self { binary: VALUE_BYTES_MAX, text: VALUE_TEXT_MAX, clob: VALUE_TEXT_MAX, blob: 128 << 10, over: "more than a cell holds" };
    const EXPORT: Self = Self {
        binary: EXPORT_VALUE_BYTES_MAX,
        text: EXPORT_VALUE_BYTES_MAX,
        clob: EXPORT_VALUE_BYTES_MAX,
        blob: EXPORT_VALUE_BYTES_MAX,
        over: "more than the 256 MiB an export writes of one value",
    };
}

/// Bytes as a cell's text, `prefix` and their hex: all of them, or a stand-in.
pub(crate) fn bytes_text(prefix: &str, bytes: &[u8], max: ValueMax) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if bytes.len() > max.binary {
        return not_shown(&format!("{} bytes of binary data, {}", bytes.len(), max.over));
    }
    let mut s = Vec::with_capacity(prefix.len() + bytes.len() * 2);
    s.extend_from_slice(prefix.as_bytes());
    for b in bytes {
        s.extend_from_slice(&[HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]);
    }
    // ASCII after a `str`.
    String::from_utf8(s).unwrap_or_default()
}

/// Whether `column` holds bytes, written as hex.
fn binary(column: &Column) -> bool {
    column.kind == ValueKind::Binary || ["GEOMETRY", "VECTOR", "BYTEA[]"].iter().any(|t| column.type_name.eq_ignore_ascii_case(t))
}

/// What is left of one result's room for long values.
#[derive(Debug, Clone)]
pub struct ResultBudget {
    left: usize,
    max: ValueMax,
}

impl Default for ResultBudget {
    fn default() -> Self {
        Self::new(RESULT_LONG_TEXT)
    }
}

impl ResultBudget {
    pub fn new(text: usize) -> Self {
        Self { left: text, max: ValueMax::CELL }
    }

    /// For rows that are written to a file as they come and not kept: no
    /// room to run out of, and a value up to [`EXPORT_VALUE_BYTES_MAX`].
    pub fn per_value() -> Self {
        Self { left: usize::MAX, max: ValueMax::EXPORT }
    }

    /// The most one value may be, for a driver that reads or renders it.
    pub(crate) fn max(&self) -> ValueMax {
        self.max
    }

    /// The cell to keep for `value` of `column`: the value, or when a long one
    /// is too large or no longer fits, the words that say it isn't shown.
    pub fn hold(&mut self, column: &Column, value: Option<Box<str>>) -> Option<Box<str>> {
        let value = value?;
        if value.len() <= SHORT_VALUE_TEXT || crate::is_stand_in(&value) {
            return Some(value);
        }
        let most = if binary(column) { 2 * self.max.binary + 2 } else { self.max.text };
        let too_large = value.len() > most;
        if !too_large && let Some(left) = self.left.checked_sub(value.len()) {
            self.left = left;
            return Some(value);
        }
        let hex = value.strip_prefix("0x").or_else(|| value.strip_prefix("\\x")).unwrap_or(&value);
        let what = if column.kind == ValueKind::Binary && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            format!("{} bytes of binary data", hex.len() / 2)
        } else {
            format!("{} characters of text", value.chars().count())
        };
        // Alone in a result, a value a cell can hold is always within the budget.
        let words = if too_large {
            format!("{what}, {}", self.max.over)
        } else {
            format!("{what}; SELECT this column for this one row to see it")
        };
        Some(not_shown(&words).into())
    }
}
