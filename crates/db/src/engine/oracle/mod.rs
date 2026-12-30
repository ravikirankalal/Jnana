//! Oracle: dialect, catalog, session driver and capabilities; `zone` shows
//! local timestamps in the session's time zone, `regions` names the zones of
//! zoned ones.

pub(crate) mod alter;
mod cancel;
pub(crate) use cancel::{
    CANCEL_AGAIN_AFTER, CANCEL_AGAIN_FOR, SessionNow, cancel_refused, cancel_refused_for_now, cancel_statement, session_lookups,
    session_now,
};
pub(crate) mod catalog;
pub(crate) mod dialect;
pub(crate) mod driver;
pub(crate) mod plan;
mod regions;
pub(crate) mod table;
mod zone;

use super::{BindStyle, Catalog, CatalogShape, DdlSource, EngineCapabilities, ObjectChildren, SCHEMA_LEVEL};
use crate::{Engine, ObjectKind, ServerInfo};

pub(crate) static DIALECT: dialect::OraDialect = dialect::OraDialect;

pub(crate) static SHAPE: CatalogShape = CatalogShape {
    containers: &[SCHEMA_LEVEL],
    kinds: &[ObjectKind::Table, ObjectKind::View, ObjectKind::MaterializedView],
    object_children: ObjectChildren::Columns,
};

pub(crate) static CAPABILITIES: EngineCapabilities = EngineCapabilities {
    engine: Engine::Oracle,
    server_read_only: false,
    transactional_ddl: false,
    explain_analyze: false,
    begins_explicitly: false,
    session_noun: "SID",
    multi_row_insert: false,
    ddl_source: DdlSource::Server,
    bind_style: BindStyle::Colon,
    catalog: &SHAPE,
    server_statement_timeout: false,
    cancels_early_stop: false,
    cancel_aborts_txn: false,
    confirm_commits_turns_autocommit_off: false,
    counts_changed_rows: false,
    details_by_part: true,
    reads_sql_mode: false,
};

pub(crate) struct OraCatalog;
pub(crate) static CATALOG: OraCatalog = OraCatalog;

impl Catalog for OraCatalog {
    fn shape(&self) -> &'static CatalogShape {
        &SHAPE
    }

    /// The user's own schema (upper-cased as Oracle stores it, then as typed).
    fn default_containers(&self, info: &ServerInfo) -> Vec<String> {
        vec![info.current_user.to_uppercase(), info.current_user.clone()]
    }
}

/// Why Oracle's control lane can't cancel, checked before the lane: a
/// verified break, no ALTER SYSTEM, no serial#, a server before 18.
pub(crate) fn cancel_precheck(
    version: &str,
    serial_known: bool,
    has_alter_system: Option<bool>,
    break_usable: bool,
    user: &str,
) -> Option<crate::control::CancelPath> {
    use crate::control::{CancelPath, CancelUnavailable, oracle_break_trusted};
    if break_usable && oracle_break_trusted() {
        return Some(CancelPath::Break);
    }
    if has_alter_system == Some(false) {
        return Some(CancelPath::Unavailable(CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: user.to_string() }));
    }
    if !serial_known {
        return Some(CancelPath::Unavailable(CancelUnavailable::SessionIdUnknown { user: user.to_string() }));
    }
    let major = catalog::oracle_major(version);
    if major != 0 && major < 18 {
        return Some(CancelPath::Unavailable(CancelUnavailable::ServerTooOld {
            version: version.trim_start_matches("Oracle").trim().to_string(),
        }));
    }
    None
}

/// Connect failures by the engine's own codes (moved from `connect::classify`).
#[allow(unused_variables)]
pub(crate) fn classify_connect_error(p: &crate::ConnectionProfile, msg: &str) -> Option<crate::ConnectError> {
    use crate::connect::{Classify, ConnectError, ConnectErrorKind, Stage, host_port};
    use crate::{OracleConnectBy, };
    let c = Classify::new(p, msg);
    let has = |s: &str| c.has(s);
    let auth = |extra: &str| c.auth(extra);
    let open = Stage::Open { target: p.database.clone() };
        if has("ora-01017") || has("ora-01005") || has("ora-01004") {
            return Some(auth(""));
        }
        // Refused with no error: not told as a wrong password.
        if has("refused the sign-in without saying why") {
            return Some(ConnectError::new(
                Stage::SignIn { user: p.user.clone() },
                ConnectErrorKind::Other,
                "The server refused the sign-in without saying why.",
                "Check the user and the password; the database’s own log may say why.",
                msg,
            ));
        }
        if has("ora-12514") || has("ora-12505") {
            let what = if p.engine_settings.oracle.connect_by == OracleConnectBy::Sid { "SID" } else { "service" };
            return Some(ConnectError::new(
                open,
                ConnectErrorKind::UnknownDatabase,
                format!("The listener doesn’t know the {what} “{}”.", p.database),
                if what == "SID" {
                    "Check the SID, or connect by service name."
                } else {
                    "Check the service name (such as ORCLPDB1 or FREEPDB1). An older database may need a SID."
                },
                msg,
            ));
        }
        if has("ora-12541") {
            return Some(ConnectError::new(
                Stage::Reach { host: p.host.clone(), port: p.port },
                ConnectErrorKind::PortClosed { suggest_port: None },
                format!("No Oracle listener on {}.", host_port(&p.host, p.port)),
                "Is the database running? Oracle usually listens on 1521.",
                msg,
            ));
        }
    None
}
