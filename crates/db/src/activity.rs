//! The activity log: every statement Jnana sends to a server, as an
//! [`ActivityEntry`] (who ran it, why, what came back), the ring that keeps
//! them ([`ActivityLog`]), the [`Tracer`] backends log through, the agent
//! tags that name who sent a row, and the task-local run context a row is
//! written under.
//!
//! Not here: the statements' results ([`crate::results`]), the sessions that
//! run them ([`crate::sessions`], `session.rs`), the safety gate (`gate.rs`).

use super::*;

tokio::task_local! {
    /// Set while running statements Jnana generated for the user (the table
    /// query bar, paging, grid edits): they reach Activity but not History.
    pub(crate) static UNRECORDED: ();
    /// Set while running a savepoint statement of the grid's edits: it is
    /// not listed in Activity unless it fails.
    pub(crate) static UNLISTED: ();
    /// The session epoch the gate approved the current run for: a statement
    /// of it is never sent on a later session.
    pub(crate) static APPROVED: Epoch;
    /// Where the current run comes from ([`RunRequest::run_source`]),
    /// written with each statement it records in History.
    pub(crate) static RUN_SOURCE: history::RunSource;
    /// The current run's statement names ([`gate::RunRequest::names`]).
    pub(crate) static RUN_NAMES: Arc<Vec<gate::RunName>>;
    /// The place in the run's script (split order) of the statement now
    /// running, for [`RUN_NAMES`].
    pub(crate) static RUN_STATEMENT: usize;
    /// Who the current run is for ([`gate::RunRequest::who`]).
    pub(crate) static RUN_WHO: gate::Who;
    /// The agent note the current run's rows carry ([`gate::Who::note`]).
    pub(crate) static RUN_AGENT: Option<AgentNote>;
    /// The tab the current run was started from ([`gate::RunRequest::tab`]).
    pub(crate) static RUN_TAB: Option<u64>;
    /// Set while a server session of a connection opens: its first open, or
    /// a reopen of a lost one (a user session, the UI or cancel connection).
    pub(crate) static OPENING: Opening;
    /// What Jnana's own statements logged now are for ([`ActivityEntry::own`]).
    pub(crate) static OWN_KIND: OwnKind;
}

/// Which open of a server session is under way ([`OPENING`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    First,
    Again,
}

/// Runs `work` as the `opening` of a server session: the steps inside it
/// marked with [`as_own`] say what they were for.
pub(crate) async fn opening<T>(opening: Opening, work: impl std::future::Future<Output = T>) -> T {
    OPENING.scope(opening, work).await
}

/// The kind a step of the open under way is logged as: `kind` names the
/// reconnect's step; a first open's is its connect counterpart. `None`
/// outside an open.
fn own_kind_now(kind: OwnKind) -> Option<OwnKind> {
    match OPENING.try_with(|o| *o).ok()? {
        Opening::Again => Some(kind),
        Opening::First => Some(match kind {
            OwnKind::Reconnect | OwnKind::Connect => OwnKind::Connect,
            OwnKind::RestoreSettings | OwnKind::SetUp => OwnKind::SetUp,
            OwnKind::ServerCheck | OwnKind::ConnectCheck => OwnKind::ConnectCheck,
        }),
    }
}

/// Runs `work` with Jnana's own rows it logs marked as the open's step
/// `kind` (see [`own_kind_now`]); unmarked outside an open.
pub(crate) async fn as_own<T>(kind: OwnKind, work: impl std::future::Future<Output = T>) -> T {
    match own_kind_now(kind) {
        Some(k) => OWN_KIND.scope(k, work).await,
        None => work.await,
    }
}

/// [`as_own`] for a synchronous step (logging one row).
pub(crate) fn as_own_now<T>(kind: OwnKind, f: impl FnOnce() -> T) -> T {
    match own_kind_now(kind) {
        Some(k) => OWN_KIND.sync_scope(k, f),
        None => f(),
    }
}

/// The agent the current run was started for ([`gate::RunRequest::agent`]),
/// which overrides the session's own agent tag on its rows.
pub(crate) fn current_run_agent() -> Option<AgentNote> {
    RUN_AGENT.try_with(Clone::clone).ok().flatten()
}

/// The tab the current run was started from ([`gate::RunRequest::tab`]):
/// every row the run logs carries it.
pub(crate) fn current_run_tab() -> Option<u64> {
    RUN_TAB.try_with(|t| *t).ok().flatten()
}

