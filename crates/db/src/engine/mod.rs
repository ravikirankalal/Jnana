//! The engine boundary: everything Jnana knows about one database engine
//! lives under `engine/<name>/`, in four parts.
//!
//! - A [`Dialect`]: lexing and splitting, classification, transaction
//!   effects, implicit commits, quoting, literal rendering for display,
//!   placeholders, and the SQL Jnana writes (table queries, previews,
//!   session setup, schema switches, EXPLAIN).
//! - A [`Catalog`]: the dictionary readers (`engine/<name>/catalog.rs`,
//!   behind [`crate::meta`]'s scheduler) and the tree shape it declares.
//! - A [`SessionDriver`]: execute with or without binds, streaming, ping,
//!   close and the cancel target (`engine/<name>/driver.rs`).
//! - A static [`EngineCapabilities`] descriptor the gate and the UI read.
//!
//! Dispatch: the dialect, catalog and capabilities are `'static` trait
//! objects or values per engine ([`Engine::dialect`], [`Engine::catalog`],
//! [`Engine::capabilities`]); sessions and metadata sessions are enums over
//! the engines' concrete drivers ([`crate::SessionBackend`],
//! [`crate::meta::MetaBackend`]), each implementing [`SessionDriver`].
//!
//! Adding an engine means a new module here, the [`Engine`] variant, and its
//! profile and transport fields; nothing above `jnana-db` changes.

mod kind;
pub mod mysql;
pub mod oracle;
pub mod postgres;

use std::ops::Range;

use futures::future::BoxFuture;

use crate::bind::Bind;
use crate::gate::Guard;
use crate::safety::{SafetyCheck, StatementClass};
use crate::session::TxnStep;
use crate::sql::{self, LexRules, TableQuery, TableRef, Token, TxnEffect};
use crate::{ConnectionProfile, Engine, ObjectKind, Plan, ServerInfo};

/// How literals are written for display (previews, exports, the literal
/// form of a bound edit). The default is today's rules (backslashes doubled
/// on MySQL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiteralStyle {
    /// MySQL treats a backslash in a string as an escape (false under the
    /// `NO_BACKSLASH_ESCAPES` SQL mode). Ignored by the other engines.
    pub mysql_backslash_escapes: bool,
}

impl Default for LiteralStyle {
    fn default() -> Self {
        Self { mysql_backslash_escapes: true }
    }
}

impl LiteralStyle {
    /// The style of a MySQL session whose `@@session.sql_mode` is `sql_mode`.
    pub fn from_sql_mode(sql_mode: &str) -> Self {
        Self { mysql_backslash_escapes: !sql_mode.to_ascii_uppercase().contains("NO_BACKSLASH_ESCAPES") }
    }
}

pub use kind::StatementKind;

