//! The statements that turn the table into the draft ([`AlterPlan`]), in the
//! order docs/PHASE35.md fixes, each with what it changes and what it costs
//! or loses, as data. What is shown and copied is what runs.
//!
//! Not here: what differs between draft and table (`diff`), each engine's
//! SQL (`engine/<name>/alter.rs`), running it (`apply`), the words the page
//! says.

use super::diff::Diff;
use super::draft::{Draft, DraftLine};
use super::table::{DependentKind, TableSchema};
use crate::Engine;

/// The plan of one draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlterPlan {
    /// The table as the draft was made on it: compared with the server before
    /// anything is sent.
    pub base: TableSchema,
    pub engine: Engine,
    /// The table's name once the plan has run.
    pub table: String,
    /// One transaction: a failure leaves the table as it was. Otherwise
    /// statements that ran before a failure stay.
    pub all_or_nothing: bool,
    /// Sent first (`BEGIN`, the lock limit), without terminators.
    pub before: Vec<String>,
    /// The changes, in order.
    pub steps: Vec<AlterStep>,
    /// Sent last (`COMMIT`, or putting the lock limit back).
    pub after: Vec<String>,
}

impl AlterPlan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Everything that will be sent, in order, each ending in `;`.
    pub fn script(&self) -> String {
        self.before
            .iter()
            .map(String::as_str)
            .chain(self.steps.iter().map(|s| s.sql.as_str()))
            .chain(self.after.iter().map(String::as_str))
            .map(|s| format!("{s};"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether any step deletes values (asked about before Apply).
    pub fn deletes_values(&self) -> bool {
        self.steps.iter().any(|s| s.effects.iter().any(|e| matches!(e, Effect::DeletesValues { .. })))
    }
}

/// One statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlterStep {
    /// Exactly what is sent, without a terminator.
    pub sql: String,
    /// What it does, for the words above the SQL.
    pub changes: Vec<Change>,
    /// The lines it comes from.
    pub lines: Vec<DraftLine>,
    /// Only what is known to be true of this server and type.
    pub effects: Vec<Effect>,
    /// The plan's lock limit doesn't hold for it (Oracle adding a column): it
    /// waits until the other sessions are done, and only Stop ends it.
    pub unbounded_wait: bool,
    /// A privilege the signed-in user lacks for it, as the server names it:
    /// `apply_alter` refuses the whole plan.
    pub lacks: Option<String>,
}

/// One change, as data. Names are the server's before a rename in the same
/// plan has run, unless a field says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    CreateTable { name: String },
    RenameTable { from: String, to: String },
    TableComment { now: Option<String> },
    AddColumn { column: String, type_sql: String },
    DropColumn { column: String },
    RenameColumn { from: String, to: String },
    ColumnType { column: String, from: String, to: String },
    NotNull { column: String, not_null: bool },
    /// `None`: no default.
    Default { column: String, was: Option<String>, now: Option<String> },
    Identity { column: String, now: bool },
    ColumnComment { column: String, now: Option<String> },
    MoveColumn { column: String, after: Option<String> },
    AddKey { name: String, role: KeyRole, columns: Vec<String> },
    DropKey { name: String, role: KeyRole, columns: Vec<String> },
    RenameKey { from: String, to: String },
    /// Goes with a dropped column and has no line of its own (statistics, a
    /// sequence).
    DropDependent { column: String, kind: DependentKind, name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRole {
    Primary,
    Unique,
    Foreign,
    Check,
    Index,
}

/// What a statement costs or loses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// The column's values are deleted for good. `rows`: the statistics'
    /// estimate of the table's rows.
    DeletesValues { column: String, rows: Option<i64> },
    /// The table is written anew; nobody reads or writes it meanwhile.
    RewritesTable { size_bytes: Option<i64> },
    /// The table is written anew and can be read meanwhile; `writes_wait`:
    /// writes can't go on.
    CopiesTable { size_bytes: Option<i64>, writes_wait: bool },
    /// Every row is read; writes wait meanwhile.
    ReadsTable { size_bytes: Option<i64> },
    /// Writes wait until the index is built.
    BlocksWrites,
    /// The server will refuse to drop `column`: this depends on it.
    WillBeRefused { column: String, kind: DependentKind, name: String },
    /// The server will refuse the new type: PostgreSQL can't turn `from` into
    /// `to` by itself; it needs a `USING`, which Jnana doesn't write.
    WontConvert { column: String, from: String, to: String },
    /// The index will hold only the first `chars` characters (bytes of a
    /// binary column) of `column`'s values.
    IndexesPrefix { column: String, chars: u32 },
}

/// Why no plan can be made: said at the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: DraftLine,
    pub what: ProblemWhat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemWhat {
    NameMissing,
    /// Another column, key or index has this name.
    NameTaken,
    TypeMissing,
    /// A key or index with no columns.
    NoColumns,
    /// A check with no condition.
    NoCondition,
    /// A foreign key whose columns don't pair with the target's.
    ColumnCount,
    /// A new table with no columns.
    NoColumnsInTable,
    /// The line no longer fits the table (`Draft::conflicts`).
    Conflict,
    /// Oracle: a column that exists can't become an identity column.
    IdentityNotAdded,
    /// Oracle: a read-only table's columns can't be dropped or renamed, nor
    /// the table renamed.
    TableReadOnly,
    /// A key, index, unique or foreign key names a column that is dropped.
    /// Said on the key's line.
    ColumnDropped { column: String },
}

impl Draft {
    /// The statements, or what stops them. An unchanged draft gives an empty
    /// plan.
    pub fn plan(&self) -> Result<AlterPlan, Vec<Problem>> {
        let problems = self.problems();
        if !problems.is_empty() {
            return Err(problems);
        }
        let diff = Diff::of(self);
        let engine = self.base.engine;
        let script = match engine {
            Engine::Postgres => crate::engine::postgres::alter::script(&diff),
            Engine::MySql => crate::engine::mysql::alter::script(&diff),
            Engine::Oracle => crate::engine::oracle::alter::script(&diff),
        };
        let mut steps = script.steps;
        diff.mark_lacks(&mut steps);
        let empty = steps.is_empty();
        Ok(AlterPlan {
            base: self.base.clone(),
            engine,
            table: self.name.clone(),
            all_or_nothing: engine.capabilities().transactional_ddl,
            before: if empty { Vec::new() } else { script.before },
            steps,
            after: if empty { Vec::new() } else { script.after },
        })
    }
}
