//! How much of long binary and LOB values a result holds, so that rows of
//! them can't use up the memory: each value whole, or a marker that stands in
//! for it ([`crate::is_unshown`]), never a cut one.
//!
//! Text, JSON and XML are not counted: a marker in their place would be taken
//! for the value.
//!
//! Not here: the result model (`results.rs`), counting rows as they come in
//! (`stream.rs`, the drivers), what an agent is given of a cell
//! (`jnana_query`).

use crate::{Column, ValueKind, not_shown};

/// The most bytes of one binary value a cell holds (2 MiB of hex).
const VALUE_BYTES_MAX: usize = 1 << 20;
/// The text of long values one result holds, all together.
pub const RESULT_LONG_TEXT: usize = 64 << 20;
/// A value's text up to this long is always whole and is not counted.
pub const SHORT_VALUE_TEXT: usize = 4 << 10;

/// Bytes as a cell's text, `prefix` and their hex: all of them, or a marker.
pub(crate) fn bytes_text(prefix: &str, bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    if bytes.len() > VALUE_BYTES_MAX {
        return not_shown(&format!("{} bytes of binary data", bytes.len()));
    }
    let mut s = String::with_capacity(prefix.len() + bytes.len() * 2);
    s.push_str(prefix);
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    s
}

/// Whether `column` holds bytes or a LOB, whose marker is known for one.
fn counted(column: &Column) -> bool {
    column.kind == ValueKind::Binary
        || ["CLOB", "NCLOB", "GEOMETRY", "VECTOR", "BYTEA[]"].iter().any(|t| column.type_name.eq_ignore_ascii_case(t))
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

    /// The cell to keep for `value` of `column`: the value, or once a long one
    /// no longer fits, the words that say it isn't shown.
    pub fn hold(&mut self, column: &Column, value: Option<Box<str>>) -> Option<Box<str>> {
        let value = value?;
        if value.len() <= SHORT_VALUE_TEXT || !counted(column) || crate::is_unshown(&value) {
            return Some(value);
        }
        if let Some(left) = self.left.checked_sub(value.len()) {
            self.left = left;
            return Some(value);
        }
        let hex = value.strip_prefix("0x").or_else(|| value.strip_prefix("\\x")).unwrap_or(&value);
        let what = if hex.bytes().all(|b| b.is_ascii_hexdigit()) && column.kind == ValueKind::Binary {
            format!("{} bytes of binary data", hex.len() / 2)
        } else {
            format!("a value of {} characters", value.chars().count())
        };
        Some(not_shown(&what).into())
    }
}