/// An engine's SQL dialect. Pure: no I/O, no session state.
pub trait Dialect: Send + Sync + 'static {
    fn engine(&self) -> Engine;

    // --- lexing and splitting -------------------------------------------------

    /// The lexical rules: comments, quotes, parameters, terminators.
    fn lex_rules(&self) -> &'static LexRules;

    fn tokenize(&self, src: &str) -> Vec<Token> {
        sql::lex(src, self.lex_rules())
    }

    /// The byte ranges of the statements of `src`, without terminators.
    fn split(&self, src: &str) -> Vec<Range<usize>> {
        sql::split_ranges(src, self.lex_rules())
    }

    // --- classification -------------------------------------------------------

    fn classify(&self, stmt: &str) -> StatementClass;

    /// Read, write or DDL, for presentation (the gutter, the Statements
    /// dialog, a tab's result note), by the statement's leading words.
    fn statement_kind(&self, stmt: &str) -> StatementKind {
        let kind = kind::classify(stmt);
        // Where the leading word reads as harmless and the gate judges a
        // write (`SET STATEMENT … FOR DELETE`, `SELECT` or `WITH … INTO`,
        // `TABLE … INTO OUTFILE`, `EXPLAIN ANALYZE EXECUTE`), the label says
        // what the gate says.
        // The word as written: `first_keyword` answers a CTE with its main
        // verb, which hid `WITH … SELECT … INTO` behind `SELECT`.
        let words = crate::safety::words_by(stmt, self.lex_rules());
        let leading = words.first().map(String::as_str);
        // MariaDB's `ANALYZE UPDATE`, `ANALYZE FORMAT=JSON DELETE` run it.
        let analyzes_a_write =
            leading == Some("ANALYZE") && words.iter().any(|w| matches!(w.as_str(), "UPDATE" | "DELETE" | "INSERT" | "REPLACE"));
        let may_hide = analyzes_a_write
            || matches!(leading, Some("SET" | "WITH" | "SELECT" | "TABLE" | "VALUES" | "EXPLAIN" | "DESCRIBE" | "DESC"));
        match (kind, may_hide.then(|| self.classify(stmt))) {
            (StatementKind::Read, Some(crate::StatementClass::Write)) => StatementKind::Write,
            (StatementKind::Read, Some(crate::StatementClass::Ddl)) => StatementKind::Ddl,
            _ => kind,
        }
    }

    fn txn_effect(&self, stmt: &str) -> TxnEffect;
    fn txn_step(&self, stmt: &str, autocommit_off: bool) -> TxnStep;
    fn implicit_commit(&self, stmt: &str) -> bool;
    /// The verb of a statement that changes the server at once and is no
    /// part of a transaction, without committing the open one (MySQL's `SET
    /// GLOBAL`, `KILL`).
    fn at_once_verb(&self, _stmt: &str) -> Option<String> {
        None
    }
    fn outside_transaction_verb(&self, _stmt: &str) -> Option<String> {
        None
    }
    fn switches_read_only_off(&self, _stmt: &str) -> bool {
        false
    }
    fn switches_autocommit_on(&self, _stmt: &str) -> bool {
        false
    }
    fn server_rolled_back(&self, _message: &str) -> bool {
        false
    }
    fn failed_commit_rolled_back(&self, message: &str) -> bool;
    /// Whether the error of a statement that commits by itself leaves it
    /// open whether what was open before it got committed.
    fn commit_unproven(&self, _message: &str) -> bool {
        false
    }
    fn may_change_session_schema(&self, stmt: &str) -> bool;

    /// The statements `exec` sends before and after a statement for `guard`.
    fn guard_statements(&self, guard: Guard) -> (Option<&'static str>, Option<&'static str>);

    // --- writing SQL ----------------------------------------------------------

    fn quote_ident(&self, ident: &str) -> String;
    fn quote_literal(&self, s: &str, style: LiteralStyle) -> String;
    /// A value of a column of type `type_name` as a literal (display and reads only).
    fn literal(&self, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String;
    /// The placeholder of the `n`th bound value (from 1).
    fn placeholder(&self, n: usize, bind: &Bind) -> String;
    /// Whether `bind` can be sent (checked before anything is sent).
    fn check_bind(&self, _bind: &Bind) -> Result<(), crate::bind::BindError> {
        Ok(())
    }
    /// An INSERT of a row of defaults only.
    fn insert_defaults(&self, table: &str, first_column: &str) -> String;
    /// ` LIMIT 100` / ` FETCH FIRST 100 ROWS ONLY`.
    fn limit_clause(&self, limit: usize) -> String;
    /// ` LIMIT 100 OFFSET 200` / ` OFFSET 200 ROWS FETCH NEXT 100 ROWS ONLY`.
    fn page_clause(&self, offset: usize, count: usize) -> String;
    /// A case-insensitive LIKE of `col` against the quoted `pattern` (`!` escapes).
    fn like_condition(&self, col: &str, pattern: &str, negate: bool, text_column: bool) -> String;
    /// `col IS TRUE` / `col = TRUE`.
    fn bool_condition(&self, col: &str, value: bool) -> String;

    /// A table query, ending in `;`; `page` is `(offset, count)` for "Load more".
    fn table_query(&self, target: &TableRef, q: &TableQuery, page: Option<(usize, usize)>) -> String {
        let mut out = sql::select_part(self, target, q);
        match page {
            Some((offset, count)) => out.push_str(&self.page_clause(offset, count)),
            None => {
                if let Some(limit) = q.limit {
                    out.push_str(&self.limit_clause(limit));
                }
            }
        }
        out.push(';');
        out
    }

    /// A ready-to-run preview of a table: on one line ending in `;` (a table
    /// tab's query), or on three lines (the inspector's preview).
    fn preview(&self, schema: &str, name: &str, limit: usize, one_line: bool) -> String {
        let table = format!("{}.{}", self.quote_ident(schema), self.quote_ident(name));
        let limit = self.limit_clause(limit);
        if one_line { format!("SELECT * FROM {table}{limit};") } else { format!("SELECT *\nFROM {table}\n{}", limit.trim_start()) }
    }

    fn schema_switch_sql(&self, schema: &str, search_path: Option<&str>) -> String;
    /// The query that reads the session's current schema (one row).
    fn current_schema_sql(&self) -> &'static str;
    /// Whether [`Dialect::current_schema_sql`] reads a search path second.
    fn current_schema_reads_path(&self) -> bool {
        false
    }

    /// A name as completion inserts it.
    fn completion_ident(&self, name: &str) -> String {
        self.quote_ident(name)
    }

    /// Multi-word clauses the editor's grammar does not highlight.
    fn extra_keyword_ranges(&self, _sql: &str) -> Vec<Range<usize>> {
        Vec::new()
    }

    // --- session setup and safety ---------------------------------------------

    /// The setup run after every connect and reconnect (see [`crate::safety::setup_statements`]),
    /// without the profile's session SQL and the safety statements.
    fn setup_statements(&self, p: &ConnectionProfile, mariadb: bool) -> Vec<String>;
    fn safety_statements(&self, _p: &ConnectionProfile) -> Vec<String> {
        Vec::new()
    }
    fn safety_checks(&self, _p: &ConnectionProfile, _version: &str) -> Vec<SafetyCheck> {
        Vec::new()
    }

    // --- plans ------------------------------------------------------------------

    /// The EXPLAIN statement for `stmt`; `None` when the engine plans through
    /// its catalog (Oracle).
    fn explain_sql(&self, stmt: &str, analyze: bool, mariadb: bool) -> Option<String>;
    /// The plan from the text the EXPLAIN returned.
    fn parse_plan(&self, raw: &str, analyze: bool, mariadb: bool) -> anyhow::Result<Plan>;
}

