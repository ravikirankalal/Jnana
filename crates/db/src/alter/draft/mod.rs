//! The wanted state of a table beside the one it was made on ([`Draft`]):
//! lines with identities that survive a rename, and what each line is.
//!
//! - `edit`: every edit the page makes.
//! - `rebase`: putting a draft on a newly read table.
//! - `saved`: the form kept over a restart.
//! - `alike`: whether the server's words say what the draft asks for.
//!
//! Not here: the statements (`super::plan`), undo history (the draft is
//! `Clone`; the page keeps its own stack).

mod alike;
mod edit;
mod rebase;
mod saved;

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::table::{ForeignRef, Identity, KeyKind, SchemaColumn, SchemaKey, TableSchema};

pub(super) use alike::same_type;
pub use rebase::{Conflict, ConflictWhy, RebaseNote, Rebased};
pub use saved::DRAFT_VERSION;

/// A line's identity within one draft. Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LineId(pub u32);

/// What a change, a cost or a problem belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DraftLine {
    /// The table's name and comment.
    Table,
    Column(LineId),
    Key(LineId),
}

/// What will happen to a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineState {
    Unchanged,
    Added,
    Changed,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnLine {
    pub id: LineId,
    /// Its name on the server; `None` for a new column.
    pub from: Option<String>,
    #[serde(default)]
    pub dropped: bool,
    /// As wanted. A dropped column shows the server's.
    pub value: SchemaColumn,
    /// What a dropped column was wanted as, for keeping it again.
    #[serde(default)]
    pub before_drop: Option<SchemaColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyLine {
    pub id: LineId,
    /// Its name on the server; `None` for a new key.
    pub from: Option<String>,
    #[serde(default)]
    pub dropped: bool,
    /// Dropped because this column was: taking the column back brings it back.
    #[serde(default)]
    pub dropped_with: Option<LineId>,
    pub value: DraftKey,
}

/// A key as wanted: its columns are lines, so a renamed column stays in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftKey {
    /// Empty: the name the engine would give ([`Draft::key_name`]).
    #[serde(default)]
    pub name: String,
    pub kind: KeyKind,
    #[serde(default)]
    pub columns: Vec<DraftKeyColumn>,
    /// See [`SchemaKey::drop_only`].
    #[serde(default)]
    pub drop_only: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftKeyColumn {
    pub column: LineId,
    #[serde(default)]
    pub descending: bool,
}

/// The key a "new line" of the keys sheet starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewKey {
    Primary,
    Unique,
    Foreign(ForeignRef),
    Index,
    Check,
}

/// The default cell: nothing, an expression as the server gets it, or filled
/// by the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnDefault {
    None,
    Expression(String),
    Identity(Identity),
}

/// A table being changed, or a new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// The table the draft was made on; for a new table, a schema with no
    /// name, columns or keys.
    pub(super) base: TableSchema,
    #[serde(default)]
    pub(super) new_table: bool,
    pub(super) name: String,
    #[serde(default)]
    pub(super) comment: Option<String>,
    #[serde(default)]
    pub(super) columns: Vec<ColumnLine>,
    #[serde(default)]
    pub(super) keys: Vec<KeyLine>,
    #[serde(default)]
    pub(super) next: u32,
    #[serde(default)]
    pub(super) conflicts: Vec<Conflict>,
    /// The columns that changed place, worked out when the order changes
    /// ([`Draft::reorder`]).
    #[serde(skip)]
    moved: BTreeSet<LineId>,
}

impl Draft {
    /// A draft of `base` with nothing changed.
    pub fn of(base: TableSchema) -> Self {
        let mut d = Draft {
            new_table: false,
            name: base.name.clone(),
            comment: base.comment.clone(),
            columns: Vec::new(),
            keys: Vec::new(),
            next: 0,
            conflicts: Vec::new(),
            moved: BTreeSet::new(),
            base,
        };
        for c in d.base.columns.clone() {
            let id = d.new_id();
            d.columns.push(ColumnLine { id, from: Some(c.name.clone()), dropped: false, value: c, before_drop: None });
        }
        for k in d.base.keys.clone() {
            let id = d.new_id();
            let value = d.draft_key(&k);
            d.keys.push(KeyLine { id, from: Some(k.name.clone()), dropped: false, dropped_with: None, value });
        }
        d
    }

    pub fn base(&self) -> &TableSchema {
        &self.base
    }

    pub fn is_new_table(&self) -> bool {
        self.new_table
    }

    /// The table's name as wanted.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// Every column line in the wanted order, dropped ones where they were.
    pub fn columns(&self) -> &[ColumnLine] {
        &self.columns
    }

    pub fn keys(&self) -> &[KeyLine] {
        &self.keys
    }

    pub fn column(&self, id: LineId) -> Option<&ColumnLine> {
        self.columns.iter().find(|c| c.id == id)
    }