/// Runs `work` as the run of `agent` started from `tab` (see
/// [`current_run_agent`], [`current_run_tab`]).
pub(crate) async fn as_run_of<T>(agent: Option<AgentNote>, tab: Option<u64>, work: impl std::future::Future<Output = T>) -> T {
    RUN_AGENT.scope(agent, RUN_TAB.scope(tab, work)).await
}

/// Runs `work` as the run of `who` started from `tab`: [`as_run_of`] its
/// note, and whose its statements are.
pub(crate) async fn as_run_for<T>(who: gate::Who, tab: Option<u64>, work: impl std::future::Future<Output = T>) -> T {
    let note = who.note();
    RUN_WHO.scope(who, as_run_of(note, tab, work)).await
}

/// Who the current run is for. Outside one said for, the person's.
pub(crate) fn current_run_who() -> gate::Who {
    RUN_WHO.try_with(Clone::clone).unwrap_or(gate::Who::You)
}

/// The name the current run gave the statement now running, if any.
pub(crate) fn current_run_name() -> Option<gate::RunName> {
    let ix = RUN_STATEMENT.try_with(|i| *i).unwrap_or(0);
    RUN_NAMES.try_with(|names| names.iter().find(|n| n.statement == ix).cloned()).ok().flatten()
}

// ---------------------------------------------------------------------------
// Activity log — every statement sent to a server, by the user or by Jnana.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Typed and run by the user.
    User,
    /// Issued by Jnana itself (schema browsing, session setup, cancel...).
    Internal,
}

#[derive(Debug, Clone)]
pub struct ActivityEntry {
    pub at: chrono::DateTime<chrono::Local>,
    /// Display name of the connection.
    pub connection: String,
    /// `ConnectionProfile::id` of the connection, when known.
    pub connection_id: Option<uuid::Uuid>,
    /// Position in the log, assigned by [`ActivityLog::push`]: starts at 1 and
    /// only grows, also across `clear` and trimming.
    pub seq: u64,
    pub origin: Origin,
    pub sql: String,
    pub elapsed: Duration,
    pub status: Result<String, String>,
    /// The query connection that ran it; `None` for the UI and cancel
    /// connections and the connection's own lines.
    pub session: Option<SessionId>,
    /// Which of the connection's server sessions ran it (Activity's tag);
    /// `None` for the connection's own lines (connect, disconnect).
    pub lane: Option<Lane>,
    /// That server session's id (pid / thread / SID), once known.
    pub pid: Option<String>,
    /// A bound statement's SQL and values (generated edits): `sql` then has
    /// the engine's placeholders (decision D5, step 6.2).
    pub binds: Option<Arc<bind::BoundStatement>>,
    /// The engine of the connection (to render `binds`); `None` when unknown.
    pub engine: Option<Engine>,
    /// The AI agent that sent it, and the reason it gave (an agent's
    /// terminal, docs/AGENTS.md); `None` for the user's own and Jnana's
    /// statements.
    pub agent: Option<AgentNote>,
    /// The query's name (phase 12), from the run's [`gate::RunRequest::names`];
    /// `None` for Jnana's own statements and unnamed ones.
    pub name: Option<String>,
    /// What the server said about this statement, in order, exactly as it
    /// said it (each [`Notice`]'s severity, message, detail and hint as the
    /// driver read them): PostgreSQL's notices, MariaDB/MySQL's SHOW
    /// WARNINGS rows, and for a query tab's run Oracle's DBMS_OUTPUT lines
    /// (severity `OUTPUT`). Filled for the user's statements, also when one
    /// failed; empty for Jnana's own and when the server said nothing.
    pub notices: Vec<Notice>,
    /// The tab whose run logged it ([`gate::RunRequest::tab`], an opaque
    /// tag the UI chooses): every row of that run, Jnana's own included
    /// (guards, DBMS_OUTPUT reads, a grid edit's BEGIN and COMMIT). `None`
    /// outside a tagged run.
    pub tab: Option<u64>,
    /// What one of Jnana's own statements was for, when Jnana knows it
    /// (a reconnect's rows); `None` for the user's statements and where
    /// Activity reads it from the SQL (catalog reads, cancels, set-up).
    pub own: Option<OwnKind>,
    /// Jnana's own words about the statement, never the server's (those are
    /// `notices`): what a setting change did beyond the statement ("Turning
    /// autocommit on committed the open transaction."), or what became of a
    /// statement the connection dropped under ("Outcome unknown", "Rolled
    /// back with transaction 7"). `None` for most rows.
    pub note: Option<(NoteTone, String)>,
    /// Who asked to stop the statement, when it was stopped and the asker
    /// said who it was ([`RunHandle::cancel_by`]): "Stopped by you",
    /// "Stopped by LedgerBot". `None` when it wasn't stopped, or was stopped
    /// without a name (a closed tab, [`RunCancel::cancel`]): then Activity
    /// can say only "Stopped".
    pub cancelled_by: Option<CancelledBy>,
    /// A cancel Jnana worded itself ([`crate::ErrorKind::Cancelled`]): the
    /// server said nothing to be read as one.
    pub cancelled_here: bool,
    /// The transaction the statement ran in, when it ran in one: the one
    /// open when it was sent, or the one it opened (a first write with
    /// autocommit off, BEGIN). The statement ending a transaction (COMMIT,
    /// ROLLBACK, Jnana's own) carries the one it ended. Unique per
    /// connection (`connection_id`), never reused: the transaction's later
    /// fate ([`SessionEvent`]: committed, rolled back by the user, a
    /// timeout or the server) applies to every row carrying its id.
    pub txn: Option<TxnId>,
    /// Where in [`ActivityEntry::sql`] the server says a failed statement's
    /// error is: a 0-based character offset, PostgreSQL's P field, which
    /// [`error_excerpt`] draws as psql's `LINE n:` line and caret. Only the
    /// server's own position, never one guessed from the message: `None`
    /// when it sent none (MySQL never does; Jnana's Oracle driver keeps
    /// none; many PostgreSQL errors have none), and then the row has no
    /// excerpt. [`ActivityEntry::status`] keeps the error's text (DETAIL and
    /// HINT included) without the position.
    pub error_position: Option<usize>,
}