/// The tree shape an engine's catalog declares.
#[derive(Debug, PartialEq, Eq)]
pub struct CatalogShape {
    /// Container levels above objects, outermost first. Every engine in this
    /// batch declares one.
    pub containers: &'static [ContainerLevel],
    /// Object kinds the engine lists, in tree order (Group by › Object type).
    pub kinds: &'static [ObjectKind],
    pub object_children: ObjectChildren,
}

impl CatalogShape {
    /// The one container level (a second level is out of scope for now).
    pub fn container(&self) -> &'static ContainerLevel {
        debug_assert_eq!(self.containers.len(), 1, "one container level");
        &self.containers[0]
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ContainerLevel {
    /// "schema": node-id prefix and the Group by preference.
    pub key: &'static str,
    /// "Schema": the Group by menu item.
    pub title: &'static str,
    /// "schema": "Refresh schema", "Reloads {name} tables…".
    pub noun: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectChildren {
    Columns,
}

/// The schema level every engine of this batch declares.
pub const SCHEMA_LEVEL: ContainerLevel = ContainerLevel { key: "schema", title: "Schema", noun: "schema" };

/// An engine's catalog: the tree it declares and where a session lands. The
/// dictionary readers are the inherent methods of each engine's metadata
/// session (`engine/<name>/catalog.rs`), dispatched by [`crate::meta::MetaBackend`].
pub trait Catalog: Send + Sync + 'static {
    fn shape(&self) -> &'static CatalogShape;
    /// The containers a new session lands in, best first.
    fn default_containers(&self, info: &ServerInfo) -> Vec<String>;
}

/// Where an object's DDL comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdlSource {
    /// Jnana composes it from the catalog (PostgreSQL).
    Composed,
    /// The server writes it.
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindStyle {
    /// `$1`
    Dollar,
    /// `?`
    Question,
    /// `:1`
    Colon,
}

/// What an engine can do, read by the gate and the UI.
#[derive(Debug, PartialEq, Eq)]
pub struct EngineCapabilities {
    pub engine: Engine,
    /// A session-wide read-only mode the server enforces.
    pub server_read_only: bool,
    /// DDL runs inside a transaction (no implicit commit).
    pub transactional_ddl: bool,
    /// EXPLAIN ANALYZE is available.
    pub explain_analyze: bool,
    /// Transactions are opened with BEGIN (Oracle opens them implicitly).
    pub begins_explicitly: bool,
    /// "pid" | "thread" | "SID": the status bar and the session list.
    pub session_noun: &'static str,
    /// INSERT … VALUES (…), (…) (the SQL INSERT export).
    pub multi_row_insert: bool,
    pub ddl_source: DdlSource,
    pub bind_style: BindStyle,
    pub catalog: &'static CatalogShape,
    /// The server enforces a statement timeout on every statement (else
    /// Jnana cancels from a timer too).
    pub server_statement_timeout: bool,
    /// A fetch the sink stopped early is cancelled through the control lane.
    pub cancels_early_stop: bool,
    /// A cancel aborts the open transaction (so a stopped fetch is drained).
    pub cancel_aborts_txn: bool,
    /// Confirm-commits connections turn the server's autocommit off (D8).
    pub confirm_commits_turns_autocommit_off: bool,
    /// The SQL mode is read at setup, for the literal style (open item C9).
    pub reads_sql_mode: bool,
    /// An UPDATE reports rows changed, not rows matched (so a grid edit that
    /// sets a value it already had reports 0).
    pub counts_changed_rows: bool,
    /// Table details load part by part (each its own metadata job).
    pub details_by_part: bool,
}

/// A user or metadata session's driver.
pub(crate) trait SessionDriver: Send + Sync {
    /// Runs one statement; with `binds`, its placeholders take those values.
    fn execute<'a>(
        &'a self,
        stmt: &'a str,
        binds: &'a [Bind],
        sink: &'a mut crate::stream::Sink<'_>,
        early_stop: Option<&'a crate::control::Canceller>,
    ) -> BoxFuture<'a, anyhow::Result<crate::Exec>>;
    fn ping(&self) -> BoxFuture<'_, bool>;
    fn close(&self) -> BoxFuture<'_, ()>;
    fn target(&self) -> crate::control::Target;
    /// Whether the server closed the session's connection (FIN or RST),
    /// read from its TCP state without sending or reading anything
    /// (`link_probe`). `None` when it can't be told: the session is busy,
    /// closed, not on TCP, or the platform can't say. A connection the
    /// driver cut itself ([`SessionDriver::is_cut`]) answers `true`.
    fn peer_closed(&self) -> Option<bool> {
        None
    }
    /// Whether Jnana's own driver gave the connection up: an exchange was
    /// cut part-way, so its next answer could be an earlier statement's.
    /// Nothing is sent on it again. Oracle only: sqlx reads a cut exchange
    /// to its end before the next one.
    fn is_cut(&self) -> bool {
        false
    }

