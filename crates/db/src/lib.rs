//! Database layer: one enum-dispatched backend per engine, a shared result model,
//! and the activity log that records every statement Jnana sends to a server.
//!
//! This file is the crate root: the module list, the public re-exports, the
//! process runtime, the [`Engine`] enum and a little gate glue. Every concept
//! below lives in its own child module and is re-exported here, so
//! `jnana_db::X` paths do not depend on where `X` is defined.
//!
//! Children of this root that own a concept (the rest are the engine and
//! feature modules listed in the `mod` block):
//! - `results`: the result and schema model (`ResultSet`, `Column`, `Outcome`,
//!   `DbObject`, `SchemaSnapshot`, `ServerInfo`, error kinds).
//! - `budget`: how much of long binary and LOB values a result holds.
//! - `activity`: the activity log and everything that tags a row (`ActivityLog`,
//!   `Tracer`, `AgentTag`, origins, notes) and the task-locals naming who runs.
//! - `sessions`: session ids, backends and the connection event stream.
//! - `connection`: `Shared` and `Connection` (connect, pool, sessions, close,
//!   metadata reads).
//! - `setup`: session setup and checks, the cancel-path decision, lane openers.
//!
//! Not here: one session's state machine (`session.rs`), the pool's rules
//! (`pool.rs`), the gate's rules (`gate.rs`), the per-engine drivers
//! (`engine/`).

pub mod agents;
pub mod alter;
mod bare_read;
pub mod bind;
mod budget;
pub mod catalog;
pub mod commits;
pub mod connect;
pub mod console;
pub mod engine;
pub mod control;
pub mod error;
pub mod discover;
pub mod fmt;
pub mod found;
pub mod fuzzy;
pub mod gate;
pub mod files;
pub mod history;
pub mod import;
pub mod inspect;
pub mod limits;
pub mod parse;
pub mod meta;
pub mod names;
mod outside;
pub mod plan;
pub mod pool;
mod activity;
mod connection;
mod link_probe;
mod profile;
mod refused;
mod reserved;
mod results;
mod run;
mod sessions;
mod setup;
mod stop_keys;
mod user;
pub mod sql;
pub mod store;
pub mod suggest;
pub mod stream;
pub mod tns;
pub mod tls;
pub mod unproven;
pub mod safety;
pub mod session;
pub mod ssh;
mod url;

pub use activity::*;
pub use budget::*;
pub use connection::*;
pub use results::*;
pub use sessions::*;
use setup::*;

