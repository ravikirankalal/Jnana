//! What the server can say before a change runs ([`DraftCheck`]): rows that
//! would be refused, values too long, rows that point nowhere, views that use
//! a column. Each is a read, as data; nothing runs by itself.
//!
//! Not here: sending them (`read`), the words the page says.

use std::time::Duration;

use super::draft::{Draft, DraftLine};

/// The longest a check may run; past it: "Not checked".
pub const CHECK_LIMIT: Duration = Duration::from_secs(3);

/// One read for one line of a draft.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DraftCheck {
    pub line: DraftLine,
    pub what: CheckWhat,
    /// The query, on the table as it is now (server names). One row with a
    /// count, or for [`CheckWhat::ViewsUsing`] one view name per row.
    pub sql: String,
    /// "Show those rows": the condition for the table tab, where rows can be
    /// shown.
    pub filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CheckWhat {
    /// Rows with no value in a column that is to be not null.
    Nulls { column: String },
    /// Values longer than the new length.
    TooLong { column: String, limit: u32 },
    /// Values that occur more than once, for a new unique or primary key.
    Duplicates { columns: Vec<String> },
    /// Rows that don't meet a new check.
    Failing { condition: String },
    /// Rows whose new foreign key points at nothing.
    Orphans { columns: Vec<String>, table: String },
    /// Views that use a column (or the table) to be renamed or dropped.
    ViewsUsing { column: Option<String> },
}

/// What a check found (`Connection::draft_check`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckAnswer {
    Count(u64),
    /// Views, qualified as the server writes them.
    Names(Vec<String>),
    /// It ran past [`CHECK_LIMIT`].
    TooSlow,
    /// The server refused it, in its words.
    Failed(String),
}

impl Draft {
    /// The checks the draft's changes call for. A line with a [`Problem`]
    /// (`crate::alter::Problem`) gives none.
    pub fn checks(&self) -> Vec<DraftCheck> {
        todo!("step 2")
    }
}