    /// Why the driver itself gave the connection up, when it did.
    fn cut_why(&self) -> Option<String> {
        None
    }
}

impl Engine {
    /// The engine's SQL dialect.
    pub fn dialect(self) -> &'static dyn Dialect {
        match self {
            Engine::Postgres => &postgres::DIALECT,
            Engine::MySql => &mysql::DIALECT,
            Engine::Oracle => &oracle::DIALECT,
        }
    }

    /// The engine's catalog (tree shape, default containers).
    pub fn catalog(self) -> &'static dyn Catalog {
        match self {
            Engine::Postgres => &postgres::CATALOG,
            Engine::MySql => &mysql::CATALOG,
            Engine::Oracle => &oracle::CATALOG,
        }
    }

    /// What the engine can do.
    pub fn capabilities(self) -> &'static EngineCapabilities {
        match self {
            Engine::Postgres => &postgres::CAPABILITIES,
            Engine::MySql => &mysql::CAPABILITIES,
            Engine::Oracle => &oracle::CAPABILITIES,
        }
    }
}

/// Why `engine`'s control lane can't cancel, before the lane is tried.
pub(crate) fn cancel_precheck(
    engine: Engine,
    version: &str,
    serial_known: bool,
    has_alter_system: Option<bool>,
    break_usable: bool,
    user: &str,
) -> Option<crate::control::CancelPath> {
    match engine {
        Engine::Postgres | Engine::MySql => None,
        Engine::Oracle => oracle::cancel_precheck(version, serial_known, has_alter_system, break_usable, user),
    }
}