/// Who asked to stop a running statement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CancelledBy {
    /// The user: Esc, the stop button, the gutter's stop.
    User,
    /// An agent, by the name its session **registered** (phase 17g), never
    /// the MCP client's own name.
    Agent(Arc<str>),
    /// Jnana itself, on no one's request (quitting stops an agent's code
    /// run): neither the user nor the agent asked.
    Jnana,
}

impl CancelledBy {
    /// The agent behind `tag`, by its registered name; `None` when it has
    /// registered none (the caller must not fall back to the client name).
    pub fn agent(tag: &AgentTag) -> Option<Self> {
        tag.agent_name().map(CancelledBy::Agent)
    }
}

/// How an [`ActivityEntry::note`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteTone {
    /// The statement did more than it says (a drift note: a setting change
    /// that committed, a unit created with compilation errors, a safety
    /// setting turned back on).
    Warning,
    /// The connection dropped while it ran, outside a transaction or while
    /// it committed: it may or may not have taken effect.
    Unknown,
    /// News, nothing to act on: the connection dropped while it ran inside
    /// a transaction, which the server rolled back (it has no effect), or
    /// Oracle's LIMIT rewrite saying how it was sent ("Ran as: …").
    Muted,
}

impl NoteTone {
    /// The tone as the Activity export writes it.
    pub fn key(self) -> &'static str {
        match self {
            NoteTone::Warning => "warning",
            NoteTone::Unknown => "unknown",
            NoteTone::Muted => "muted",
        }
    }
}

/// What Jnana itself knows about a statement it logs, apart from the
/// server's notices: [`ActivityEntry::note`] and
/// [`ActivityEntry::cancelled_by`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Said {
    pub note: Option<(NoteTone, String)>,
    pub cancelled_by: Option<CancelledBy>,
    /// See [`ActivityEntry::cancelled_here`], which this becomes.
    pub cancelled_here: bool,
    pub txn: Option<TxnId>,
    /// The server's position in the statement as sent (untrimmed), when
    /// it failed with one; [`Tracer::push`] moves it into the trimmed SQL.
    pub error_position: Option<usize>,
    /// It runs inside Jnana's own read-only guard (`BEGIN READ ONLY` …
    /// `ROLLBACK`), whose transaction is not the session's.
    pub in_read_guard: bool,
    /// The server rolled back the whole transaction with this statement.
    pub rolled_back_all: bool,
}

/// The transaction a statement ran in ([`ActivityEntry::txn`]), from the
/// session's open transaction `before` it was sent and `after` it finished:
/// the one it ran inside (also when it ended it: COMMIT, ROLLBACK, a server
/// rollback, a MySQL BEGIN committing the open one), else the one it opened.
pub(crate) fn statement_txn(before: Option<TxnId>, after: Option<TxnId>) -> Option<TxnId> {
    before.or(after)
}

/// The note of a statement that ran: Oracle's LIMIT rewrite ("Ran as: …")
/// says how it was sent and reads muted; anything else drifted (a warning).
pub(crate) fn drift_note(note: String) -> (NoteTone, String) {
    let tone = if note.starts_with(console::limit::RAN_AS) { NoteTone::Muted } else { NoteTone::Warning };
    (tone, note)
}