pub use history::{
    ColumnsOf, History, HistoryEntry, HistoryLimits, ImportedFrom, ImportedStatement, MovedHistory, OftenUsed, QueryKey, QuerySummary, RunFilter,
    HistoryRunId, RunPage, RunRecord, RunSource, SourceKind, StatusFilter,
    ACTIVITY_CAP, ActivityRecord, StoredActivity,
};
pub use agents::{
    AgentAllow, AgentPrefs, AllowKind, AllowedClient, BringToFront, CodeLimit, CodeRunLimits,
};
pub use agents::code_runs::{CodeRefs, CodeSha, CodeStepRef, CodeStore, RunId as CodeRunId};
pub use alter::{
    AlterPlan, AlterStep, ApplyEvent, ApplyOutcome, ApplyReport, CHECK_LIMIT, Change, CheckAnswer, CheckWhat, ColumnDefault,
    ColumnLine, Conflict, ConflictWhy, DRAFT_VERSION, Dependent, DependentKind, Draft, DraftCheck, DraftKey, DraftKeyColumn, DraftLine, Effect, ForeignRef,
    Identity, KeyColumn, KeyKind, KeyLine, KeyRole, KeyTarget, Limits, LineId, LineState, Locked, NewKey, NotStarted, Offer, OnDelete,
    FitContext, Problem, ProblemWhat, RebaseNote, Rebased, Rights, Risk, SchemaColumn, SchemaKey, StepState, TableSchema,
    TypeChoice, TypeFit, Unfit,
};
pub use catalog::{CatalogColumn, ForeignKey};
pub use error::{DbError, error_excerpt};
pub use inspect::{ConstraintInfo, ConstraintKind, DetailsPart, IndexInfo, PartialDetails, TableDetails};
pub use plan::{Plan, PlanNode};
pub use profile::{
    ConnectionProfile, DEFAULT_AUTO_ROLLBACK, DEFAULT_KEEP_ALIVE, DEFAULT_MAX_SESSIONS, EngineMark, EngineSettings, Environment, Flavor, MySqlSettings,
    OracleConnectAs, OracleConnectBy, OracleSettings, PasswordSource, PgSettings, ReconnectMode, SshAuth, SshHop,
    SshTunnel, TabColor, TlsMode, MAX_SESSIONS_RANGE, clamp_sessions,
};
pub use store::{
    ColumnPins, ConnectionLinks, FavoriteTable, FavoriteTables, HintKey, HintUses, MovedFavorites, NamePrefs, PasswordStorage, Preferences, RecentHost, RecentHosts, SecretClear, SidebarGroup,
    SuggestPrefs,
    SidebarPrefs, SidebarSort, Store, ThemeMode, EDITOR_FONT_SIZE, ConnectionsTrouble, FileWhy,
};
pub use connect::{ConnectError, ConnectErrorKind, DatabaseInfo, Fix, SchemaInfo, Speaker, Stage, StageState, connection_report, without_secrets};
pub use safety::{CheckKind, StatementClass, check_kind};
pub use commits::{Irreversible, commits_implicitly, irreversible};
pub(crate) use commits::commits_nothing_on;
pub use session::{
    Clock, Epoch, InFlight, Link, LostTxn, RollbackCause, RunId, SessionEnd, SessionEvent, SessionEvents, SessionSnapshot, commit_cut_by,
    SystemClock, TxnError, TxnId, TxnInfo, TxnOrigin, Writes, zero_is_unknown, AgentParty, Held, Party, Share,
    Asked, Counted, Door, Seen, Stake, Verdict, Word, persons_stake, stakes,
};
pub use gate::{ConfirmToken, Confirmation, Gated, Reason, RefuseReason, Refusal, RunRequest, Who};
#[cfg(any(test, feature = "test-support"))]
pub use session::ManualClock;
pub use engine::refused_at;
pub use refused::{send_again, was_refused};
pub use ssh::{HopResult, ssh_own_words, ssh_reason, test_tunnel, test_tunnel_to};
#[cfg(any(test, feature = "test-support"))]
pub use ssh::fake_ssh;
pub use ssh::{
    AllowedProgram, SshAnswer, SshAnswerError, SshAnswered, SshChangedKey, SshPrompt, SshQuestion, SshSecret, SshServer, SshStep,
    SshStepState, SshWaiting, allowed_programs, answer_ssh, by_person, dismiss_ssh, forget_program, ssh_changed_key, ssh_waiting,
    ssh_waiting_changes, test_tunnel_live,
};
pub use ssh::{SshWorked, end_ssh_programs, keep_ssh_secret, ssh_program_said, ssh_tunnel_changes, take_ssh_worked, within_limit};

/// What is said of a connection whose SSH tunnel says nothing, to the person
/// and to agents alike.
pub const TUNNEL_SILENT: &str = "The SSH tunnel isn’t answering. Nothing was closed or sent again: it goes on by itself if the far end answers, and the user’s Reconnect closes it.";
pub use tls::CertInfo;
pub use stream::{CHUNK_ROWS, FIRST_CHUNK_ROWS, MoreResult, Notice, StreamEvent, StreamOutcome, StreamSummary};
pub use control::{BlockedBy, CancelError, CancelPath, CancelUnavailable, Capabilities, Closing, PRESS_NOT_COUNTED, shows_statement};
pub use meta::{MetaError, MetaPriority, MetaRequest, MetaSlot, MetaTicket};
#[cfg(any(test, feature = "test-support"))]
pub use meta::{FAKE_LOST, FakeMeta};
pub use run::{RunCancel, RunClock, RunDone, RunDropped, RunHandle, RunMarks};
pub use stop_keys::{StopPress, stop_key_down, stop_key_up, stop_keys_released};
pub use pool::{Acquire, AcquireError, Borrower, IDLE_CLOSE, Lease, Pin, PoolSnapshot, PooledConn, TerminalConn, UiConnection};
#[cfg(any(test, feature = "test-support"))]
pub use run::RunProbe;
pub use user::{AgentEnded, EditBy, EditFailure, EditFailureKind, EndedHow, NEEDS_WORD, SchemaOwed, SilentSession, UserSession};
pub use bind::{Bind, BindError, BoundStatement};
pub use engine::{
    BindStyle, Catalog, CatalogShape, ContainerLevel, DdlSource, Dialect, EngineCapabilities, LiteralStyle, ObjectChildren,
    StatementKind,
};

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------

/// The process-wide tokio runtime all database I/O runs on. The drivers need a
/// tokio reactor, which GPUI's executor does not provide.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tls::install_provider();
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("jnana-db")
            // The statement path nests deeply (an edit's read behind its own
            // savepoint), and debug builds' frames are large: tokio's 2 MB is
            // near its end. Reserved, not used, so it costs nothing.
            .thread_stack_size(8 * 1024 * 1024)
            .enable_all()
            .build()
            .expect("starting the database runtime")
    })
}

