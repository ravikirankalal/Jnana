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
/// The text of long values one result holds, all together.
pub const RESULT_LONG_TEXT: usize = 64 << 20;
/// A value's text up to this long is always whole and is not counted.
pub const SHORT_VALUE_TEXT: usize = 4 << 10;

/// Bytes as a cell's text, `prefix` and their hex: all of them, or a stand-in.
pub(crate) fn bytes_text(prefix: &str, bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    if bytes.len() > VALUE_BYTES_MAX {
        return not_shown(&format!("{} bytes of binary data, more than a cell holds", bytes.len()));
    }
    let mut s = String::with_capacity(prefix.len() + bytes.len() * 2);
    s.push_str(prefix);
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    s
}

/// Whether `column` holds bytes, written as hex.
fn binary(column: &Column) -> bool {
    column.kind == ValueKind::Binary || ["GEOMETRY", "VECTOR", "BYTEA[]"].iter().any(|t| column.type_name.eq_ignore_ascii_case(t))
}

/// What is left of one result's room for long values.
#[derive(Debug, Clone)]
pub struct ResultBudget {
    left: usize,
}

impl Default for ResultBudget {
    fn default() -> Self {
        Self::new(RESULT_LONG_TEXT)
    }
}

impl ResultBudget {
    pub fn new(text: usize) -> Self {
        Self { left: text }
    }

    /// No room to run out of: only a value too large for a cell is a
    /// stand-in. For rows that are written out as they come and not kept.
    pub fn per_value() -> Self {
        Self::new(usize::MAX)
    }

    /// The cell to keep for `value` of `column`: the value, or when a long one
    /// is too large or no longer fits, the words that say it isn't shown.
    pub fn hold(&mut self, column: &Column, value: Option<Box<str>>) -> Option<Box<str>> {
        let value = value?;
        if value.len() <= SHORT_VALUE_TEXT || crate::is_stand_in(&value) {
            return Some(value);
        }
        let most = if binary(column) { 2 * VALUE_BYTES_MAX + 2 } else { VALUE_TEXT_MAX };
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
        let next = if too_large { ", more than a cell holds" } else { "; SELECT this column for this one row to see it" };
        Some(not_shown(&format!("{what}{next}")).into())
    }
}