/// The note of a statement that was running when the link dropped.
pub(crate) fn lost_note(in_flight: &InFlight) -> (NoteTone, String) {
    match in_flight {
        InFlight::RolledBack { txn, .. } => (NoteTone::Muted, format!("Rolled back with transaction {txn}")),
        InFlight::Unknown { .. } => (NoteTone::Unknown, "Outcome unknown".to_string()),
    }
}

/// What one of Jnana's own statements was for (Activity says so instead of
/// "Jnana read the catalog"): the steps of opening a server session, the
/// first time or again after it was lost, on every lane (a user session,
/// the UI connection, the cancel connection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnKind {
    /// Opening a server session the first time (the `-- connect` row).
    Connect,
    /// Setting up a new session (the profile's setup and safety statements
    /// and their checks, `sql_mode`, Oracle's DBMS_OUTPUT).
    SetUp,
    /// Reading a new session's server details (version, user, session id,
    /// type names, current database or schema).
    ConnectCheck,
    /// Opening the new server session of a lost one (the `-- reconnect`
    /// row, a lane's `-- connect` row when it reopens).
    Reconnect,
    /// [`OwnKind::SetUp`] on the session that replaced a lost one: its
    /// settings restored.
    RestoreSettings,
    /// [`OwnKind::ConnectCheck`] after a reconnect.
    ServerCheck,
}

impl OwnKind {
    /// The kind as the Activity export writes it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::SetUp => "set_up",
            Self::ConnectCheck => "connect_check",
            Self::Reconnect => "reconnect",
            Self::RestoreSettings => "restore_settings",
            Self::ServerCheck => "server_check",
        }
    }
}

/// An empty Internal entry, so tests and callers can name only the fields
/// they set (`..Default::default()`) and keep compiling as fields are added.
impl Default for ActivityEntry {
    fn default() -> Self {
        Self {
            at: chrono::Local::now(),
            connection: String::new(),
            connection_id: None,
            seq: 0,
            origin: Origin::Internal,
            sql: String::new(),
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
}

#[cfg(any(test, feature = "test-support"))]
impl ActivityEntry {
    /// A user statement's row as Jnana logs it when `sent` (the statement
    /// as sent, untrimmed) failed on `engine` with `raw`, the driver's error
    /// text ([`pg_error_for_test`] for PostgreSQL's): `status` without the
    /// position line, `sql` trimmed, and `error_position` the server's
    /// position moved into the trimmed text, by the same functions the log
    /// uses.
    pub fn failed_for_test(engine: Engine, sent: &str, raw: &str) -> ActivityEntry {
        ActivityEntry {
            origin: Origin::User,
            engine: Some(engine),
            sql: sent.trim().to_string(),
            status: Err(error::without_position(raw).into_owned()),
            error_position: DbError::parse(engine, raw).position.and_then(|p| error::trimmed_position(sent, p)),
            ..ActivityEntry::default()
        }
    }
}

/// The text the PostgreSQL driver writes for an ERROR with these fields,
/// through the same function as a real server error: `position` is the
/// server's P field (1-based characters into the statement as sent).
#[cfg(any(test, feature = "test-support"))]
pub fn pg_error_for_test(code: &str, message: &str, position: Option<usize>, detail: Option<&str>, hint: Option<&str>) -> String {
    engine::postgres::driver::error_text("ERROR", code, message, detail, hint, position)
}

/// Who sent a statement for an agent, and why (Activity's agent lines).
/// `Default` lets callers build one with `..Default::default()`, so fields
/// added later do not break them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentNote {
    /// The client's name as it gave it ("Claude Code").
    pub name: Arc<str>,
    /// The reason it gave for the statement it ran.
    pub reason: Option<Arc<str>>,
    /// The name its session registered ("RaviBot", phase 17g), as it was
    /// when the row was made (decision 33).
    pub agent_name: Option<Arc<str>>,
    /// The code run and step that sent it (phase 17f): `code_run`,
    /// `code_step`, `code_sha`, `code_saved`.
    pub code: Option<agents::code_runs::CodeStepRef>,
    /// The agent's session token, where known: what tells this agent from
    /// another whatever they are called, over a reconnect too. Not written to
    /// rows.
    pub session: Option<Arc<str>>,
    /// What is run now has the write permission (#282): given always, or
    /// allowed on its prompt. Not written to rows.
    pub may_write: bool,
}

/// An agent's session tag: its name, and the reason for the statement it
/// is running now (set before each run, read by every Activity line).
#[derive(Debug)]
pub struct AgentTag {
    pub name: Arc<str>,
    reason: parking_lot::RwLock<Option<Arc<str>>>,
    /// The name the session registered (phase 17g); renaming changes it
    /// from the next row on.
    agent_name: parking_lot::RwLock<Option<Arc<str>>>,
    /// The code step being run now (phase 17f), if the agent's statement
    /// comes from a code run.
    code: parking_lot::RwLock<Option<agents::code_runs::CodeStepRef>>,
    /// The agent runs what the session runs now (phase 9: the user types in
    /// the same terminal, and the user's runs carry no tag).
    active: std::sync::atomic::AtomicBool,
}

impl AgentTag {
    pub fn new(name: Arc<str>) -> Self {
        Self {
            name,
            reason: parking_lot::RwLock::new(None),
            agent_name: parking_lot::RwLock::new(None),
            code: parking_lot::RwLock::new(None),
            active: std::sync::atomic::AtomicBool::new(true),
        }
    }