/// Runs `work`; a panic in it comes back as the words of an ordinary error,
/// so a fault of Jnana's own never leaves a wait without an end. The panic
/// hook records it as any other.
pub async fn contained<T>(doing: &str, work: impl std::future::Future<Output = T>) -> Result<T, String> {
    futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(work)).await.map_err(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "no message".into());
        format!("Jnana hit an internal error while {doing}: {what}")
    })
}

/// Runs `fut` on [`runtime`]. The returned handle is a plain future, so it can be
/// awaited from any executor (e.g. a GPUI background or foreground task);
/// it resolves to `Err` only if the task panicked.
pub fn spawn<F>(fut: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(fut)
}

// ---------------------------------------------------------------------------
// Connection profiles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Engine {
    Postgres,
    MySql,
    Oracle,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Postgres, Engine::MySql, Engine::Oracle];

    /// The engine assumed where no connection is known (a table tab whose
    /// profile is gone or not loaded yet): standard SQL, PostgreSQL quoting.
    pub const DEFAULT: Engine = Engine::Postgres;

    pub fn label(self) -> &'static str {
        match self {
            Engine::Postgres => "PostgreSQL",
            Engine::MySql => "MySQL",
            Engine::Oracle => "Oracle",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Engine::Postgres => "PG",
            Engine::MySql => "MY",
            Engine::Oracle => "OR",
        }
    }

    /// Other ports the engine is commonly found on (the connect hint).
    pub fn alternate_ports(self) -> &'static [u16] {
        match self {
            Engine::Postgres => &[5432, 5433, 5434, 5435],
            Engine::MySql => &[3306, 3307, 3308, 33060],
            Engine::Oracle => &[1521, 1522, 1523, 2484],
        }
    }

    /// The Open stage selects a database ("Select shop") rather than opening it.
    pub fn selects_database(self) -> bool {
        matches!(self, Engine::MySql)
    }

    /// The profile can name a TNS alias, and TLS comes from a wallet (transport).
    pub fn uses_tns(self) -> bool {
        matches!(self, Engine::Oracle)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Engine::Postgres => 5432,
            Engine::MySql => 3306,
            Engine::Oracle => 1521,
        }
    }

    pub fn default_user(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::MySql => "root",
            Engine::Oracle => "system",
        }
    }

    pub fn default_database(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::MySql => "",
            Engine::Oracle => "FREEPDB1",
        }
    }
}

// ---------------------------------------------------------------------------
// Gate glue shared by the session and the run
// ---------------------------------------------------------------------------

/// A ready-to-run preview query for a table, in `engine`'s dialect.
pub fn preview_sql(engine: Engine, obj: &DbObject, limit: usize) -> String {
    engine.dialect().preview(&obj.schema, &obj.name, limit, false)
}

/// Why a gated run stopped before anything was sent.
pub(crate) enum GateStop {
    Confirm(Confirmation),
    Refused(Refusal),
}

impl GateStop {
    pub(crate) fn into_gated<T>(self) -> Gated<T> {
        match self {
            GateStop::Confirm(c) => Gated::NeedsConfirmation(c),
            GateStop::Refused(r) => Gated::Refused(r),
        }
    }
}

/// What `exec` did with one statement.
pub(crate) struct Executed {
    pub outcome: StreamOutcome,
    pub elapsed: Duration,
    pub kind: Option<ErrorKind>,
    /// An end (`Purpose::End`) that found its transaction already ended.
    pub end_gone: bool,
    pub note: Option<String>,
    /// The statement reached the server.
    pub sent: bool,
    /// The SQL sent, when it was a rewrite of what was typed
    /// ([`StatementResult::sent`]).
    pub rewritten: Option<String>,
}

/// Whether a statement commits the open transaction: a COMMIT (typed, or
/// Jnana's for the user's Commit), or one that commits implicitly.
pub(crate) fn statement_commits(step: session::TxnStep, purpose: session::Purpose) -> bool {
    use session::{Purpose, TxnEnd, TxnStep};
    matches!(step, TxnStep::Commits | TxnStep::CommitsAndOpens) || matches!(purpose, Purpose::End { end: TxnEnd::Commit, .. })
}

/// What became of `stmt`, running when the link dropped: undone with the
/// open transaction it ran in, unless it was the statement committing it
/// (or ran in autocommit), whose outcome is unknown.
pub(crate) fn in_flight_of(stmt: &str, step: session::TxnStep, purpose: session::Purpose, txn: Option<TxnId>) -> InFlight {
    let statement = stmt.trim().to_string();
    let commits = statement_commits(step, purpose);
    match txn {
        Some(txn) if !commits => InFlight::RolledBack { statement, txn },
        _ => InFlight::Unknown { statement },
    }
}

