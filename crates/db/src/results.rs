//! What the database hands back: the result model (columns, cells, outcomes
//! of a statement), the failure classification, and the schema model (the
//! objects, columns and server details a connection reads).
//!
//! Not here: the activity log of what was sent ([`crate::activity`]), the
//! streaming of rows (`stream.rs`), the catalog queries (`catalog.rs`).

use super::*;

// ---------------------------------------------------------------------------
// Result model
// ---------------------------------------------------------------------------

/// Coarse classification of a column's type, used for alignment and colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Text,
    Number,
    Bool,
    Temporal,
    Json,
    Binary,
    Uuid,
    Other,
}

impl ValueKind {
    pub fn from_type_name(name: &str) -> Self {
        let n = name.to_ascii_uppercase();
        let n = n.as_str();
        // A type of the database's own (`lab.point_state`): the words in its
        // name say nothing about its values. `citext` is text by what it is.
        if is_own_type(n) {
            return if n.ends_with(".CITEXT") { ValueKind::Text } else { ValueKind::Other };
        }
        // MySQL's catalog writes an enum's labels into the type's name.
        if n.starts_with("ENUM(") || n.starts_with("SET(") {
            return ValueKind::Text;
        }
        // An array, a range or a point is written as text, whatever its
        // name contains (`INT4[]`, `INT4RANGE`, `POINT`, `INT2VECTOR`).
        if n.ends_with("[]") || n.contains("RANGE") || n == "POINT" || n == "INT2VECTOR" {
            ValueKind::Other
        } else if n.starts_with("INTERVAL") {
            ValueKind::Temporal
        } else if n.contains("INT") ||n.contains("NUMERIC") || n.contains("DECIMAL") || n.contains("NUMBER")
            || n.contains("FLOAT") || n.contains("DOUBLE") || n.contains("REAL") || n == "MONEY"
            || n.contains("SERIAL") || n == "OID" || n == "YEAR" || n.starts_with("BINARY_")
        {
            ValueKind::Number
        } else if n.starts_with("BOOL") {
            ValueKind::Bool
        } else if n.contains("TIME") || n.contains("DATE") {
            ValueKind::Temporal
        } else if n.contains("JSON") {
            ValueKind::Json
        } else if n.contains("BLOB") || n == "BYTEA" || n.contains("BINARY") || n == "RAW" || n == "LONG RAW" {
            ValueKind::Binary
        } else if n == "UUID" {
            ValueKind::Uuid
        } else if n.contains("CHAR") || n.contains("TEXT") || n.contains("CLOB") || n == "NAME"
            || n == "ENUM" || n == "SET" || n == "CITEXT"
        {
            ValueKind::Text
        } else {
            ValueKind::Other
        }
    }

    pub fn right_aligned(self) -> bool {
        matches!(self, ValueKind::Number)
    }
}

/// Whether `name` is a type the database defines: those are named by their
/// schema (`lab.point_state`), the server's built-in ones never are.
pub(crate) fn is_own_type(name: &str) -> bool {
    name.split('(').next().is_some_and(|base| base.contains('.'))
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub kind: ValueKind,
}

impl Column {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>) -> Self {
        let type_name = type_name.into();
        Self { name: name.into(), kind: ValueKind::from_type_name(&type_name), type_name }
    }
}

/// A tabular result. Cells are stored row-major in a single flat vector for cache
/// locality; `None` is SQL NULL.
///
/// A result with no columns (PostgreSQL's `select from t`) still has rows:
/// `cells` then holds one `None` for each row, so [`ResultSet::row_count`]
/// counts them.
#[derive(Debug, Clone, Default)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub cells: Vec<Option<Box<str>>>,
    /// True when the row limit stopped the fetch before the server ran out of rows.
    pub truncated: bool,
}

impl ResultSet {
    pub fn row_count(&self) -> usize {
        self.cells.len() / self.columns.len().max(1)
    }

    pub fn cell(&self, row: usize, col: usize) -> Option<&str> {
        self.cells.get(row * self.columns.len() + col).and_then(|c| c.as_deref())
    }

    pub fn row(&self, row: usize) -> &[Option<Box<str>>] {
        let n = self.columns.len();
        &self.cells[row * n..row * n + n]
    }
}

/// Starts a cell's text that stands in for its value: a noncharacter, which
/// text from a server isn't meant to hold (one that does is refused, never
/// written wrong). It is kept with the cell and never shown, copied, written
/// or sent ([`stand_in_words`]).
pub const STAND_IN: char = '\u{FDD0}';

/// The stand-in for a value the driver has no decoder for.
pub fn undecodable(what: &str) -> String {
    format!("{STAND_IN}<undecodable {what}>")
}