    /// [`AgentTag::new`] with the name the session registered already set
    /// (`display`), so its first rows carry it, never the program's name.
    pub fn named(name: Arc<str>, display: Option<&str>) -> Self {
        let tag = Self::new(name);
        tag.set_agent_name(display);
        tag
    }

    /// The name the session registered ("RaviBot"); `None` clears it.
    pub fn set_agent_name(&self, name: Option<&str>) {
        *self.agent_name.write() = name.map(str::trim).filter(|n| !n.is_empty()).map(Arc::from);
    }

    pub fn agent_name(&self) -> Option<Arc<str>> {
        self.agent_name.read().clone()
    }

    /// The code step the agent's next statements belong to; `None` outside
    /// a code run.
    pub fn set_code_step(&self, step: Option<agents::code_runs::CodeStepRef>) {
        *self.code.write() = step;
    }

    pub fn code_step(&self) -> Option<agents::code_runs::CodeStepRef> {
        self.code.read().clone()
    }

    /// Whether the session's current run is the agent's.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, std::sync::atomic::Ordering::Relaxed);
    }

    /// The note for an Activity line: only while the agent runs.
    pub fn active_note(&self) -> Option<AgentNote> {
        self.active.load(std::sync::atomic::Ordering::Relaxed).then(|| self.note())
    }

    /// The reason the agent gave for what it runs next.
    pub fn set_reason(&self, reason: Option<&str>) {
        *self.reason.write() = reason.map(str::trim).filter(|r| !r.is_empty()).map(Arc::from);
    }

    pub fn reason(&self) -> Option<Arc<str>> {
        self.reason.read().clone()
    }

    pub fn note(&self) -> AgentNote {
        AgentNote { name: self.name.clone(), reason: self.reason(), agent_name: self.agent_name(), code: self.code_step(), session: None, may_write: false }
    }
}

/// A terminal opened for an AI agent over MCP (docs/AGENTS.md): who it is,
/// and whether its access there is read only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    /// The client's name as it gave it ("Claude Code").
    pub name: Arc<str>,
    /// Writes are refused on this session (and the server session is
    /// read-only where the engine enforces it), whatever the profile says.
    pub read_only: bool,
    /// Each write waits for the user's Allow on the permission card; false
    /// when the user always allows this agent (or the session is read-only).
    pub ask_writes: bool,
}

impl AgentSession {
    /// The refusal of a write on a read-only agent session: only the
    /// connection's own Read-only switch makes one.
    pub fn read_only_message(&self) -> String {
        format!(
            "This connection is read-only, so agents may only read here. {} was told the same. To let agents write here, turn off Read-only in the connection’s Safety settings.",
            self.name
        )
    }
}

/// Who runs a terminal's next input (phase 9, docs/PHASE9.md): the user
/// (also when the agent assisted), or the agent with its access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Runner {
    #[default]
    User,
    Agent,
}

