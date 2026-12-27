//! PostgreSQL: dialect, catalog, session driver and capabilities.

pub(crate) mod alter;
pub(crate) mod catalog;
pub(crate) mod ddl;
pub(crate) mod dialect;
pub(crate) mod driver;
pub(crate) mod plan;
pub(crate) mod table;

use super::{BindStyle, Catalog, CatalogShape, DdlSource, EngineCapabilities, ObjectChildren, SCHEMA_LEVEL};
use crate::{Engine, ObjectKind, ServerInfo};

pub(crate) static DIALECT: dialect::PgDialect = dialect::PgDialect;

pub(crate) static SHAPE: CatalogShape = CatalogShape {
    containers: &[SCHEMA_LEVEL],
    kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::MaterializedView],
    object_children: ObjectChildren::Columns,
};

pub(crate) static CAPABILITIES: EngineCapabilities = EngineCapabilities {
    engine: Engine::Postgres,
    server_read_only: true,
    transactional_ddl: true,
    explain_analyze: true,
    begins_explicitly: true,
    session_noun: "pid",
    multi_row_insert: true,
    ddl_source: DdlSource::Composed,
    bind_style: BindStyle::Dollar,
    catalog: &SHAPE,
    server_statement_timeout: true,
    cancels_early_stop: true,
    cancel_aborts_txn: true,
    confirm_commits_turns_autocommit_off: false,
    counts_changed_rows: false,
    details_by_part: false,
    reads_sql_mode: false,
};

pub(crate) struct PgCatalog;
pub(crate) static CATALOG: PgCatalog = PgCatalog;

impl Catalog for PgCatalog {
    fn shape(&self) -> &'static CatalogShape {
        &SHAPE
    }

    /// `search_path` is `"$user", public` by default.
    fn default_containers(&self, info: &ServerInfo) -> Vec<String> {
        vec![info.current_user.clone(), "public".into()]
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
        if has("28p01") || has("password authentication failed") || has("authentication failed") {
            return Some(auth(""));
        }
        if has("28000") {
            return Some(auth(&format!("The server’s rules (pg_hba.conf) don’t let {user} sign in from here, or the role can’t log in.")));
        }
        if has("3d000") || (has("database") && has("does not exist")) {
            return Some(ConnectError::new(
                open,
                ConnectErrorKind::UnknownDatabase,
                format!("There’s no database “{}” on this server.", p.database),
                "Check the name, or leave it empty and pick one after connecting.",
                msg,
            ));
        }
    None
}