/// The stand-in for a value that was not kept (a LOB too large, a long value
/// past the result's budget).
pub fn not_shown(what: &str) -> String {
    format!("{STAND_IN}<not shown: {what}>")
}

/// Whether a cell's text stands in for a value instead of being it
/// ([`undecodable`], [`not_shown`]): it can't be edited, used as a key,
/// compared or written out as the value.
pub fn is_stand_in(text: &str) -> bool {
    text.starts_with(STAND_IN)
}

/// What is said of values written from a column [`rounded_by_server`].
pub const FLOAT_ROUNDED: &str = "FLOAT values rounded, as the server shows them";

/// Whether the server sends this column's values rounded: a MySQL or MariaDB
/// `FLOAT`, shown to six digits.
pub fn rounded_by_server(engine: Engine, type_name: &str) -> bool {
    engine == Engine::MySql && type_name.eq_ignore_ascii_case("FLOAT")
}

/// A cell's text as it may leave Jnana: a stand-in without its mark.
pub fn stand_in_words(text: &str) -> &str {
    text.strip_prefix(STAND_IN).unwrap_or(text)
}

/// Whether `text`, given back as a value, is a stand-in's words (an agent
/// reads them without the mark).
pub fn quotes_stand_in(text: &str) -> bool {
    let words = stand_in_words(text);
    (words.starts_with("<undecodable") || words.starts_with("<not shown: ")) && words.ends_with('>')
}

/// What a backend's `execute` produced; rows went to the [`stream::Sink`].
pub(crate) enum Exec {
    Rows,
    Affected(u64),
    Error(String),
}

#[derive(Debug)]
pub enum Outcome {
    Rows(ResultSet),
    Affected(u64),
    Error(String),
    /// The link dropped while the statement ran: it may or may not have
    /// taken effect (the driver's error; see the session's `SessionLost`).
    Unknown(String),
}

/// A statement not sent because its run's handle was dropped.
pub(crate) const RUN_STOPPED: &str = "Not run: the run was stopped.";
/// A statement sent to a session already closed.
pub(crate) const SESSION_CLOSED: &str = "Not run: the session was closed.";

/// What one action of the grid's edits ran
/// ([`UserSession::run_edits`]), and the saved rows as the server has them
/// inside the transaction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppliedEdits {
    /// Statements the action ran.
    pub statements: usize,
    /// One per updated or inserted row.
    pub saved: Vec<SavedRow>,
    /// The columns of the rows read back (`SELECT *` order).
    pub columns: Vec<String>,
    /// The statements ran but the rows could not be read back: why.
    pub unread: Option<String>,
}

/// An updated or inserted row as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedRow {
    /// Index into the changes the plan was made from.
    pub change: usize,
    /// Its key, `None` when the server made it and didn't say it.
    pub key: Option<Vec<Option<String>>>,
    /// The row read back by that key; `None` when it wasn't read, or isn't
    /// there under it.
    pub cells: Option<Vec<Option<Box<str>>>>,
}

/// The result of one statement of a script.
#[derive(Debug)]
pub struct StatementResult {
    pub sql: String,
    pub outcome: Outcome,
    /// Server round-trip time, including fetching the rows.
    pub elapsed: Duration,
    /// Why the statement failed, when `outcome` is an error.
    pub error_kind: Option<ErrorKind>,
    /// Something to say about a statement that ran (the read-only drift
    /// it caused was restored).
    pub note: Option<String>,
    /// Read, write or DDL, by the session's dialect (for presentation).
    pub kind: engine::StatementKind,
    /// MySQL: the warnings the server counted for the statement (the
    /// client's "1 row in set, 1 warning"); 0 elsewhere.
    pub warnings: u32,
    /// The SQL actually sent when Jnana rewrote the statement (Oracle's
    /// LIMIT as FETCH FIRST, a terminal's bind-variable block); `None`
    /// when it was sent as typed.
    pub sent: Option<String>,
}

/// The "Outcome unknown" words (the approved copy) for a COMMIT whose session
/// ended as `end` tells.
pub(crate) fn unknown_commit_words(end: Option<&crate::SessionEnd>) -> String {
    format!(
        "Outcome unknown. {} while COMMIT ran: the transaction may or may not be committed. Check the data before you redo any of it.",
        crate::commit_cut_by(end)
    )
}

/// A COMMIT that failed with nothing to say whether the server saved it.
pub(crate) const COMMIT_UNSURE: &str =
    "Whether the COMMIT went through is unknown: the transaction may or may not be committed. Check the data before you run any of it again.";

/// Whether `words`, a failed COMMIT's, say its outcome is not known. Nothing
/// that quotes them may then say the transaction is still open, or that
/// nothing was committed.
pub fn commit_is_unknown(words: &str) -> bool {
    words.starts_with("Outcome unknown.") || words.starts_with(COMMIT_UNSURE)
}