/// Opens the control lane's own session.
pub(crate) async fn open_control(
    engine: Engine,
    p: &ConnectionProfile,
    ep: &crate::connect::Endpoint,
) -> anyhow::Result<crate::control::ControlConn> {
    use crate::control::ControlConn;
    let (p, ep) = (p.clone(), ep.clone());
    signed_in(&p.clone(), Box::pin(async move {
        let (p, ep) = (&p, &ep);
        Ok::<_, anyhow::Error>(match engine {
            Engine::Postgres => ControlConn::Postgres(postgres::driver::PgSession::connect_plain(p, ep).await?),
            Engine::MySql => ControlConn::MySql(mysql::driver::MySession::connect_plain(p, ep).await?),
            Engine::Oracle => ControlConn::Oracle(oracle::driver::OraSession::open(p, ep).await?),
        })
    }))
    .await
}

/// `open`, unless the server already refused this password: then its words
/// again, with nothing sent ([`crate::refused`]). `open` owns what it needs,
/// so that it can outlive its caller and still be heard.
async fn signed_in<T: Send + 'static>(p: &ConnectionProfile, open: BoxFuture<'static, anyhow::Result<T>>) -> anyhow::Result<T> {
    let sent = sign_in_of(p);
    let (engine, told) = (p.engine, sent.clone());
    let attempt = Box::pin(async move {
        let opened = open.await;
        match &opened {
            Ok(_) => told.accepted(),
            Err(e) => {
                let said = format!("{e:#}");
                if wrong_password(engine, &said) {
                    told.refused(&said);
                }
            }
        }
        opened
    });
    crate::refused::sign_in(&sent, attempt).await.unwrap_or_else(|held| Err(anyhow::anyhow!(held)))
}

/// When the server refused `p`'s password, while nothing has cleared it (the
/// user's own try, or another password): it isn't sent again by itself.
pub fn refused_at(p: &ConnectionProfile) -> Option<std::time::SystemTime> {
    sign_in_of(p).refused_when()
}

/// What a sign-in of `p` sends, and where.
fn sign_in_of(p: &ConnectionProfile) -> crate::refused::Sent {
    let ssh = p.ssh.as_ref().map(|s| s.host.as_str()).unwrap_or_default();
    // Where an account is one: an Oracle service has users of its own, the
    // other engines' accounts serve the whole server.
    let service = match p.engine {
        Engine::Oracle => p.database.as_str(),
        Engine::Postgres | Engine::MySql => "",
    };
    let to = format!("{:?} {}@{}:{}/{service} via {ssh}", p.engine, p.user, p.host, p.port);
    crate::refused::Sent::new(to, (), &p.password)
}

/// Whether the server said the password (or the user) is wrong. A failure
/// that says nothing about it (`pg_hba.conf`, a host that isn't allowed, a
/// locked or expired account, a sign-in cut off with no reason) is not.
fn wrong_password(engine: Engine, said: &str) -> bool {
    match engine {
        Engine::Postgres => said.contains("28P01"),
        Engine::MySql => said.contains("ERROR 1045"),
        // A refusal with no error behind it carries no code.
        Engine::Oracle => said.contains("ORA-01017"),
    }
}

/// Opens one user session (sign in and the server's info; no setup).
pub(crate) async fn open_session(
    profile: &ConnectionProfile,
    ep: &crate::connect::Endpoint,
    tracer: &crate::Tracer,
) -> anyhow::Result<(crate::SessionBackend, ServerInfo)> {
    use crate::SessionBackend;
    let (p, ep, tracer) = (profile.clone(), ep.clone(), tracer.clone());
    signed_in(profile, Box::pin(async move {
        let (p, ep, tracer) = (&p, &ep, &tracer);
        match p.engine {
            Engine::Postgres => postgres::driver::PgSession::connect(p, ep, tracer).await.map(|(b, i)| (SessionBackend::Postgres(b), i)),
            Engine::MySql => mysql::driver::MySession::connect(p, ep, tracer).await.map(|(b, i)| (SessionBackend::MySql(b), i)),
            Engine::Oracle => oracle::driver::OraSession::connect(p, ep, tracer).await.map(|(b, i)| (SessionBackend::Oracle(b), i)),
        }
    }))
    .await
}