impl ActivityEntry {
    /// The statement cell: the first line of the SQL, then the values of a
    /// bound statement (`  -- $1 = 'cancelled', $2 = 10`, copy C3).
    pub fn statement_line(&self) -> String {
        let first = self.sql.lines().next().unwrap_or("").to_string();
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) if !b.binds.is_empty() => format!("{first}  -- {}", b.values_line(e, engine::LiteralStyle::default())),
            _ => first,
        }
    }

    /// What Copy cell copies: the full SQL, with a bound statement's values
    /// comment on its own line.
    pub fn copied_sql(&self) -> String {
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) => b.copied(e, engine::LiteralStyle::default()),
            _ => self.sql.clone(),
        }
    }

    /// A bound statement written with literals ("Copy as literal SQL");
    /// `None` for a statement without values.
    pub fn literal_sql(&self) -> Option<String> {
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) if !b.binds.is_empty() => Some(b.literal(e, engine::LiteralStyle::default())),
            _ => None,
        }
    }

    /// The row as the Activity export writes it (one JSON object; a line of
    /// a `.jsonl` export). Agent rows carry the agent's client name, its
    /// registered `agent_name`, the reason, and for a code run's steps the
    /// debug reference `code_run`, `code_step`, `code_sha` and `code_saved`
    /// (docs/PHASE17.md, decision 9). Absent values are left out.
    pub fn export_json(&self) -> serde_json::Value {
        use serde_json::{Map, Value, json};
        let mut o = Map::new();
        o.insert("seq".into(), json!(self.seq));
        o.insert("at".into(), json!(self.at.to_rfc3339()));
        o.insert("connection".into(), json!(self.connection));
        if let Some(id) = self.connection_id {
            o.insert("connection_id".into(), json!(id.to_string()));
        }
        let origin = match (self.origin, &self.agent) {
            (_, Some(_)) => "agent",
            (Origin::User, None) => "user",
            (Origin::Internal, None) => "jnana",
        };
        o.insert("origin".into(), json!(origin));
        if let Some(lane) = self.lane {
            let lane = match lane {
                Lane::Query => "query",
                Lane::Ui => "ui",
                Lane::Cancel => "cancel",
            };
            o.insert("lane".into(), json!(lane));
        }
        if let Some(s) = self.session {
            o.insert("session".into(), json!(s.number()));
        }
        if let Some(pid) = &self.pid {
            o.insert("pid".into(), json!(pid));
        }
        o.insert("sql".into(), json!(self.copied_sql()));
        o.insert("elapsed_ms".into(), json!(self.elapsed.as_secs_f64() * 1000.0));
        match &self.status {
            Ok(s) => {
                o.insert("ok".into(), Value::Bool(true));
                o.insert("status".into(), json!(s));
            }
            Err(e) => {
                o.insert("ok".into(), Value::Bool(false));
                o.insert("error".into(), json!(e));
            }
        }
        if let Some(name) = &self.name {
            o.insert("name".into(), json!(name));
        }
        if let Some(tab) = self.tab {
            o.insert("tab".into(), json!(tab));
        }
        if let Some(own) = self.own {
            o.insert("purpose".into(), json!(own.key()));
        }
        if !self.notices.is_empty() {
            let notices: Vec<Value> = self
                .notices
                .iter()
                .map(|n| {
                    let mut m = Map::new();
                    m.insert("severity".into(), json!(n.severity));
                    m.insert("message".into(), json!(n.message));
                    if let Some(d) = &n.detail {
                        m.insert("detail".into(), json!(d));
                    }
                    if let Some(h) = &n.hint {
                        m.insert("hint".into(), json!(h));
                    }
                    Value::Object(m)
                })
                .collect();
            o.insert("notices".into(), Value::Array(notices));
        }
        if let Some((tone, text)) = &self.note {
            o.insert("note".into(), json!({ "tone": tone.key(), "text": text }));
        }
        match &self.cancelled_by {
            Some(CancelledBy::User) => {
                o.insert("cancelled_by".into(), json!({ "by": "user" }));
            }
            Some(CancelledBy::Agent(name)) => {
                o.insert("cancelled_by".into(), json!({ "by": "agent", "agent_name": &**name }));
            }
            Some(CancelledBy::Jnana) => {
                o.insert("cancelled_by".into(), json!({ "by": "jnana" }));
            }
            None => {}
        }
        if let Some(txn) = self.txn {
            o.insert("txn".into(), json!(txn.get()));
        }
        // 0-based characters into `sql`; only the server's own.
        if let Some(p) = self.error_position {
            o.insert("position".into(), json!(p));
        }
        if let Some(a) = &self.agent {
            o.insert("agent".into(), json!(&*a.name));
            if let Some(n) = &a.agent_name {
                o.insert("agent_name".into(), json!(&**n));
            }
            if let Some(r) = &a.reason {
                o.insert("reason".into(), json!(&**r));
            }
            if let Some(c) = &a.code {
                o.insert("code_run".into(), json!(c.run.to_string()));
                o.insert("code_step".into(), json!(c.step));
                o.insert("code_sha".into(), json!(c.sha.as_str()));
                if let Some(saved) = &c.saved {
                    o.insert("code_saved".into(), json!(saved));
                }
            }
        }
        Value::Object(o)
    }
}

