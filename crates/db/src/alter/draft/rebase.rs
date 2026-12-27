//! Putting a draft on a newly read table ([`Draft::onto`]): each change is
//! kept, marked as conflicting with the reason, or found to be there already.
//!
//! Not here: reading the table again (`crate::alter::read`), comparing before
//! Apply (`crate::alter::apply`).

use serde::{Deserialize, Serialize};

use super::super::table::TableSchema;
use super::{Draft, DraftLine};

/// A change that no longer fits the table. Taking the line back, or editing
/// it again, clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub line: DraftLine,
    pub why: ConflictWhy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictWhy {
    /// What it changed is no longer on the server.
    Gone,
    /// It is there, but not as it was when the change was made.
    Changed,
    /// A new line's name is now taken.
    NameTaken,
}

/// What differs on the server from what the draft was made on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebaseNote {
    ColumnAdded(String),
    ColumnRemoved(String),
    ColumnChanged(String),
    KeyAdded(String),
    KeyRemoved(String),
    KeyChanged(String),
    TableCommentChanged,
    /// A change of the draft the server already has: it left the draft.
    AlreadyThere(DraftLine),
}

/// A draft put on the table as it is now.
#[derive(Debug, Clone)]
pub struct Rebased {
    pub draft: Draft,
    pub notes: Vec<RebaseNote>,
}

impl Draft {
    /// The same changes on `now`. Lines keep their ids.
    pub fn onto(&self, now: TableSchema) -> Rebased {
        let _ = now;
        todo!("step 2")
    }
}
