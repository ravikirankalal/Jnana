//! A table as it is on the server, in the detail needed to change it
//! ([`TableSchema`]). Read by `Connection::table_schema`.
//!
//! Not here: how it is read (`read`), the wanted state (`draft`), the
//! inspector's read-only details (`crate::inspect`).

use serde::{Deserialize, Serialize};

use crate::Engine;

/// One table, fully described.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSchema {
    pub engine: Engine,
    /// The server's version text (`ServerInfo::version`); it tells MariaDB
    /// from MySQL too.
    pub version: String,
    /// The catalog's spelling of the schema (not quoted).
    pub schema: String,
    /// The catalog's spelling of the name; empty for a new table.
    pub name: String,
    #[serde(default)]
    pub comment: Option<String>,
    /// In the server's order.
    #[serde(default)]
    pub columns: Vec<SchemaColumn>,
    /// Primary key, uniques, foreign keys, checks and the indexes that back
    /// none of those, in that order.
    #[serde(default)]
    pub keys: Vec<SchemaKey>,
    /// From the server's statistics, not counted.
    #[serde(default)]
    pub row_estimate: Option<i64>,
    /// Table and indexes, where the engine says.
    #[serde(default)]
    pub size_bytes: Option<i64>,
    /// The database's own types (enums, domains) usable for a column, as SQL.
    #[serde(default)]
    pub own_types: Vec<String>,
    /// Whether the signed-in user may alter it (for a new table: create one
    /// in the schema).
    #[serde(default)]
    pub rights: Rights,
    /// MySQL: a backslash in a string is an escape (false under
    /// `NO_BACKSLASH_ESCAPES`). Ignored elsewhere.
    #[serde(default)]
    pub backslash_escapes: bool,
    /// What narrows some changes and not others.
    #[serde(default)]
    pub limits: Limits,
}

/// What a table or its user allows only in part. Each `no_` names the
/// privilege the change would need.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Oracle `READ ONLY` table: adding and changing columns work, dropping
    /// and renaming don't.
    #[serde(default)]
    pub read_only_table: bool,
    /// MySQL: the bytes a character of the table's character set can take.
    #[serde(default)]
    pub char_bytes: Option<u8>,
    /// MySQL (not MariaDB) with `NO_ZERO_DATE`: the zero date a new NOT NULL
    /// date without a default would get is refused.
    #[serde(default)]
    pub no_zero_date: bool,
    /// MariaDB: the longest key of one column in an index; a longer value is
    /// indexed by its beginning only, with no more than a warning.
    #[serde(default)]
    pub index_key_bytes: Option<u32>,
    #[serde(default)]
    pub no_index: Option<String>,
    #[serde(default)]
    pub no_rename: Option<String>,
    #[serde(default)]
    pub no_drop_column: Option<String>,
    /// `(schema, table)` a new foreign key can't point at, for want of
    /// `REFERENCES` (PostgreSQL, Oracle; MariaDB asks for none).
    #[serde(default)]
    pub no_references: Vec<(String, String)>,
    /// What else hangs on a column (PostgreSQL; elsewhere keys say it all).
    #[serde(default)]
    pub dependents: Vec<Dependent>,
    /// PostgreSQL: the columns a view uses; their type can't change.
    #[serde(default)]
    pub viewed_columns: Vec<String>,
    /// PostgreSQL: the database's domains with their base type, and its enums
    /// with an empty one.
    #[serde(default)]
    pub type_bases: Vec<(String, String)>,
    /// PostgreSQL: the casts added to the server that happen by themselves
    /// when a value is stored, `(from, to)`.
    #[serde(default)]
    pub casts: Vec<(String, String)>,
}

/// Something that depends on a column, so that dropping the column drops it
/// too or is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependent {
    pub column: String,
    pub kind: DependentKind,
    /// Its name; a generated column's is the column's.
    pub name: String,
    /// The server refuses the drop while it is there; else it goes with it.
    pub refuses: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DependentKind {
    /// An index, also one that only names the column in its expression or
    /// condition.
    Index,
    /// A check or a key, this table's or another's.
    Constraint,
    /// Extended statistics.
    Statistics,
    /// A sequence the column owns.
    Sequence,
    /// A row security policy.
    Policy,
    Trigger,
    GeneratedColumn,
}