/// A page of the log read by cursor ([`ActivityLog::read`]).
#[derive(Debug, Clone, Default)]
pub struct LogPage {
    /// Entries after the cursor, oldest first.
    pub entries: Vec<ActivityEntry>,
    /// The newest sequence number in the log (the next cursor when the page
    /// holds everything).
    pub last_seq: u64,
    /// Entries after the cursor the ring already dropped.
    pub missed: u64,
}

#[derive(Default)]
struct LogInner {
    entries: std::collections::VecDeque<ActivityEntry>,
    last_seq: u64,
    /// Highest sequence number dropped by trimming (not by `clear`).
    trimmed_through: u64,
    /// Entries kept with `Origin::User`.
    user: usize,
}

/// The statement log: a ring of the last [`ActivityLog::CAP`] statements,
/// read by sequence number.
#[derive(Clone)]
pub struct ActivityLog {
    inner: Arc<Mutex<LogInner>>,
    seq: Arc<tokio::sync::watch::Sender<u64>>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self { inner: Arc::default(), seq: Arc::new(tokio::sync::watch::Sender::new(0)) }
    }
}

impl ActivityLog {
    pub(crate) const CAP: usize = 5_000;

    /// Appends `entry`, overwriting its `seq` with the next sequence number,
    /// which it returns.
    pub fn push(&self, mut entry: ActivityEntry) -> u64 {
        let seq = {
            let mut log = self.inner.lock();
            if log.entries.len() >= Self::CAP {
                let dropped: Vec<ActivityEntry> = log.entries.drain(..Self::CAP / 10).collect();
                log.user -= dropped.iter().filter(|e| e.origin == Origin::User).count();
                if let Some(last) = dropped.last() {
                    log.trimmed_through = last.seq;
                }
            }
            log.last_seq += 1;
            entry.seq = log.last_seq;
            if entry.origin == Origin::User {
                log.user += 1;
            }
            log.entries.push_back(entry);
            // Published under the lock, so the watch never goes back.
            self.seq.send_replace(log.last_seq);
            log.last_seq
        };
        seq
    }

    /// Entries with `seq > after`, oldest first, at most `max` (the oldest
    /// ones); `missed` counts entries after `after` the ring already dropped.
    pub fn read(&self, after: u64, max: usize) -> LogPage {
        let log = self.inner.lock();
        let start = log.entries.partition_point(|e| e.seq <= after);
        LogPage {
            entries: log.entries.range(start..).take(max).cloned().collect(),
            last_seq: log.last_seq,
            missed: log.trimmed_through.saturating_sub(after),
        }
    }

    /// The last sequence number, updated on every push and clear
    /// (runtime-agnostic: awaitable from any executor).
    pub fn watch(&self) -> tokio::sync::watch::Receiver<u64> {
        self.seq.subscribe()
    }

    /// Entries kept: `(user, all)`.
    pub fn counts(&self) -> (usize, usize) {
        let log = self.inner.lock();
        (log.user, log.entries.len())
    }

    /// Entries with `seq > seq`, oldest first; clones only those.
    pub fn since(&self, seq: u64) -> Vec<ActivityEntry> {
        self.read(seq, usize::MAX).entries
    }

    /// Sequence number of the newest entry ever pushed (0 if none).
    pub fn last_seq(&self) -> u64 {
        self.inner.lock().last_seq
    }

    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops every entry; the sequence keeps growing.
    pub fn clear(&self) {
        let mut log = self.inner.lock();
        log.entries.clear();
        log.user = 0;
        // Watchers see a change even though the sequence did not move.
        let last = log.last_seq;
        self.seq.send_modify(|s| *s = last);
    }
}

/// Which kind of server session ran a statement (Activity tags it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// A query connection from the pool.
    Query,
    /// The UI connection: the app's own reads (schema, completion), not
    /// counted in the limit.
    Ui,
    /// The short connection that only sends cancel requests.
    Cancel,
}

/// A server session's id as its tracer logs it (changes on reconnect).
pub(crate) type PidCell = Arc<parking_lot::RwLock<Option<String>>>;

/// Context passed to backends so they can log what they send.
#[derive(Clone)]
pub struct Tracer {
    pub log: ActivityLog,
    pub connection: String,
    pub connection_id: Option<uuid::Uuid>,
    /// The user session it logs for; `None` for the lanes.
    pub session: Option<SessionId>,
    /// The connection's engine, to render bound values.
    pub engine: Option<Engine>,
    /// The kind of server session it logs for (`None`: the connection's own lines).
    pub lane: Option<Lane>,
    /// That session's server id, read when each entry is logged.
    pub(crate) pid: Option<PidCell>,
    /// Told the sequence number of every entry it appends (the session's
    /// `LogAppended`). Never called with the session lock held.
    pub(crate) on_append: Option<Arc<dyn Fn(u64) + Send + Sync>>,
    /// The agent whose session it logs for (docs/AGENTS.md).
    pub agent: Option<Arc<AgentTag>>,
}

