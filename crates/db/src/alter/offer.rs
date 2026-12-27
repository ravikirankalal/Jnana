//! What each engine has, so the page shows a choice or doesn't show it
//! ([`Offer`]): what it can't do isn't there, not even disabled.
//!
//! Not here: how a choice is written in SQL (`engine/<name>/alter.rs`), types
//! of the database itself (`TableSchema::own_types`).

use super::table::{Identity, OnDelete};
use crate::Engine;

/// A type offered in the type list, with the forms usually typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeChoice {
    pub name: &'static str,
    /// `["numeric(10,2)", "numeric(12,4)"]`; empty when the name is enough.
    pub usual: &'static [&'static str],
}

const fn plain(name: &'static str) -> TypeChoice {
    TypeChoice { name, usual: &[] }
}

const fn sized(name: &'static str, usual: &'static [&'static str]) -> TypeChoice {
    TypeChoice { name, usual }
}

/// The names as `format_type` writes them, so a type chosen reads back the same.
const POSTGRES: &[TypeChoice] = &[
    plain("bigint"),
    plain("integer"),
    sized("numeric", &["numeric(10,2)", "numeric(12,4)"]),
    plain("text"),
    sized("character varying", &["character varying(100)", "character varying(255)"]),
    plain("boolean"),
    plain("timestamp with time zone"),
    plain("date"),
    plain("uuid"),
    plain("jsonb"),
    plain("smallint"),
    plain("double precision"),
    plain("real"),
    sized("character", &["character(1)", "character(3)"]),
    plain("timestamp without time zone"),
    plain("time without time zone"),
    plain("interval"),
    plain("bytea"),
    plain("json"),
];

const MYSQL: &[TypeChoice] = &[
    plain("int"),
    plain("bigint"),
    sized("varchar", &["varchar(100)", "varchar(255)"]),
    sized("decimal", &["decimal(10,2)", "decimal(12,4)"]),
    plain("text"),
    plain("datetime"),
    plain("timestamp"),
    plain("date"),
    sized("tinyint", &["tinyint(1)"]),
    plain("json"),
    plain("smallint"),
    plain("double"),
    plain("float"),
    sized("char", &["char(1)", "char(3)"]),
    plain("longtext"),
    plain("time"),
    plain("blob"),
    sized("binary", &["binary(16)"]),
    sized("varbinary", &["varbinary(255)"]),
];

const ORACLE: &[TypeChoice] = &[
    sized("NUMBER", &["NUMBER(19)", "NUMBER(10,2)"]),
    sized("VARCHAR2", &["VARCHAR2(100 CHAR)", "VARCHAR2(255 CHAR)"]),
    plain("DATE"),
    sized("TIMESTAMP", &["TIMESTAMP(6)", "TIMESTAMP(6) WITH TIME ZONE"]),
    plain("CLOB"),
    sized("CHAR", &["CHAR(1 CHAR)"]),
    sized("NVARCHAR2", &["NVARCHAR2(100)"]),
    plain("BINARY_DOUBLE"),
    plain("BINARY_FLOAT"),
    plain("BLOB"),
    sized("RAW", &["RAW(16)"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// The engine's own types, the common ones first.
    pub types: &'static [TypeChoice],
    /// What the default cell offers on a whole-number key, and its word
    /// (`identity`, `auto_increment`).
    pub identity: (Identity, &'static str),
    pub on_delete: &'static [OnDelete],
    /// Checks are enforced, so they are shown.
    pub checks: bool,
    /// Columns of a table that exists can be reordered.
    pub reorder: bool,
    /// Columns of a new table can be reordered (every engine).
    pub reorder_new: bool,
    /// The whole plan is one transaction: a failure leaves the table as it was.
    pub all_or_nothing: bool,
    /// Text longer than a new, shorter limit refuses the change; it is never
    /// cut. (MySQL and MariaDB: the plan turns strict mode on.)
    pub shorter_text_refused: bool,
}

/// MySQL enforces checks from 8.0.16, MariaDB from 10.2.1.
fn enforces_checks(version: &str) -> bool {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u32>().ok());
    let v = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    if version.to_ascii_lowercase().contains("mariadb") { v >= (10, 2, 1) } else { v >= (8, 0, 16) }
}

impl Offer {
    /// For a server of `engine` and version text `version`.
    pub fn of(engine: Engine, version: &str) -> Offer {
        let all_or_nothing = engine.capabilities().transactional_ddl;
        let rules: &[OnDelete] = match engine {
            Engine::Postgres => &[OnDelete::NoAction, OnDelete::Cascade, OnDelete::SetNull, OnDelete::SetDefault],
            Engine::MySql | Engine::Oracle => &[OnDelete::NoAction, OnDelete::Cascade, OnDelete::SetNull],
        };
        Offer {
            types: match engine {
                Engine::Postgres => POSTGRES,
                Engine::MySql => MYSQL,
                Engine::Oracle => ORACLE,
            },
            identity: match engine {
                Engine::MySql => (Identity::AutoIncrement, "auto_increment"),
                Engine::Postgres | Engine::Oracle => (Identity::ByDefault, "identity"),
            },
            on_delete: rules,
            checks: engine != Engine::MySql || enforces_checks(version),
            reorder: engine == Engine::MySql,
            reorder_new: true,
            all_or_nothing,
            shorter_text_refused: true,
        }
    }
}