/// Opens the metadata session (plain, no setup).
pub(crate) async fn open_meta(
    p: &ConnectionProfile,
    ep: &crate::connect::Endpoint,
    info: &ServerInfo,
) -> anyhow::Result<crate::meta::MetaBackend> {
    use crate::meta::MetaBackend;
    let (p, ep, info) = (p.clone(), ep.clone(), info.clone());
    signed_in(&p.clone(), Box::pin(async move {
        let (p, ep) = (&p, &ep);
        Ok::<_, anyhow::Error>(match p.engine {
            Engine::Postgres => MetaBackend::Postgres(postgres::catalog::PgMeta::new(postgres::driver::PgSession::connect_plain(p, ep).await?)),
            Engine::MySql => MetaBackend::MySql(mysql::catalog::MyMeta::new(mysql::driver::MySession::connect_plain(p, ep).await?)),
            Engine::Oracle => MetaBackend::Oracle(oracle::catalog::OraMeta::new(
                oracle::driver::OraSession::open(p, ep).await?,
                info.current_user.clone(),
                &info.version,
            )),
        })
    }))
    .await
}

/// A connect failure's driver message classified by the engine's own codes
/// (sign-in, unknown database, listener); `None` when it has none.
pub(crate) fn classify_connect_error(p: &ConnectionProfile, msg: &str) -> Option<crate::ConnectError> {
    match p.engine {
        Engine::Postgres => postgres::classify_connect_error(p, msg),
        Engine::MySql => mysql::classify_connect_error(p, msg),
        Engine::Oracle => oracle::classify_connect_error(p, msg),
    }
}

/// A literal by the rules every engine shares: `NULL`, numbers bare (when
/// they are numbers), booleans as `yes` / `no`, everything else quoted.
pub(crate) fn common_literal<D: Dialect + ?Sized>(
    d: &D,
    type_name: &str,
    value: Option<&str>,
    style: LiteralStyle,
    yes: &str,
    no: &str,
) -> String {
    use crate::ValueKind;
    use crate::sql::{is_negative_zero, is_number, parse_bool};
    let Some(v) = value else { return "NULL".into() };
    match ValueKind::from_type_name(type_name) {
        ValueKind::Number if is_number(v) && !is_negative_zero(v) => v.trim().to_string(),
        ValueKind::Bool => match parse_bool(v) {
            Some(b) => (if b { yes } else { no }).into(),
            None => d.quote_literal(v, style),
        },
        _ => d.quote_literal(v, style),
    }
}