impl TableSchema {
    /// The column called `name`, as the server spells it.
    pub fn column(&self, name: &str) -> Option<&SchemaColumn> {
        self.columns.iter().find(|c| c.name == name)
    }

    /// The key or index called `name`.
    pub fn key(&self, name: &str) -> Option<&SchemaKey> {
        self.keys.iter().find(|k| k.name == name)
    }
}

/// A column.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaColumn {
    pub name: String,
    /// The type exactly as the server writes it, length and digits included
    /// (`numeric(12,2)`, `varchar(20)`, `int unsigned`).
    pub type_sql: String,
    pub nullable: bool,
    /// The default expression as SQL the server accepts back (a string's
    /// quotes included); `None` for no default or an identity column.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub identity: Option<Identity>,
    #[serde(default)]
    pub comment: Option<String>,
    /// Why its cells can't be edited (it can still be dropped).
    #[serde(default)]
    pub locked: Option<Locked>,
    /// MySQL: the column's collation when it is not the table's, restated by
    /// MODIFY.
    #[serde(default)]
    pub collation: Option<String>,
    /// MySQL: the `ON UPDATE` expression, restated by MODIFY.
    #[serde(default)]
    pub on_update: Option<String>,
}

/// A column the server fills itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Identity {
    /// PostgreSQL and Oracle `GENERATED ALWAYS AS IDENTITY`.
    Always,
    /// `GENERATED BY DEFAULT AS IDENTITY`.
    ByDefault,
    /// Oracle `GENERATED BY DEFAULT ON NULL AS IDENTITY`.
    ByDefaultOnNull,
    /// MySQL and MariaDB `AUTO_INCREMENT`.
    AutoIncrement,
}

/// Why a column can't be restated in full, so only dropped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locked {
    /// A generated (computed) column: shown, not edited.
    Generated,
    /// It has something Jnana doesn't restate, named as the server names it
    /// (`INVISIBLE`, `SRID 4326`, `COMPRESSED`).
    Attribute(String),
}

/// A primary key, unique, foreign key, check or index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaKey {
    pub name: String,
    pub kind: KeyKind,
    /// In key order. A check: the columns it names, as far as the server says.
    #[serde(default)]
    pub columns: Vec<KeyColumn>,
    /// It has something Jnana doesn't write (an expression, a condition,
    /// `INCLUDE`, deferrable…): it can be dropped, not edited. The text is
    /// the server's definition of it, to show.
    #[serde(default)]
    pub drop_only: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyColumn {
    pub name: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyKind {
    Primary,
    Unique,
    Foreign(ForeignRef),
    /// The condition as SQL, without `CHECK` and its outer brackets.
    Check(String),
    Index {
        unique: bool,
        /// `btree`, `gin`, `BTREE`, `NORMAL`…; `None` for the engine's own.
        #[serde(default)]
        method: Option<String>,
    },
}

/// Where a foreign key points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignRef {
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    pub on_delete: OnDelete,
    /// Kept when the key is made again; `NoAction` is not written.
    #[serde(default)]
    pub on_update: OnDelete,
}

/// A referential rule. [`OnDelete::NoAction`] and [`OnDelete::Restrict`] both
/// mean "refuse".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OnDelete {
    #[default]
    NoAction,
    Restrict,
    Cascade,
    SetNull,
    SetDefault,
}

/// Whether the signed-in user may make the change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rights {
    Allowed,
    /// PostgreSQL: only the owner (or a member of the owner) alters a table.
    NotOwner { owner: String },
    /// A privilege the user lacks, as the server names it (`ALTER`, `CREATE`,
    /// `ALTER ANY TABLE`).
    Missing { privilege: String },
    /// The connection or the server is read-only.
    ReadOnly,
    /// It could not be told; the server decides.
    #[default]
    Unknown,
}