/// Shared helper: classify a statement so a zero-row text-protocol result can be
/// told apart from a DML acknowledgement.
pub(crate) fn returns_rows(stmt: &str) -> bool {
    let kw = sql::first_keyword(stmt);
    matches!(
        kw.as_str(),
        "SELECT" | "WITH" | "SHOW" | "VALUES" | "TABLE" | "EXPLAIN" | "DESCRIBE" | "DESC" | "PRAGMA"
    ) || stmt.to_ascii_uppercase().contains(" RETURNING ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(sql: &str) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "c".into(),
            connection_id: None,
            seq: 0,
            origin: Origin::User,
            sql: sql.into(),
            elapsed: Duration::ZERO,
            status: Ok(String::new()),
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: None,
            agent: None,
            name: None,
            notices: Vec::new(),
            tab: None,
            own: None,
            note: None,
            cancelled_by: None,
            cancelled_here: false,
            txn: None,
            error_position: None,
        }
    }

    /// The export writes the server's position only when it sent one.
    #[test]
    fn the_activity_export_carries_the_error_position_only_when_set() {
        let failed = ActivityEntry {
            status: Err("ERROR 42703: column \"refund_at\" does not exist".into()),
            error_position: Some(7),
            ..entry("select refund_at from orders")
        };
        assert_eq!(failed.export_json()["position"], 7);
        assert!(entry("select 1").export_json().get("position").is_none());
        let no_position = ActivityEntry { status: Err("ERROR 1054 (42S22): Unknown column".into()), ..entry("select x") };
        assert!(no_position.export_json().get("position").is_none());

        // Built as the log builds it: sent with leading whitespace (P 13).
        let raw = pg_error_for_test("42703", "column \"refund_at\" does not exist", Some(13), None, None);
        let e = ActivityEntry::failed_for_test(Engine::Postgres, "  \n  select refund_at from orders\n", &raw);
        assert_eq!((e.sql.as_str(), e.error_position), ("select refund_at from orders", Some(7)));
        assert_eq!(e.status, Err("ERROR 42703: column \"refund_at\" does not exist".to_string()));
        assert_eq!(error_excerpt(&e.sql, 7)[1], "               ^");
    }

    #[test]
    fn the_activity_export_carries_the_agent_name_and_the_code_reference() {
        let tag = AgentTag::new("Claude Code".into());
        tag.set_reason(Some("Table sizes"));
        tag.set_agent_name(Some(" RaviBot "));
        let sha = agents::code_runs::CodeSha::of("return 1");
        tag.set_code_step(Some(agents::code_runs::CodeStepRef {
            run: agents::code_runs::RunId(4),
            step: 6,
            sha: sha.clone(),
            saved: Some("Sizes".into()),
        }));
        let e = ActivityEntry { agent: tag.active_note(), ..entry("select 1") };
        let j = e.export_json();
        assert_eq!(j["origin"], "agent");
        assert_eq!(j["agent"], "Claude Code");
        assert_eq!(j["agent_name"], "RaviBot");
        assert_eq!(j["reason"], "Table sizes");
        assert_eq!(j["code_run"], "c4");
        assert_eq!(j["code_step"], 6);
        assert_eq!(j["code_sha"], sha.as_str());
        assert_eq!(j["code_saved"], "Sizes");
        assert_eq!(j["ok"], true);

        // A user's row has none of it.
        let j = ActivityEntry { status: Err("ERROR: boom".into()), ..entry("select 1") }.export_json();
        assert_eq!(j["origin"], "user");
        assert_eq!(j["error"], "ERROR: boom");
        for key in ["agent", "agent_name", "code_run", "code_step", "code_sha", "code_saved"] {
            assert!(j.get(key).is_none(), "{key}");
        }
        // Outside a code run the agent's rows carry no code reference.
        tag.set_code_step(None);
        let j = ActivityEntry { agent: Some(tag.note()), ..entry("select 1") }.export_json();
        assert!(j.get("code_run").is_none());
        assert_eq!(j["agent_name"], "RaviBot");
    }

    #[test]
    fn a_statements_row_carries_what_the_server_said_verbatim_and_in_order() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let said = vec![
            Notice {
                severity: "WARNING",
                message: "  there is no transaction in progress ".into(),
                detail: Some("Line 1\nLine 2".into()),
                hint: Some("COMMIT only ends one".into()),
            },
            Notice { severity: "NOTICE", message: "table \"t\" does not exist, skipping".into(), detail: None, hint: None },
            Notice { severity: "Warning", message: "Data truncated for column 'x' at row 1 (Code 1265)".into(), detail: None, hint: None },
            Notice { severity: "OUTPUT", message: "".into(), detail: None, hint: None },
        ];
        tracer.record_with_notices(Origin::User, "commit", None, Duration::from_millis(3), Ok("0 affected".into()), said.clone());
        // A failed statement keeps what the server said before the error.
        tracer.record_with_notices(Origin::User, "select boom()", None, Duration::ZERO, Err("ERROR: boom".into()), said[1..2].to_vec());
        tracer.record(Origin::Internal, "-- read DBMS_OUTPUT", Instant::now(), Ok("0 lines".into()));
        let rows = log.since(0);
        assert_eq!(rows[0].notices, said, "every notice, its level and text as sent, in order");
        assert_eq!(rows[0].elapsed, Duration::from_millis(3));
        assert_eq!(rows[1].notices, said[1..2]);
        assert!(rows[1].status.is_err());
        assert!(rows[2].notices.is_empty(), "Jnana's own rows carry none");
        assert!(ActivityEntry::default().notices.is_empty());
        // The export writes them too; a row without any has no key.
        let j = rows[0].export_json();
        assert_eq!(j["notices"][0]["severity"], "WARNING");
        assert_eq!(j["notices"][0]["message"], "  there is no transaction in progress ");
        assert_eq!(j["notices"][0]["detail"], "Line 1\nLine 2");
        assert_eq!(j["notices"][0]["hint"], "COMMIT only ends one");
        assert!(j["notices"][1].get("detail").is_none());
        assert_eq!(j["notices"][3]["message"], "");
        assert_eq!(j["notices"].as_array().map(Vec::len), Some(4));
        assert!(rows[2].export_json().get("notices").is_none());
    }

    #[test]
    fn jnanas_own_words_about_a_statement_are_its_note_not_a_notice() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let ids = session::IdSource::default();
        let txn = ids.next_txn();
        let rolled_back = lost_note(&InFlight::RolledBack { statement: "update t set v = 2".into(), txn });
        let unknown = lost_note(&InFlight::Unknown { statement: "commit".into() });
        assert_eq!(rolled_back, (NoteTone::Muted, format!("Rolled back with transaction {txn}")));
        assert_eq!(unknown, (NoteTone::Unknown, "Outcome unknown".to_string()));
        let drift = drift_note("Turning autocommit on committed the open transaction.".to_string());
        assert_eq!(drift.0, NoteTone::Warning, "a drift note is a warning");
        // How a statement was sent is news, not a warning.
        let ran_as = drift_note("Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)".to_string());
        assert_eq!(ran_as, (NoteTone::Muted, "Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)".to_string()));
        let rewrite = console::limit::oracle_limit("select * from t limit 10", Some(19)).expect("rewritten");
        assert_eq!(drift_note(rewrite.note).0, NoteTone::Muted, "the rewrite's own note reads muted");
        let said = vec![Notice { severity: "NOTICE", message: "done".into(), detail: None, hint: None }];
        let noted = |note: (NoteTone, String)| Said { note: Some(note), ..Said::default() };
        tracer.record_noted(Origin::User, "set autocommit = 1", None, Duration::ZERO, Ok("0 affected".into()), said.clone(), noted(drift.clone()));
        tracer.record_noted(
            Origin::User,
            "update t set v = 2",
            None,
            Duration::ZERO,
            Err("Outcome unknown: connection reset".into()),
            Vec::new(),
            noted(rolled_back.clone()),
        );
        tracer.record_noted(Origin::User, "commit", None, Duration::ZERO, Err("Outcome unknown: eof".into()), Vec::new(), noted(unknown));
        tracer.record_with_notices(Origin::User, "select 1", None, Duration::ZERO, Ok("1 row".into()), Vec::new());
        let rows = log.since(0);
        assert_eq!(rows[0].note.as_ref(), Some(&drift));
        assert_eq!(rows[0].notices, said, "the server's words stay the server's");
        assert_eq!(rows[1].note.as_ref(), Some(&rolled_back));
        assert!(rows[1].notices.is_empty(), "Jnana's note is never a notice");
        assert_eq!(rows[2].note.as_ref().map(|n| n.0), Some(NoteTone::Unknown));
        assert!(rows[3].note.is_none());
        assert!(ActivityEntry::default().note.is_none());
        // The export writes it apart from the notices; a row without one has no key.
        let j = rows[1].export_json();
        assert_eq!(j["note"]["tone"], "muted");
        assert_eq!(j["note"]["text"], format!("Rolled back with transaction {txn}"));
        assert!(j.get("notices").is_none());
        assert_eq!(rows[0].export_json()["note"]["tone"], "warning");
        assert_eq!(rows[2].export_json()["note"]["text"], "Outcome unknown");
        assert!(rows[3].export_json().get("note").is_none());
    }

    #[test]
    fn a_statements_row_carries_the_transaction_it_ran_in() {
        let ids = session::IdSource::default();
        let (t1, t2) = (ids.next_txn(), ids.next_txn());
        // Autocommit, no transaction before or after.
        assert_eq!(statement_txn(None, None), None);
        // A write inside an open transaction, which stays open.
        assert_eq!(statement_txn(Some(t1), Some(t1)), Some(t1));
        // The first write with autocommit off (or BEGIN) opens one.
        assert_eq!(statement_txn(None, Some(t1)), Some(t1));
        // COMMIT, ROLLBACK, a server rollback: the one it ended.
        assert_eq!(statement_txn(Some(t1), None), Some(t1));
        // MySQL's BEGIN with one open commits it and opens the next: it ran in the first.
        assert_eq!(statement_txn(Some(t1), Some(t2)), Some(t1));

        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let in_txn = |txn| Said { txn, ..Said::default() };
        tracer.record_noted(Origin::User, "update t set v = 2", None, Duration::ZERO, Ok("41 affected".into()), Vec::new(), in_txn(Some(t1)));
        tracer.record_noted(Origin::Internal, "ROLLBACK", None, Duration::ZERO, Ok(String::new()), Vec::new(), in_txn(Some(t1)));
        tracer.record_noted(Origin::User, "update t set v = 3", None, Duration::ZERO, Ok("1 affected".into()), Vec::new(), in_txn(None));
        let rows = log.since(0);
        assert_eq!(rows[0].txn, Some(t1), "the write is marked with its transaction");
        assert_eq!(rows[1].txn, Some(t1), "so is the statement that ended it");
        assert_eq!(rows[2].txn, None, "a statement outside any transaction carries none");
        assert!(ActivityEntry::default().txn.is_none());
        assert_eq!(rows[0].export_json()["txn"], t1.get());
        assert!(rows[2].export_json().get("txn").is_none());
    }

    #[test]
    fn a_stopped_statements_row_says_who_stopped_it_by_registered_name() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let stopped = Err("ERROR: canceling statement due to user request".to_string());
        let by = |b: CancelledBy| Said { cancelled_by: Some(b), ..Said::default() };
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), by(CancelledBy::User));
        // The agent by the name its session registered, not the client's.
        let tag = AgentTag::named("Claude Code".into(), Some("LedgerBot"));
        let agent = CancelledBy::agent(&tag).expect("registered");
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), by(agent));
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), Said::default());
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped, Vec::new(), by(CancelledBy::Jnana));
        let rows = log.since(0);
        assert_eq!(rows[0].cancelled_by, Some(CancelledBy::User));
        assert_eq!(rows[1].cancelled_by, Some(CancelledBy::Agent("LedgerBot".into())));
        assert_eq!(rows[2].cancelled_by, None, "stopped without a name: no one is named");
        assert!(ActivityEntry::default().cancelled_by.is_none());
        // An agent that registered no name is never named by its client name.
        assert_eq!(CancelledBy::agent(&AgentTag::new("Claude Code".into())), None);
        // The export.
        assert_eq!(rows[0].export_json()["cancelled_by"]["by"], "user");
        let j = rows[1].export_json();
        assert_eq!(j["cancelled_by"]["by"], "agent");
        assert_eq!(j["cancelled_by"]["agent_name"], "LedgerBot");
        assert!(!j.to_string().contains("Claude Code"), "the client name never appears");
        assert!(rows[2].export_json().get("cancelled_by").is_none());
        assert_eq!(rows[3].cancelled_by, Some(CancelledBy::Jnana), "quitting is Jnana's stop, not the user's");
        assert_eq!(rows[3].export_json()["cancelled_by"]["by"], "jnana");
    }

    #[test]
    fn a_runs_own_agent_stamps_its_rows_in_place_of_the_sessions_tag() {
        let log = ActivityLog::default();
        let mut tracer = Tracer::new(log.clone(), "shop".into(), None);
        let own = AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
        // A tab's session: no tag. Its run for an agent carries the agent.
        futures::executor::block_on(as_run_of(Some(own.clone()), None, async {
            tracer.record(Origin::User, "select 1", Instant::now(), Ok("1 row".into()));
        }));
        tracer.record(Origin::User, "select 2", Instant::now(), Ok("1 row".into()));
        // A session with its own tag: the run's agent wins inside the run.
        tracer.agent = Some(Arc::new(AgentTag::new("Cursor".into())));
        futures::executor::block_on(as_run_of(Some(own.clone()), None, async {
            tracer.record(Origin::User, "select 3", Instant::now(), Ok("1 row".into()));
        }));
        futures::executor::block_on(as_run_of(None, None, async {
            tracer.record(Origin::User, "select 4", Instant::now(), Ok("1 row".into()));
        }));
        let rows = log.since(0);
        assert_eq!(rows[0].agent.as_ref(), Some(&own));
        assert_eq!(rows[1].agent, None);
        assert_eq!(rows[2].agent.as_ref(), Some(&own));
        assert_eq!(rows[3].agent.as_ref().map(|a| &*a.name), Some("Cursor"));
    }

    #[test]
    fn a_reconnects_own_rows_say_what_they_were_for() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let steps = |tracer: &Tracer| {
            let tracer = tracer.clone();
            async move {
                as_own(OwnKind::ServerCheck, async {
                    tracer.record(Origin::Internal, "SELECT VERSION(), CONNECTION_ID()", Instant::now(), Ok("1 row".into()));
                })
                .await;
                as_own_now(OwnKind::Reconnect, || {
                    tracer.record(Origin::Internal, "-- reconnect MariaDB shop s1", Instant::now(), Ok("connected".into()))
                });
                as_own(OwnKind::RestoreSettings, async {
                    tracer.record(Origin::Internal, "SELECT @@session.sql_mode", Instant::now(), Ok("1 row".into()));
                })
                .await;
                as_own(OwnKind::ServerCheck, async {
                    tracer.record(Origin::Internal, "SELECT DATABASE()", Instant::now(), Ok("1 row".into()));
                })
                .await;
                // Not one of the reconnect's steps: unmarked.
                tracer.record(Origin::Internal, "SELECT table_name FROM information_schema.tables", Instant::now(), Ok("3 rows".into()));
            }
        };
        futures::executor::block_on(opening(Opening::Again, steps(&tracer)));
        // The same steps of a first connect say so.
        futures::executor::block_on(opening(Opening::First, steps(&tracer)));
        // Outside an open nothing is marked.
        futures::executor::block_on(steps(&tracer));
        let own: Vec<Option<OwnKind>> = log.since(0).iter().map(|e| e.own).collect();
        use OwnKind::*;
        assert_eq!(
            own,
            [
                Some(ServerCheck),
                Some(Reconnect),
                Some(RestoreSettings),
                Some(ServerCheck),
                None,
                Some(ConnectCheck),
                Some(Connect),
                Some(SetUp),
                Some(ConnectCheck),
                None,
                None,
                None,
                None,
                None,
                None,
            ]
        );
        assert_eq!(log.since(0)[1].export_json()["purpose"], "reconnect");
        assert_eq!(log.since(0)[6].export_json()["purpose"], "connect");
        assert!(log.since(0)[4].export_json().get("purpose").is_none());
    }

    #[test]
    fn every_row_of_a_tabs_run_carries_the_tab() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        futures::executor::block_on(as_run_of(None, Some(42), async {
            tracer.record(Origin::User, "update t set a = 1", Instant::now(), Ok("1 affected".into()));
            // Jnana's own statements of the run (a guard, a COMMIT) too.
            tracer.record(Origin::Internal, "COMMIT", Instant::now(), Ok("committed".into()));
        }));
        tracer.record(Origin::User, "select 1", Instant::now(), Ok("1 row".into()));
        futures::executor::block_on(as_run_of(None, Some(7), async {
            tracer.record(Origin::User, "select 2", Instant::now(), Ok("1 row".into()));
        }));
        let rows = log.since(0);
        let tabs: Vec<Option<u64>> = rows.iter().map(|e| e.tab).collect();
        assert_eq!(tabs, [Some(42), Some(42), None, Some(7)]);
        assert_eq!(rows[0].export_json()["tab"], 42);
        assert!(rows[2].export_json().get("tab").is_none());
    }

    #[test]
    fn session_ids_reuse_the_lowest_free_number_within_the_limit() {
        let s = SessionId::new;
        assert_eq!(next_session_id(&[s(1)], 4), Ok(s(2)));
        assert_eq!(next_session_id(&[s(1), s(3)], 4), Ok(s(2)));
        assert_eq!(next_session_id(&[s(1), s(2), s(4)], 4), Ok(s(3)));
        assert_eq!(next_session_id(&[s(1), s(2), s(3)], 3), Err(OpenSessionError::Limit { limit: 3 }));
        assert_eq!(next_session_id(&[s(1)], 1), Err(OpenSessionError::Limit { limit: 1 }));
        assert_eq!(SessionId::FIRST.to_string(), "S1");
    }

    #[test]
    fn connection_events_keep_each_sessions_order() {
        let fanout = Fanout::default();
        let caps = Capabilities { engine: Engine::Postgres.capabilities(), cancel: control::CancelPath::ControlSession, session_limit: 3 };
        let snap = session::SessionCore::new(Instant::now(), None).snapshot();
        let first = vec![
            ConnectionEvent::Capabilities(caps.clone()),
            ConnectionEvent::SessionOpened { session: SessionId::FIRST, info: ServerInfo::default() },
            ConnectionEvent::Session { session: SessionId::FIRST, event: SessionEvent::State(snap.clone()) },
        ];
        let mut events = fanout.subscribe(first.clone());
        let s2 = SessionId::new(2);
        fanout.publish(ConnectionEvent::SessionOpened { session: s2, info: ServerInfo::default() });
        fanout.session(s2, &SessionEvent::State(snap.clone()));
        fanout.session(s2, &SessionEvent::LogAppended { seq: 1 });
        fanout.publish(ConnectionEvent::SessionClosed { session: s2 });
        let got: Vec<ConnectionEvent> = std::iter::from_fn(|| events.try_recv()).collect();
        assert_eq!(&got[..3], &first[..], "Capabilities, then Opened + State per open session");
        let of_s2: Vec<&ConnectionEvent> = got[3..].iter().collect();
        assert!(matches!(of_s2[0], ConnectionEvent::SessionOpened { session, .. } if *session == s2));
        assert!(matches!(of_s2[1], ConnectionEvent::Session { event: SessionEvent::State(_), .. }));
        assert!(matches!(of_s2.last(), Some(ConnectionEvent::SessionClosed { session }) if *session == s2));
        fanout.close();
        assert!(events.try_recv().is_none());
    }

    #[test]
    fn activity_log_sequence() {
        let log = ActivityLog::default();
        assert_eq!(log.last_seq(), 0);
        log.push(entry("a"));
        log.push(entry("b"));
        let seen = log.last_seq();
        assert_eq!(seen, 2);
        log.push(entry("c"));
        let new = log.since(seen);
        assert_eq!(new.len(), 1);
        assert_eq!((new[0].sql.as_str(), new[0].seq), ("c", 3));
        assert_eq!(log.since(0).len(), 3);
        log.clear();
        log.push(entry("d"));
        assert_eq!(log.since(seen).iter().map(|e| e.seq).collect::<Vec<_>>(), [4]);
        // Trimming keeps sequence numbers monotonic.
        for i in 0..ActivityLog::CAP + 10 {
            log.push(entry(&i.to_string()));
        }
        assert!(log.len() <= ActivityLog::CAP);
        let all = log.read(0, usize::MAX).entries;
        assert!(all.windows(2).all(|w| w[0].seq < w[1].seq));
        assert_eq!(all.last().unwrap().seq, log.last_seq());
    }

    #[test]
    fn the_log_is_read_by_cursor() {
        let log = ActivityLog::default();
        let mut watch = log.watch();
        for s in ["a", "b", "c", "d"] {
            log.push(entry(s));
        }
        assert!(watch.has_changed().unwrap());
        assert_eq!(*watch.borrow_and_update(), 4);
        let page = log.read(1, 2);
        assert_eq!(page.entries.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!((page.last_seq, page.missed), (4, 0));
        assert!(log.read(4, 10).entries.is_empty());
        // Clear moves the watch although the sequence stays.
        log.clear();
        assert!(watch.has_changed().unwrap());
        assert_eq!(log.counts(), (0, 0));
        // After a trim, a reader behind it is told how many it missed.
        let mut internal = entry("i");
        internal.origin = Origin::Internal;
        log.push(internal);
        for i in 0..ActivityLog::CAP {
            log.push(entry(&i.to_string()));
        }
        let page = log.read(4, 10);
        assert_eq!(page.missed, (ActivityLog::CAP / 10) as u64);
        assert_eq!(page.entries.len(), 10);
        assert_eq!(page.entries[0].seq, 5 + (ActivityLog::CAP / 10) as u64);
        let (user, all) = log.counts();
        assert_eq!(all, log.len());
        assert_eq!(user, all, "the internal entry was trimmed");
    }

    #[test]
    fn a_bound_entry_shows_its_values() {
        let stmt = bind::BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![
                bind::Bind::new("status", "text", Some("cancelled".into())),
                bind::Bind::new("id", "int8", Some("10".into())),
            ],
        };
        let mut e = entry(&stmt.sql);
        e.binds = Some(Arc::new(stmt));
        e.engine = Some(Engine::Postgres);
        assert_eq!(e.statement_line(), "UPDATE public.orders SET status = $1 WHERE id = $2  -- $1 = 'cancelled', $2 = 10");
        assert_eq!(e.copied_sql(), "UPDATE public.orders SET status = $1 WHERE id = $2\n-- $1 = 'cancelled', $2 = 10");
        assert_eq!(e.literal_sql().as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
        assert_eq!(entry("SELECT 1").literal_sql(), None);
    }
}