/// `"x"` with inner quotes doubled.
pub(crate) fn double_quoted(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

/// `'x'` with inner quotes doubled (and backslashes when `backslashes`).
pub(crate) fn single_quoted(s: &str, backslashes: bool) -> String {
    let mut v = s.replace('\'', "''");
    if backslashes {
        v = v.replace('\\', "\\\\");
    }
    format!("'{v}'")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Completion inserts reserved-word names quoted on every engine, in
    /// any case (a bare `order` or `user` breaks or changes the statement).
    #[test]
    fn completion_quotes_reserved_words() {
        let c = |e: Engine, n: &str| e.dialect().completion_ident(n);
        for w in ["order", "key", "group", "select", "user"] {
            assert_eq!(c(Engine::MySql, w), format!("`{w}`"), "MySQL {w}");
            assert_eq!(c(Engine::Postgres, w), format!("\"{w}\""), "PostgreSQL {w}");
            let up = w.to_ascii_uppercase();
            assert_eq!(c(Engine::Oracle, &up), format!("\"{up}\""), "Oracle {up}");
        }
        for w in ["Order", "KEY", "gRoup"] {
            assert_eq!(c(Engine::MySql, w), format!("`{w}`"), "MySQL {w}");
            assert_eq!(c(Engine::Postgres, w), format!("\"{w}\""), "PostgreSQL {w}");
            assert_eq!(c(Engine::Oracle, w), format!("\"{w}\""), "Oracle {w}");
        }
        // Ordinary names stay bare.
        assert_eq!(c(Engine::MySql, "orders"), "orders");
        assert_eq!(c(Engine::MySql, "user_id"), "user_id");
        assert_eq!(c(Engine::Postgres, "orders"), "orders");
        assert_eq!(c(Engine::Oracle, "ORDERS"), "ORDERS");
        assert_eq!(c(Engine::MySql, "two words"), "`two words`");
    }

    #[test]
    fn capabilities_per_engine() {
        let pg = Engine::Postgres.capabilities();
        assert_eq!(
            (pg.server_read_only, pg.transactional_ddl, pg.explain_analyze, pg.begins_explicitly, pg.session_noun),
            (true, true, true, true, "pid")
        );
        assert_eq!((pg.multi_row_insert, pg.ddl_source, pg.bind_style), (true, DdlSource::Composed, BindStyle::Dollar));
        let my = Engine::MySql.capabilities();
        assert_eq!(
            (my.server_read_only, my.transactional_ddl, my.explain_analyze, my.begins_explicitly, my.session_noun),
            (true, false, true, true, "thread")
        );
        assert_eq!((my.multi_row_insert, my.ddl_source, my.bind_style), (true, DdlSource::Server, BindStyle::Question));
        let ora = Engine::Oracle.capabilities();
        assert_eq!(
            (ora.server_read_only, ora.transactional_ddl, ora.explain_analyze, ora.begins_explicitly, ora.session_noun),
            (false, false, false, false, "SID")
        );
        assert_eq!((ora.multi_row_insert, ora.ddl_source, ora.bind_style), (false, DdlSource::Server, BindStyle::Colon));
        for e in Engine::ALL {
            assert_eq!(e.capabilities().engine, e);
            assert_eq!(e.dialect().engine(), e);
        }
    }

    #[test]
    fn catalog_shapes() {
        for e in Engine::ALL {
            let shape = e.capabilities().catalog;
            assert_eq!(shape.containers.len(), 1);
            assert_eq!(shape.container(), &SCHEMA_LEVEL);
            assert_eq!(shape.object_children, ObjectChildren::Columns);
            assert!(std::ptr::eq(shape, e.catalog().shape()));
        }
        use ObjectKind::*;
        assert_eq!(Engine::Postgres.capabilities().catalog.kinds, &[Table, View, MaterializedView]);
        assert_eq!(Engine::MySql.capabilities().catalog.kinds, &[Table, View]);
        assert_eq!(Engine::Oracle.capabilities().catalog.kinds, &[Table, View, MaterializedView]);
    }

    #[test]
    fn default_containers_per_engine() {
        let info = ServerInfo { current_user: "jnana".into(), current_database: "shop".into(), ..Default::default() };
        assert_eq!(Engine::Postgres.catalog().default_containers(&info), ["jnana", "public"]);
        assert_eq!(Engine::MySql.catalog().default_containers(&info), ["shop"]);
        assert_eq!(Engine::Oracle.catalog().default_containers(&info), ["JNANA", "jnana"]);
    }

    #[test]
    fn previews() {
        assert_eq!(Engine::Postgres.dialect().preview("public", "orders", 100, true), "SELECT * FROM public.orders LIMIT 100;");
        assert_eq!(
            Engine::Postgres.dialect().preview("public", "Order Items", 100, true),
            r#"SELECT * FROM public."Order Items" LIMIT 100;"#
        );
        assert_eq!(Engine::MySql.dialect().preview("shop", "orders", 100, true), "SELECT * FROM `shop`.`orders` LIMIT 100;");
        assert_eq!(
            Engine::Oracle.dialect().preview("JNANA", "ORDERS", 100, true),
            "SELECT * FROM JNANA.ORDERS FETCH FIRST 100 ROWS ONLY;"
        );
        assert_eq!(Engine::Oracle.dialect().preview("JNANA", "ORDERS", 5, false), "SELECT *\nFROM JNANA.ORDERS\nFETCH FIRST 5 ROWS ONLY");
        assert_eq!(Engine::MySql.dialect().preview("shop", "orders", 5, false), "SELECT *\nFROM `shop`.`orders`\nLIMIT 5");
    }
}