/// The error of grid edits whose COMMIT's outcome never came: they may or may
/// not be written, so it is never said that nothing was. `end`: why the
/// session ended, as it knows.
#[derive(Debug)]
pub struct CommitUnknown {
    pub error: String,
    pub end: Option<crate::SessionEnd>,
}

impl std::fmt::Display for CommitUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.error.starts_with("Outcome unknown.") {
            f.write_str(&self.error)
        } else {
            write!(f, "{}\n{}", unknown_commit_words(self.end.as_ref()), self.error)
        }
    }
}

impl std::error::Error for CommitUnknown {}

pub(crate) const SESSION_LOST: &str = "The connection to the server was lost. Reconnect to continue; the statement was not retried.";

/// Classification of a failed statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The server rejected or aborted the statement; the session is fine.
    Server,
    /// The session was already lost, so nothing was sent; Jnana never
    /// retries it. Offer [`Connection::reconnect`] and let the user run it
    /// again.
    SessionLost,
    /// The link dropped while the statement ran: it may or may not have
    /// taken effect ([`Outcome::Unknown`]).
    OutcomeUnknown,
    /// Refused right before it was sent, by the gate (the session changed
    /// since the run was checked) or by the driver (a bind with no value);
    /// nothing was sent.
    Refused,
    /// A cancel no server worded: Jnana stopped the statement itself,
    /// between two calls, or the server answered an interrupted statement as
    /// if it had finished. The error's words are Jnana's own
    /// ([`cancelled_between_calls`]).
    Cancelled,
}

/// The words for a statement Jnana stopped itself after `rows` rows, where
/// nothing of it was on the server.
pub(crate) fn cancelled_between_calls(rows: usize) -> String {
    format!("Cancelled after {rows} row{}. The server had nothing running.", if rows == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------------------
// Schema model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Table,
    View,
    MaterializedView,
}

impl ObjectKind {
    pub fn label(self) -> &'static str {
        match self {
            ObjectKind::Table => "table",
            ObjectKind::View => "view",
            ObjectKind::MaterializedView => "materialized view",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DbObject {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    /// Planner/statistics estimate, not an exact count.
    pub row_estimate: Option<i64>,
    pub size_bytes: Option<i64>,
}

/// The objects of one connection as loaded at a point in time, for sharing
/// between the sidebar, completion and the command palette.
#[derive(Debug, Clone)]
pub struct SchemaSnapshot {
    pub objects: Vec<DbObject>,
    pub loaded_at: chrono::DateTime<chrono::Local>,
}

impl SchemaSnapshot {
    pub fn new(objects: Vec<DbObject>) -> Self {
        Self { objects, loaded_at: chrono::Local::now() }
    }

    /// Case-insensitive lookup by schema and name.
    pub fn find(&self, schema: &str, name: &str) -> Option<&DbObject> {
        self.objects.iter().find(|o| o.schema.eq_ignore_ascii_case(schema) && o.name.eq_ignore_ascii_case(name))
    }

    /// Distinct schema names, in object order (objects are sorted by schema).
    pub fn schemas(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for o in &self.objects {
            if out.last() != Some(&o.schema.as_str()) {
                out.push(&o.schema);
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    /// Part of a foreign key, where the engine reads it with the columns
    /// (Oracle); elsewhere false, and the constraints tell.
    pub foreign_key: bool,
    /// The column's default expression, and also set for a column the
    /// server fills without one (identity, `auto_increment`): an insert may
    /// leave out any column with `Some`.
    pub default: Option<String>,
    /// The server computes it (`GENERATED ALWAYS AS (…)`, a virtual
    /// column): no value is ever sent for it.
    pub generated: bool,
    /// The base type a bound value is cast to, without modifiers
    /// (PostgreSQL: `format_type(atttypid, NULL)`); `None` elsewhere.
    pub bind_type: Option<String>,
    /// The column's comment; `None` when it has none. Read for the Table
    /// details (`table_details_part`): other column reads may leave it
    /// `None` without saying anything about the column.
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub version: String,
    /// The session's database: PostgreSQL `current_database()`, Oracle the
    /// service, MySQL `DATABASE()` (empty when none; updated after `USE`).
    pub current_database: String,
    /// The session's current schema: PostgreSQL `current_schema()`, Oracle
    /// `SYS_CONTEXT('USERENV','CURRENT_SCHEMA')`; empty on MySQL (a
    /// database is its schema) or when there is none. Read when the session
    /// opens or reconnects and after a statement that can change it (`SET
    /// search_path`, `ALTER SESSION SET CURRENT_SCHEMA`, `USE`, …).
    pub current_schema: String,
    pub current_user: String,
    /// Backend process / session id on the server, shown for transparency and
    /// used to cancel running statements.
    pub session_id: String,
}
