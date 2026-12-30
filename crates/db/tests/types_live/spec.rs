//! The shape of an engine's tables: its types with their values, its setups
//! of a session, what is documented to differ, and the few SQL forms the
//! runner can't write the same way for every engine.
//!
//! Not here: any engine's own tables (`postgres`, `mysql`, `mariadb`,
//! `oracle`), the runner (`run`).
//!
//! The names engines share and mean differently, each a row of an engine's
//! `same_names` with what that engine shows:
//! DATE (Oracle's has a time of day), TIMESTAMP (MySQL's is converted by the
//! session's zone, the others keep what was written), TIMESTAMP WITH TIME
//! ZONE (Oracle keeps the zone, PostgreSQL converts), TIME (PostgreSQL to
//! 24:00, MySQL to ±838 h), FLOAT (PostgreSQL's is double, MySQL's single,
//! Oracle's a NUMBER), REAL (MySQL's is double), DECIMAL without a size
//! (MySQL's is (10,0) and rounds), BOOLEAN (MySQL's is tinyint(1)), CHAR
//! (padding shown or not), VARCHAR '' (NULL in Oracle), BIT (a string of bits
//! or a number), INTERVAL, JSON (kept as written, normalised, or longtext),
//! UUID and INET (PostgreSQL's and MariaDB's write them their own way).

use super::report::Way;

/// How the server is asked whether two values of a type are the same.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Same {
    /// By the type's own equality (NULL equal to NULL).
    Value,
    /// By their text: for types with no equality, or one that calls unlike
    /// values equal (a box by its area, char(n) without its spaces, a
    /// collation that takes `a` for `A`).
    Text,
    /// As JSON documents (MySQL, Oracle).
    Json,
    /// As large objects (Oracle).
    Lob,
}

/// One type and the values it is tried with.
#[derive(Clone, Copy)]
pub struct Type {
    /// Its row in the table, and (letters and digits) part of its table's name.
    pub label: &'static str,
    /// As written in CREATE TABLE.
    pub sql: &'static str,
    /// The catalog's (or documentation's) name of the type it covers.
    pub server_name: &'static str,
    pub same: Same,
    /// Also tried as a primary key.
    pub key: bool,
    /// The first version that has it, as the engine's `major_version` counts.
    pub since: u32,
    /// The server's own text of `{v}`, when the engine's usual form is not it.
    pub shown: Option<&'static str>,
    /// Written after the column list of CREATE TABLE; `{t}` is the table's
    /// name (Oracle's nested tables).
    pub clause: &'static str,
    /// Label and SQL expression. A NULL row is added by the runner. A label
    /// starting `huge` is left out of the keys.
    pub values: &'static [(&'static str, &'static str)],
}

/// A type in the common shape: `ty("int4", &[…])`.
pub const fn ty(name: &'static str, values: &'static [(&'static str, &'static str)]) -> Type {
    Type { label: name, sql: name, server_name: name, same: Same::Value, key: true, since: 0, shown: None, clause: "", values }
}

impl Type {
    pub const fn written(mut self, sql: &'static str) -> Self {
        self.sql = sql;
        self
    }
    pub const fn covers(mut self, server_name: &'static str) -> Self {
        self.server_name = server_name;
        self
    }
    pub const fn by_text(mut self) -> Self {
        self.same = Same::Text;
        self
    }
    pub const fn compared(mut self, same: Same) -> Self {
        self.same = same;
        self
    }
    pub const fn no_key(mut self) -> Self {
        self.key = false;
        self
    }
    pub const fn since(mut self, version: u32) -> Self {
        self.since = version;
        self
    }
    pub const fn shown_as(mut self, sql: &'static str) -> Self {
        self.shown = Some(sql);
        self
    }
    pub const fn with_clause(mut self, clause: &'static str) -> Self {
        self.clause = clause;
        self
    }

    pub fn slug(&self) -> String {
        self.label.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
    }
}

/// A difference that is meant, with its reason. `ty` and `value` may be `*`.
pub struct Expected {
    pub ty: &'static str,
    pub way: Way,
    pub value: &'static str,
    pub why: &'static str,
}

/// A way a session is set up, and how it is set back. Reads (shown, literal)
/// are checked under each.
pub struct Variant {
    pub name: &'static str,
    pub set: &'static [&'static str],
    pub reset: &'static [&'static str],
    /// The export's INSERTs are loaded under it too.
    pub sql: bool,
    /// Rows are found by their keys under it too.
    pub keys: bool,
}

/// One engine's meaning of a name other engines also use.
pub struct SameName {
    pub name: &'static str,
    pub sql: &'static str,
    pub input: &'static str,
    /// What Jnana should show; `None` for NULL.
    pub shown: Option<&'static str>,
    pub note: &'static str,
}

/// Everything the runner needs about one engine.
pub struct Spec {
    pub types: &'static [Type],
    /// Built-in types with no row, each with the reason.
    pub excluded: &'static [(&'static str, &'static str)],
    /// One built-in type's name per row; empty where the server has no such
    /// catalog, and `documented` is the list.
    pub catalog_types: &'static str,
    pub documented: &'static [&'static str],
    /// The session's version as `Type::since` counts it, one row.
    pub major_version: &'static str,
    /// The schema the fixtures are made in, one row.
    pub schema: &'static str,
    /// Types made before the tables, dropped after them.
    pub setup: &'static [&'static str],
    pub teardown: &'static [&'static str],
    /// Around the inserts that make the fixtures (MySQL's zero dates).
    pub fixture_set: &'static [&'static str],
    pub fixture_reset: &'static [&'static str],
    /// The first is the session as Jnana opens it and sets nothing.
    pub variants: &'static [Variant],
    /// Run before the same names are read.
    pub same_name_setup: &'static [&'static str],
    pub same_names: &'static [SameName],
    pub expected: &'static [Expected],
    /// Type label and a text typed into a cell of it that the type can't hold
    /// as typed. What the server stored instead is noted.
    pub misfits: &'static [(&'static str, &'static str)],
    /// The server's own text of a column or expression.
    pub text: fn(&str) -> String,
    /// A condition: `column` holds the same value as `other` (a literal or a
    /// subquery) of type `ty`.
    pub same: fn(&Type, &str, &str) -> String,
    /// `DROP TABLE` that is content when the table is not there.
    pub drop_table: fn(&str) -> String,
    /// A table's name as the catalog stores the unquoted name.
    pub stored: fn(&str) -> String,
    /// One row for column `column` of `schema.table`: the type's full name
    /// (with length, precision) and its bare catalog name.
    pub column_type: fn(&str, &str, &str) -> String,
    /// Whether `said` is the full name the server calls `.0`.
    pub name_is: fn(&str, &str) -> bool,
    /// Whether the server's name `.0` is what was offered as `.1`.
    pub offered_is: fn(&str, &str) -> bool,
    /// Whether the grid's header names the type the server calls `bare`.
    pub grid_name_is: fn(&str, &str) -> bool,
}