impl Tracer {
    /// A tracer for `connection` that only appends to `log`.
    pub fn new(log: ActivityLog, connection: String, connection_id: Option<uuid::Uuid>) -> Self {
        Self { log, connection, connection_id, session: None, engine: None, lane: None, pid: None, on_append: None, agent: None }
    }

    /// The same tracer, naming the connection's engine.
    pub fn with_engine(mut self, engine: Engine) -> Self {
        self.engine = Some(engine);
        self
    }

    /// A copy logging for query connection `id`, announcing entries to `on_append`.
    pub(crate) fn for_session(&self, id: SessionId, on_append: Arc<dyn Fn(u64) + Send + Sync>) -> Self {
        Self { session: Some(id), lane: Some(Lane::Query), on_append: Some(on_append), ..self.clone() }
    }

    /// The same tracer, logging as `lane` with the server id in `pid`.
    pub(crate) fn on_lane(&self, lane: Lane, pid: PidCell) -> Self {
        let session = if lane == Lane::Query { self.session } else { None };
        Self { session, lane: Some(lane), pid: Some(pid), ..self.clone() }
    }
}

impl Tracer {
    pub fn record(&self, origin: Origin, sql: &str, started: Instant, status: Result<String, String>) {
        self.push(origin, sql.trim().to_string(), None, started.elapsed(), status, Vec::new(), Said::default());
    }

    /// Logs a statement (bound or not) that took `elapsed`, with what the
    /// server said about it (`notices`, kept as they are).
    pub(crate) fn record_with_notices(
        &self,
        origin: Origin,
        sql: &str,
        bound: Option<&bind::BoundStatement>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
    ) {
        self.record_noted(origin, sql, bound, elapsed, status, notices, Said::default());
    }

    /// [`Tracer::record_with_notices`], with what Jnana itself knows about
    /// the statement ([`Said`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_noted(
        &self,
        origin: Origin,
        sql: &str,
        bound: Option<&bind::BoundStatement>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
        mut said: Said,
    ) {
        // The server's position is in the text as sent; the row keeps it trimmed.
        let sent = bound.map_or(sql, |b| b.sql.as_str());
        said.error_position = said.error_position.and_then(|p| error::trimmed_position(sent, p));
        match bound {
            Some(b) => self.push(origin, b.sql.trim().to_string(), Some(Arc::new(b.clone())), elapsed, status, notices, said),
            None => self.push(origin, sql.trim().to_string(), None, elapsed, status, notices, said),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &self,
        origin: Origin,
        sql: String,
        binds: Option<Arc<bind::BoundStatement>>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
        said: Said,
    ) {
        // Mirror to the `log` facade, so a terminal run shows what failed
        // without opening the Activity panel (see the app's `logging` module).
        let first_line = sql.trim().lines().next().unwrap_or_default();
        match &status {
            Err(e) => log::warn!(target: "jnana::db", "[{}] {first_line} -> {e}", self.connection),
            Ok(s) => log::debug!(target: "jnana::db", "[{}] {first_line} -> {s} in {elapsed:?}", self.connection),
        }
        let seq = self.log.push(ActivityEntry {
            at: chrono::Local::now(),
            connection: self.connection.clone(),
            connection_id: self.connection_id,
            seq: 0,
            origin,
            sql,
            elapsed,
            status,
            session: self.session,
            lane: self.lane,
            pid: self.pid.as_ref().and_then(|p| p.read().clone()),
            binds,
            engine: self.engine,
            // The run's own agent (a step in a tab) before the session's tag.
            agent: current_run_agent().or_else(|| self.agent.as_ref().and_then(|a| a.active_note())),
            // Only the user's statements carry the run's names.
            name: if origin == Origin::User { current_run_name().map(|n| n.name) } else { None },
            notices,
            tab: current_run_tab(),
            own: if origin == Origin::Internal { OWN_KIND.try_with(|k| *k).ok() } else { None },
            note: said.note,
            cancelled_by: said.cancelled_by,
            cancelled_here: said.cancelled_here,
            txn: said.txn,
            error_position: said.error_position,
        });
        if let Some(on_append) = &self.on_append {
            on_append(seq);
        }
    }
}