    pub fn key(&self, id: LineId) -> Option<&KeyLine> {
        self.keys.iter().find(|k| k.id == id)
    }

    /// The column as it is on the server ("what it was"); `None` for a new one.
    pub fn column_was(&self, id: LineId) -> Option<&SchemaColumn> {
        self.base.column(self.column(id)?.from.as_deref()?)
    }

    pub fn key_was(&self, id: LineId) -> Option<&SchemaKey> {
        self.base.key(self.key(id)?.from.as_deref()?)
    }

    /// Lines that no longer fit the table (see [`Draft::onto`]); Apply is off
    /// while there is one.
    pub fn conflicts(&self) -> &[Conflict] {
        &self.conflicts
    }

    /// What will happen to `line`. In a new table nothing is marked.
    pub fn line_state(&self, line: DraftLine) -> LineState {
        if self.new_table {
            return LineState::Unchanged;
        }
        match line {
            DraftLine::Table => {
                if self.name != self.base.name || self.comment != self.base.comment {
                    LineState::Changed
                } else {
                    LineState::Unchanged
                }
            }
            DraftLine::Column(id) => {
                let Some(l) = self.column(id) else { return LineState::Unchanged };
                match self.column_was(id) {
                    None if l.from.is_none() => LineState::Added,
                    _ if l.dropped => LineState::Dropped,
                    // No longer on the server: a change to redo or take back.
                    None => LineState::Changed,
                    Some(was) if *was != l.value => LineState::Changed,
                    Some(_) if self.moved(id) => LineState::Changed,
                    Some(_) => LineState::Unchanged,
                }
            }
            DraftLine::Key(id) => {
                let Some(l) = self.key(id) else { return LineState::Unchanged };
                match self.key_was(id) {
                    None if l.from.is_none() => LineState::Added,
                    _ if l.dropped => LineState::Dropped,
                    None => LineState::Changed,
                    Some(was) if self.draft_key(was) != l.value => LineState::Changed,
                    Some(_) => LineState::Unchanged,
                }
            }
        }
    }

    /// The lines that differ from the table, in the page's order.
    pub fn changed_lines(&self) -> Vec<DraftLine> {
        std::iter::once(DraftLine::Table)
            .chain(self.columns.iter().map(|c| DraftLine::Column(c.id)))
            .chain(self.keys.iter().map(|k| DraftLine::Key(k.id)))
            .filter(|l| self.line_state(*l) != LineState::Unchanged)
            .collect()
    }

    /// Whether there is nothing to apply. A new table always has something.
    pub fn is_unchanged(&self) -> bool {
        !self.new_table && self.changed_lines().is_empty()
    }

    /// Whether the column was moved relative to the other columns the server
    /// has.
    pub(super) fn moved(&self, id: LineId) -> bool {
        self.moved.contains(&id)
    }

    /// Works out which columns moved: those outside the longest run still in
    /// the server's order. To be called when the order of the lines, or what
    /// a line stands for, changes.
    pub(super) fn reorder(&mut self) {
        let at: HashMap<&str, usize> = self.base.columns.iter().enumerate().map(|(i, c)| (c.name.as_str(), i)).collect();
        let order: Vec<(LineId, usize)> =
            self.columns.iter().filter_map(|l| Some((l.id, *at.get(l.from.as_deref()?)?))).collect();
        // `ends[n]`: the entry ending the best run of length n + 1.
        let mut ends: Vec<usize> = Vec::new();
        let mut before: Vec<Option<usize>> = Vec::with_capacity(order.len());
        for (i, &(_, position)) in order.iter().enumerate() {
            let length = ends.partition_point(|&e| order[e].1 < position);
            before.push(length.checked_sub(1).map(|l| ends[l]));
            match ends.get_mut(length) {
                Some(end) => *end = i,
                None => ends.push(i),
            }
        }
        let mut moved: BTreeSet<LineId> = order.iter().map(|(l, _)| *l).collect();
        let mut stayed = ends.last().copied();
        while let Some(i) = stayed {
            moved.remove(&order[i].0);
            stayed = before[i];
        }
        self.moved = moved;
    }

    /// A server key with its columns as this draft's lines.
    pub(super) fn draft_key(&self, k: &SchemaKey) -> DraftKey {
        DraftKey {
            name: k.name.clone(),
            kind: k.kind.clone(),
            columns: k
                .columns
                .iter()
                .filter_map(|c| {
                    let line = self.columns.iter().find(|l| l.from.as_deref() == Some(c.name.as_str()))?;
                    Some(DraftKeyColumn { column: line.id, descending: c.descending })
                })
                .collect(),
            drop_only: k.drop_only.clone(),
        }
    }

    pub(super) fn new_id(&mut self) -> LineId {
        self.next += 1;
        LineId(self.next)
    }
}
