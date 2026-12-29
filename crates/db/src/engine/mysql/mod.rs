//! MySQL and MariaDB: dialect, catalog, session driver and capabilities.

pub(crate) mod alter;
pub(crate) mod catalog;
pub(crate) mod dialect;
pub(crate) mod driver;
pub(crate) mod plan;
pub(crate) mod table;

use super::{BindStyle, Catalog, CatalogShape, DdlSource, EngineCapabilities, ObjectChildren, SCHEMA_LEVEL};
use crate::{Engine, ObjectKind, ServerInfo};

pub(crate) static DIALECT: dialect::MyDialect = dialect::MyDialect;

/// MySQL calls its containers databases; the tree keeps "Schema" (open item C6).
/// It has no materialized views.
pub(crate) static SHAPE: CatalogShape = CatalogShape {
    containers: &[SCHEMA_LEVEL],
    kinds: &[ObjectKind::Table, ObjectKind::View],
    object_children: ObjectChildren::Columns,
};

pub(crate) static CAPABILITIES: EngineCapabilities = EngineCapabilities {
    engine: Engine::MySql,
    server_read_only: true,
    transactional_ddl: false,
    explain_analyze: true,
    begins_explicitly: true,
    session_noun: "thread",
    multi_row_insert: true,
    ddl_source: DdlSource::Server,
    bind_style: BindStyle::Question,
    catalog: &SHAPE,
    // MySQL's `max_execution_time` stops only a SELECT: Jnana's own timer
    // covers the rest (MariaDB's `max_statement_time` covers all: there the
    // timer waits a little longer, and finds nothing to cancel).
    server_statement_timeout: false,
    cancels_early_stop: true,
    cancel_aborts_txn: false,
    confirm_commits_turns_autocommit_off: true,
    counts_changed_rows: true,
    details_by_part: false,
    reads_sql_mode: true,
};

pub(crate) struct MyCatalog;
pub(crate) static CATALOG: MyCatalog = MyCatalog;

impl Catalog for MyCatalog {
    fn shape(&self) -> &'static CatalogShape {
        &SHAPE
    }

    fn default_containers(&self, info: &ServerInfo) -> Vec<String> {
        vec![info.current_database.clone()]
    }
}

/// Connect failures by the engine's own codes (moved from `connect::classify`).
#[allow(unused_variables)]
pub(crate) fn classify_connect_error(p: &crate::ConnectionProfile, msg: &str) -> Option<crate::ConnectError> {
    use crate::connect::{Classify, ConnectError, ConnectErrorKind, Stage};
    let c = Classify::new(p, msg);
    let has = |s: &str| c.has(s);
    let auth = |extra: &str| c.auth(extra);
    let user = &p.user;
    let open = Stage::Open { target: p.database.clone() };
        // 1044 (also what MySQL says for a database that does not exist
        // when the user has no global privileges) before 1045: both say
        // "Access denied for user".
        if has("error 1044") {
            return Some(ConnectError::new(
                open,
                ConnectErrorKind::UnknownDatabase,
                format!("“{}” doesn’t exist, or {user} may not use it.", p.database),
                "Check the name, or leave it empty and pick one after connecting.",
                msg,
            ));
        }
        if has("error 1045") || has("access denied for user") {
            return Some(auth(""));
        }
        if has("error 1049") || has("unknown database") {
            return Some(ConnectError::new(
                open,
                ConnectErrorKind::UnknownDatabase,
                format!("There’s no database “{}” on this server.", p.database),
                "Check the name, or leave it empty and pick one after connecting.",
                msg,
            ));
        }
        if has("error 1130") || has("is not allowed to connect") {
            return Some(auth(&format!("The server doesn’t let {user} connect from this computer.")));
        }
    None
}
